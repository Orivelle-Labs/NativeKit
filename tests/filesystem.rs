#![cfg(all(
    feature = "filesystem",
    any(windows, target_os = "macos", target_os = "linux")
))]

use orivelle_native::filesystem::{
    AccessPolicy, Directory, Durability, PublishMode, WriteError, WriteOptions, identity,
};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Barrier};
use std::thread;

struct Root(PathBuf);

impl Root {
    fn new(label: &str) -> (Self, Directory) {
        let target = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
        fs::create_dir_all(&target).unwrap();
        let path = target
            .canonicalize()
            .unwrap()
            .join(format!("files-{}-{label}", std::process::id()));
        let dir = Directory::create_private(&path).unwrap();
        (Self(path), dir)
    }

    fn names(&self) -> Vec<PathBuf> {
        fs::read_dir(&self.0)
            .unwrap()
            .map(|p| p.unwrap().path())
            .collect()
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.0)
            && !thread::panicking()
        {
            panic!("cleanup failed: {e}");
        }
    }
}

const REPLACE: WriteOptions = WriteOptions {
    mode: PublishMode::Replace,
    durability: Durability::Data,
};

#[cfg(feature = "locking")]
#[test]
fn a_stable_checked_lock_file_can_guard_multiple_publications() {
    use orivelle_native::locking::{LockMode, TryLockError, try_lock};
    let (root, dir) = Root::new("guard");
    let file = dir.create_new("writer.lock").unwrap();
    let id = identity(&file).unwrap();
    let guard = try_lock(file, LockMode::Exclusive).unwrap();
    dir.atomic_write("state", b"first", REPLACE).unwrap();
    let next = || {
        try_lock(
            dir.open_checked("writer.lock").unwrap(),
            LockMode::Exclusive,
        )
    };
    assert!(matches!(next(), Err(TryLockError::WouldBlock)));
    dir.atomic_write("state", b"second", REPLACE).unwrap();
    guard.unlock().unwrap();
    let _second = next().unwrap();
    assert_eq!(
        identity(&dir.open_checked("writer.lock").unwrap()).unwrap(),
        id
    );
    assert_eq!(fs::read(root.0.join("state")).unwrap(), b"second");
}

#[test]
fn no_clobber_preserves_bytes_and_replacement_changes_file_identity() {
    let (root, dir) = Root::new("replace");
    assert!(Directory::create_private(&root.0).is_err());
    let name = "résumé-快照.bin";
    let old = dir
        .atomic_write(name, b"old", WriteOptions::default())
        .unwrap();
    let mut held = dir.open_checked(name).unwrap();
    assert_eq!(identity(&held).unwrap(), old);
    assert_eq!(
        dir.create_new(name).unwrap_err().kind(),
        ErrorKind::AlreadyExists
    );
    let failure = dir
        .atomic_write(name, b"collision", WriteOptions::default())
        .unwrap_err();
    assert!(matches!(failure, WriteError::BeforePublish(_)));
    assert_eq!(failure.io_error().kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::read(root.0.join(name)).unwrap(), b"old");
    let mut writer = dir.stage().unwrap();
    writer.write_all(b"new").unwrap();
    writer.write_all(b" data").unwrap();
    assert_eq!(fs::read(root.0.join(name)).unwrap(), b"old");
    let new = writer.publish(name, REPLACE).unwrap();
    assert_ne!(new, old);
    assert_eq!(identity(&held).unwrap(), old);
    assert!(dir.verify_identity(name, &held).is_err());
    let mut bytes = Vec::new();
    held.read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"old");
    let reopened = Directory::open(&root.0, AccessPolicy::Private).unwrap();
    assert_eq!(
        identity(&reopened.open_checked(name).unwrap()).unwrap(),
        new
    );
    assert_eq!(fs::read(root.0.join(name)).unwrap(), b"new data");
    assert_eq!(root.names(), vec![root.0.join(name)]);
}

#[test]
fn abandoning_or_rejecting_a_stage_does_not_publish_or_leak_it() {
    let (root, dir) = Root::new("discard");
    let mut stage = dir.stage().unwrap();
    stage.write_all(b"incomplete").unwrap();
    drop(stage);
    let error = dir.stage().unwrap().publish("../bad", REPLACE).unwrap_err();
    assert_eq!(error.io_error().kind(), ErrorKind::InvalidInput);
    assert!(root.names().is_empty());
}

#[test]
fn staging_names_are_never_publication_targets() {
    let (root, dir) = Root::new("reserved");
    let staging_name = format!(".nativekit-{}-0.tmp", std::process::id());
    let names = [
        staging_name.clone(),
        staging_name.to_ascii_uppercase(),
        staging_name.replace('k', "K"),
        ".NativeKit-state".into(),
    ];
    for options in [WriteOptions::default(), REPLACE] {
        for name in &names {
            assert_eq!(
                dir.create_new(name).unwrap_err().kind(),
                ErrorKind::InvalidInput
            );
            assert_eq!(
                dir.open_checked(name).unwrap_err().kind(),
                ErrorKind::InvalidInput
            );
            let error = dir.atomic_write(name, b"partial", options).unwrap_err();
            assert!(matches!(error, WriteError::BeforePublish(_)));
            assert_eq!(error.io_error().kind(), ErrorKind::InvalidInput);
            assert!(root.names().is_empty());

            let mut stage = dir.stage().unwrap();
            stage.write_all(b"stream").unwrap();
            let error = stage.publish(name, options).unwrap_err();
            assert!(matches!(error, WriteError::BeforePublish(_)));
            assert_eq!(error.io_error().kind(), ErrorKind::InvalidInput);
            assert!(root.names().is_empty());
        }
        let mut stage = dir.stage().unwrap();
        let live = root.names().pop().unwrap();
        stage.write_all(b"stream").unwrap();
        let error = stage
            .publish(live.file_name().unwrap(), options)
            .unwrap_err();
        assert_eq!(error.io_error().kind(), ErrorKind::InvalidInput);
        assert!(root.names().is_empty());
    }
    dir.atomic_write(".nativekit.json", b"ok", REPLACE).unwrap();
    assert_eq!(fs::read(root.0.join(".nativekit.json")).unwrap(), b"ok");
}

#[test]
fn concurrent_no_replace_has_one_winner() {
    let (root, _dir) = Root::new("contend");
    let gate = Arc::new(Barrier::new(2));
    let workers = (*b"ab").map(|candidate| {
        let dir = Directory::open(&root.0, AccessPolicy::Private).unwrap();
        let gate = gate.clone();
        thread::spawn(move || {
            gate.wait();
            let bytes = [candidate; 16384];
            match dir.atomic_write("winner", &bytes, WriteOptions::default()) {
                Ok(_) => Some(candidate),
                Err(WriteError::BeforePublish(e)) if e.kind() == ErrorKind::AlreadyExists => None,
                Err(error) => panic!("{error}"),
            }
        })
    });
    let winners: Vec<_> = workers
        .into_iter()
        .filter_map(|t| t.join().unwrap())
        .collect();
    assert_eq!(winners.len(), 1);
    assert_eq!(
        fs::read(root.0.join("winner")).unwrap(),
        vec![winners[0]; 16384]
    );
    assert_eq!(root.names().len(), 1);
}

#[test]
fn path_components_and_additional_links_are_rejected() {
    let (root, dir) = Root::new("links");
    assert!(Directory::open(".", AccessPolicy::Private).is_err());
    assert!(Directory::open(root.0.join(".."), AccessPolicy::Private).is_err());
    for name in [
        "",
        ".",
        "..",
        "end/",
        "../escaped",
        "sub/file",
        "a\0b",
        "/root",
    ] {
        assert_eq!(
            dir.create_new(name).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        assert!(dir.open_checked(name).is_err());
        assert!(dir.atomic_write(name, b"invalid", REPLACE).is_err());
    }
    #[cfg(windows)]
    for name in [
        "file:stream",
        "AUX",
        "Nul.txt",
        "COM1",
        "trailing.",
        "name ",
    ] {
        assert_eq!(
            dir.create_new(name).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
    }
    assert!(root.names().is_empty());
    let mut old = dir.create_new("file").unwrap();
    old.write_all(b"unchanged").unwrap();
    fs::hard_link(root.0.join("file"), root.0.join("alias")).unwrap();
    assert!(dir.open_checked("alias").is_err());
    assert!(dir.verify_identity("file", &old).is_err());
    assert!(dir.atomic_write("file", b"x", REPLACE).is_err());
    assert_eq!(fs::read(root.0.join("alias")).unwrap(), b"unchanged");
}

#[test]
fn directory_durability_is_explicit() {
    let (root, dir) = Root::new("durability");
    let opts = WriteOptions {
        durability: Durability::DataAndDirectory,
        ..REPLACE
    };
    let outcome = dir.atomic_write("record", b"new", opts);
    #[cfg(unix)]
    {
        outcome.unwrap();
        assert_eq!(fs::read(root.0.join("record")).unwrap(), b"new");
    }
    #[cfg(windows)]
    {
        let failure = outcome.unwrap_err();
        assert!(matches!(failure, WriteError::BeforePublish(_)));
        assert_eq!(failure.io_error().kind(), ErrorKind::Unsupported);
        assert!(root.names().is_empty());
    }
}

#[cfg(unix)]
#[test]
fn symlink_ancestors_and_leaf_are_rejected_and_relocated_root_stays_bound() {
    use std::os::unix::fs::symlink;
    let (root, _dir) = Root::new("symlink");
    let actual = root.0.join("real");
    let linked = root.0.join("alias");
    let dir = Directory::create_private(&actual).unwrap();
    symlink(&actual, &linked).unwrap();
    assert!(Directory::open(&linked, AccessPolicy::Private).is_err());
    assert!(Directory::create_private(linked.join("child")).is_err());
    let mut old = dir.create_new("old").unwrap();
    old.write_all(b"untouched").unwrap();
    symlink("old", actual.join("symbolic")).unwrap();
    assert!(dir.open_checked("symbolic").is_err());
    assert!(dir.atomic_write("symbolic", b"bad", REPLACE).is_err());
    assert_eq!(fs::read(actual.join("old")).unwrap(), b"untouched");
    fs::rename(&actual, root.0.join("moved")).unwrap();
    fs::create_dir(&actual).unwrap();
    dir.atomic_write("bound", b"anchored", REPLACE).unwrap();
    assert!(!actual.join("bound").exists());
    assert_eq!(fs::read(root.0.join("moved/bound")).unwrap(), b"anchored");
}

#[cfg(unix)]
#[test]
fn private_and_trusted_writers_have_distinct_permission_checks() {
    use std::os::unix::fs::PermissionsExt;
    let (root, dir) = Root::new("policy");
    let file = dir.create_new("child").unwrap();
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o077, 0);
    assert_eq!(root.0.metadata().unwrap().permissions().mode() & 0o077, 0);
    file.set_permissions(fs::Permissions::from_mode(0o644))
        .unwrap();
    fs::set_permissions(&root.0, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(Directory::open(&root.0, AccessPolicy::Private).is_err());
    assert!(dir.open_checked("child").is_err());
    let trusted = Directory::open(&root.0, AccessPolicy::TrustedWriters).unwrap();
    trusted.open_checked("child").unwrap();
    file.set_permissions(fs::Permissions::from_mode(0o666))
        .unwrap();
    assert!(trusted.open_checked("child").is_err());
    fs::set_permissions(&root.0, fs::Permissions::from_mode(0o777)).unwrap();
    assert!(Directory::open(&root.0, AccessPolicy::TrustedWriters).is_err());
}

#[cfg(unix)]
#[test]
fn swapped_staging_name_is_neither_published_nor_cleaned_up() {
    use std::os::unix::fs::OpenOptionsExt;

    let (root, dir) = Root::new("swap");
    let mut stage = dir.stage().unwrap();
    stage.write_all(b"expected").unwrap();
    let original = &root.names()[0];
    fs::rename(original, root.0.join("moved")).unwrap();
    // A separate writer can still create a policy-compliant file outside
    // NativeKit, even though the public API reserves staging names.
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(original)
        .unwrap()
        .write_all(b"different")
        .unwrap();
    assert!(matches!(
        stage.publish("destination", REPLACE),
        Err(WriteError::BeforePublish(_))
    ));
    assert!(!root.0.join("destination").exists());
    assert_eq!(fs::read(original).unwrap(), b"different");
}

#[cfg(target_os = "macos")]
#[test]
fn darwin_extended_acl_is_checked_in_addition_to_posix_mode() {
    let (root, dir) = Root::new("acl");
    dir.create_new("empty").unwrap();
    // This fixture is empty and under a private directory. A deny-only ACL
    // suffices to check our fail-closed handling of unsupported ACLs.
    let result = std::process::Command::new("/bin/chmod")
        .args(["+a", "everyone deny execute"])
        .arg(root.0.join("empty"))
        .status()
        .unwrap();
    assert!(result.success());
    assert_eq!(
        dir.open_checked("empty").unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
}
