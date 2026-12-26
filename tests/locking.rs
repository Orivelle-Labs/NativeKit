#![cfg(feature = "locking")]

use orivelle_native::locking::{LockMode, TryLockError, try_lock};
use std::env;
use std::fs::{self, File};
use std::path::PathBuf;
use std::process::{self, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const PROBE_OWNER: &str = "NATIVEKIT_LOCK_PROBE_OWNER";
const PROBE_MODE: &str = "NATIVEKIT_LOCK_PROBE_MODE";
// Distinct from the test harness's success, panic and argument-error codes.
const BUSY: i32 = 41;
const ACQUIRED: i32 = 42;

fn path(owner: u32, name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("locking-{owner}-{name}.lock"))
}

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let path = path(process::id(), name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::create_new(&path).unwrap();
        Self(path)
    }

    fn open(&self) -> File {
        File::options()
            .read(true)
            .write(true)
            .open(&self.0)
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let result = fs::remove_file(&self.0);
        if !thread::panicking() {
            result.unwrap();
        }
    }
}

fn probe(mode: LockMode, expected: i32) {
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["--exact", "cross_process_locking", "--nocapture"])
        .env(PROBE_OWNER, process::id().to_string())
        .env(
            PROBE_MODE,
            match mode {
                LockMode::Shared => "shared",
                LockMode::Exclusive => "exclusive",
            },
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert_eq!(status.code(), Some(expected), "{mode:?} probe: {status}");
            return;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{mode:?} lock probe timed out");
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn cross_process_locking() {
    // Re-enter this test in a separate process with an independently opened
    // handle. Only a numeric owner is accepted, never an arbitrary file path.
    if let Ok(owner) = env::var(PROBE_OWNER) {
        let mode = match env::var(PROBE_MODE).unwrap().as_str() {
            "shared" => LockMode::Shared,
            "exclusive" => LockMode::Exclusive,
            _ => panic!("unknown lock mode"),
        };
        let file = File::options()
            .read(true)
            .write(true)
            .open(path(owner.parse().unwrap(), "process"))
            .unwrap();
        match try_lock(file, mode) {
            Ok(guard) => {
                if mode == LockMode::Shared {
                    guard.unlock().unwrap();
                }
                // The exclusive probe deliberately skips guard destruction.
                process::exit(ACQUIRED);
            }
            Err(TryLockError::WouldBlock) => process::exit(BUSY),
            Err(TryLockError::Error(error)) => panic!("lock I/O failed: {error}"),
        }
    }

    let fixture = Fixture::new("process");
    let exclusive = try_lock(fixture.open(), LockMode::Exclusive).unwrap();
    assert_eq!(exclusive.mode(), LockMode::Exclusive);
    probe(LockMode::Exclusive, BUSY);
    probe(LockMode::Shared, BUSY);
    drop(exclusive);

    let shared = try_lock(fixture.open(), LockMode::Shared).unwrap();
    assert_eq!(shared.mode(), LockMode::Shared);
    probe(LockMode::Shared, ACQUIRED);
    probe(LockMode::Exclusive, BUSY);
    shared.unlock().unwrap();

    probe(LockMode::Exclusive, ACQUIRED);
    // Windows can finish releasing a terminated process's locks asynchronously.
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match try_lock(fixture.open(), LockMode::Exclusive) {
            Ok(guard) => {
                guard.unlock().unwrap();
                break;
            }
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("lock survived process exit: {error}"),
        }
    }

    // A pre-existing process can use the OS API without depending on this
    // crate. Check the same byte range across processes with the bindings
    // already enabled by the filesystem feature.
    #[cfg(all(
        feature = "filesystem",
        any(windows, target_os = "macos", target_os = "linux")
    ))]
    {
        let native = fixture.open();
        lock_native(&native);
        probe(LockMode::Shared, BUSY);
        probe(LockMode::Exclusive, BUSY);
    }
}

#[cfg(all(feature = "filesystem", any(target_os = "linux", target_os = "macos")))]
fn lock_native(file: &File) {
    use std::os::fd::AsRawFd;
    // SAFETY: The file owns a live descriptor throughout the call.
    let status = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(status, 0, "{}", std::io::Error::last_os_error());
}

#[cfg(all(feature = "filesystem", windows))]
fn lock_native(file: &File) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
    };
    use windows_sys::Win32::System::IO::OVERLAPPED;
    let mut offset = OVERLAPPED::default();
    // SAFETY: The file is synchronous, the offset is live, and no buffer
    // outlives the call. Closing the native handle releases the range.
    let ok = unsafe {
        LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            u32::MAX,
            u32::MAX,
            &mut offset,
        )
    };
    assert_ne!(ok, 0, "{}", std::io::Error::last_os_error());
}

#[cfg(windows)]
#[test]
fn append_only_handle_reports_io_error() {
    let fixture = Fixture::new("append");
    let file = File::options().append(true).open(&fixture.0).unwrap();
    assert!(matches!(
        try_lock(file, LockMode::Exclusive),
        Err(TryLockError::Error(_))
    ));
}

#[cfg(target_os = "macos")]
#[test]
fn socket_descriptor_reports_io_error() {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    let (socket, _peer) = UnixStream::pair().unwrap();
    let file = File::from(OwnedFd::from(socket));
    assert!(matches!(
        try_lock(file, LockMode::Shared),
        Err(TryLockError::Error(_))
    ));
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn path_only_descriptor_reports_io_error() {
    use std::os::unix::fs::OpenOptionsExt;

    // O_PATH on these Linux targets allows metadata access but not flock.
    const O_PATH: i32 = 0o10_000_000;
    let fixture = Fixture::new("path");
    let file = File::options()
        .read(true)
        .custom_flags(O_PATH)
        .open(&fixture.0)
        .unwrap();
    assert!(matches!(
        try_lock(file, LockMode::Exclusive),
        Err(TryLockError::Error(_))
    ));
}
