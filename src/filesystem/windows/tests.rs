use super::*;
use std::{
    fs,
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    ptr::null_mut,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT},
    System::{
        IO::DeviceIoControl, Ioctl::FSCTL_SET_REPARSE_POINT,
        SystemServices::IO_REPARSE_TAG_MOUNT_POINT,
    },
};

struct Fixture(PathBuf);

impl Fixture {
    fn new(label: &str) -> io::Result<Self> {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        fs::create_dir_all(&base)?;
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = base.join(format!("windows-{label}-{}-{time}", std::process::id()));
        Directory::create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.0)
            && !std::thread::panicking()
        {
            panic!("fixture cleanup failed: {e}");
        }
    }
}

#[test]
fn dacl_distinguishes_extra_readers_from_writers() -> io::Result<()> {
    let fixture = Fixture::new("acl")?;
    let dir = Directory::open(&fixture.0, AccessPolicy::Private)?;
    for (name, grant, may_read) in [
        ("reader", "(A;;GR;;;WD)", true),
        ("writer", "(A;;GW;;;BG)", false),
    ] {
        let descriptor = dir.user.fixture_descriptor(grant)?;
        let child = format!("{name}-dir");
        native::directory(&dir.root, OsStr::new(&child), true, Some(&descriptor))?;
        let path = fixture.0.join(child);
        assert!(Directory::open(&path, AccessPolicy::Private).is_err());
        assert_eq!(
            Directory::open(&path, AccessPolicy::TrustedWriters).is_ok(),
            may_read
        );

        let name = OsStr::new(name);
        let file = native::file(&dir.root, name, 0, Some(&descriptor))?;
        let err = dir.file_identity(name, AccessPolicy::Private).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        let checked = dir.file_identity(name, AccessPolicy::TrustedWriters);
        if may_read {
            assert_eq!(checked?, identity(&file)?);
        } else {
            assert_eq!(checked.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        }
    }
    Ok(())
}

#[test]
fn native_no_replace_detects_a_collision_after_preflight() -> io::Result<()> {
    let fixture = Fixture::new("rename")?;
    let dir = Directory::open(&fixture.0, AccessPolicy::Private)?;
    let (from, to) = (OsStr::new("stage"), OsStr::new("result"));
    let stage = dir.create_file(from)?;
    assert_eq!(
        dir.file_identity(to, AccessPolicy::Private)
            .unwrap_err()
            .kind(),
        io::ErrorKind::NotFound
    );
    let old = dir.create_file(to)?;
    let err = dir
        .publish(from, to, PublishMode::NoReplace, &stage)
        .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(
        dir.file_identity(to, AccessPolicy::Private)?,
        identity(&old)?
    );
    assert_eq!(
        dir.file_identity(from, AccessPolicy::Private)?,
        identity(&stage)?
    );
    Ok(())
}

// Junctions exercise the native reparse path without Developer Mode or
// SeCreateSymbolicLinkPrivilege. Both directories belong to one fixture.
fn junction(path: &Path, target: &Path) -> io::Result<()> {
    fs::create_dir(path)?;
    let file = File::options()
        .access_mode(FILE_GENERIC_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let target = target.to_str().ok_or_else(invalid)?;
    let target = target.strip_prefix(r"\\?\").unwrap_or(target);
    let substitute = format!(r"\??\{target}");
    let bytes = |text: &str| (text.encode_utf16().count() * 2) as u16;
    let (sub, print) = (bytes(&substitute), bytes(target));
    // REPARSE_DATA_BUFFER with a mount-point header and two terminated names.
    let mut data = IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes().to_vec();
    for word in [12 + sub + print, 0, 0, sub, sub + 2, print] {
        data.extend(word.to_le_bytes());
    }
    for name in [substitute.as_str(), target] {
        data.extend(name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    }
    let mut returned = 0;
    // SAFETY: The directory handle and input bytes outlive the synchronous
    // control request, which needs no output buffer or overlapped structure.
    let ok = unsafe {
        DeviceIoControl(
            file.as_raw_handle(),
            FSCTL_SET_REPARSE_POINT,
            data.as_ptr().cast(),
            data.len() as u32,
            null_mut(),
            0,
            &mut returned,
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[test]
fn rejects_junctions_at_the_root_and_in_ancestors() -> io::Result<()> {
    let fixture = Fixture::new("junction")?;
    let real = fixture.0.join("real");
    let alias = fixture.0.join("alias");
    Directory::create(&real)?;
    Directory::create(&real.join("child"))?;
    junction(&alias, &real)?;
    for path in [&alias, &alias.join("child")] {
        assert!(Directory::open(path, AccessPolicy::Private).is_err());
    }
    assert!(Directory::create(&alias.join("new")).is_err());
    assert!(!real.join("new").try_exists()?);
    fs::remove_dir(&alias)
}
