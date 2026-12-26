use super::{AccessPolicy, FileIdentity, PublishMode, invalid};
use std::ffi::{CStr, CString, OsStr};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path};

pub(super) struct Directory(File);

pub(super) fn identity(file: &File) -> io::Result<FileIdentity> {
    let metadata = file.metadata()?;
    Ok(FileIdentity(metadata.dev(), metadata.ino().into()))
}

fn name(value: &OsStr) -> io::Result<CString> {
    CString::new(value.as_bytes()).map_err(|_| invalid())
}

fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "untrusted filesystem object",
    )
}

fn checked(file: File, is_dir: bool, policy: AccessPolicy) -> io::Result<File> {
    let meta = file.metadata()?;
    let wrong_type = if is_dir {
        !meta.is_dir()
    } else {
        !meta.is_file() || meta.nlink() != 1
    };
    // A Linux POSIX access ACL's group class bits include the effective
    // permissions of its named entries. Darwin ACLs require a separate check.
    let forbidden = match policy {
        AccessPolicy::Private => 0o077,
        AccessPolicy::TrustedWriters => 0o022,
    };
    // SAFETY: geteuid has no arguments or safety requirements.
    let owner = unsafe { libc::geteuid() };
    if wrong_type || meta.uid() != owner || meta.mode() & forbidden != 0 {
        return Err(denied());
    }
    #[cfg(target_os = "macos")]
    reject_extended_acl(&file)?;
    Ok(file)
}

// An extended ACL can authorize access even when the POSIX mode is 0600.
// Conservatively reject nonempty ACLs rather than trying to resolve groups.
#[cfg(target_os = "macos")]
fn reject_extended_acl(file: &File) -> io::Result<()> {
    use std::ffi::{c_int, c_void};
    unsafe extern "C" {
        fn acl_get_fd(fd: c_int) -> *mut c_void;
        fn acl_get_entry(acl: *mut c_void, id: c_int, entry: *mut *mut c_void) -> c_int;
        fn acl_free(acl: *mut c_void) -> c_int;
    }

    // SAFETY: The file remains open. The returned ACL, if any, is owned.
    let acl = unsafe { acl_get_fd(file.as_raw_fd()) };
    if acl.is_null() {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(libc::ENOENT) {
            Ok(()) // The open descriptor has no extended ACL.
        } else {
            Err(error)
        };
    }
    let mut entry = std::ptr::null_mut();
    // SAFETY: 0 is ACL_FIRST_ENTRY. The output borrows the live ACL.
    let found = unsafe { acl_get_entry(acl, 0, &mut entry) };
    let err = io::Error::last_os_error();
    // SAFETY: Release the ACL once, after the only query.
    unsafe { acl_free(acl) };
    if found == -1 && err.raw_os_error() == Some(libc::EINVAL) {
        Ok(()) // Darwin reports EINVAL at the end of an empty ACL.
    } else {
        Err(denied())
    }
}

const DIR: i32 = libc::O_DIRECTORY | libc::O_RDONLY;

fn open_at(dir: &File, component: &CStr, flags: i32) -> io::Result<File> {
    // Pass the mode as a promoted integer for the variadic argument on Darwin.
    // SAFETY: The descriptor and NUL-terminated component remain valid. The
    // file is opened without following the leaf and never truncated here.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            component.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_NOCTTY,
            0o600 as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a fresh descriptor that we now own.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn walk(path: &Path) -> io::Result<File> {
    let mut dir = OpenOptions::new().read(true).custom_flags(DIR).open("/")?;
    let mut components = path.components();
    if components.next() != Some(Component::RootDir) {
        return Err(invalid());
    }
    for component in components {
        let Component::Normal(part) = component else {
            return Err(invalid());
        };
        dir = open_at(&dir, &name(part)?, DIR)?;
    }
    Ok(dir)
}

impl Directory {
    pub(super) fn open(path: &Path, policy: AccessPolicy) -> io::Result<Self> {
        checked(walk(path)?, true, policy).map(Self)
    }

    pub(super) fn create(path: &Path) -> io::Result<Self> {
        let parent = walk(path.parent().ok_or_else(invalid)?)?;
        let leaf = name(path.file_name().ok_or_else(invalid)?)?;
        // SAFETY: The parent and leaf remain valid. There is no permission
        // widening step between creation and inspection.
        result(unsafe { libc::mkdirat(parent.as_raw_fd(), leaf.as_ptr(), 0o700) })?;
        checked(open_at(&parent, &leaf, DIR)?, true, AccessPolicy::Private).map(Self)
    }

    fn existing(&self, leaf: &OsStr, mode: i32, policy: AccessPolicy) -> io::Result<File> {
        let leaf = name(leaf)?;
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: stat points to writable storage. Reject special files before
        // opening, then recheck the object using the actual descriptor.
        result(unsafe {
            libc::fstatat(
                self.0.as_raw_fd(),
                leaf.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        })?;
        // SAFETY: fstatat succeeded and initialized the structure.
        let stat = unsafe { stat.assume_init() };
        if stat.st_mode & libc::S_IFMT != libc::S_IFREG || stat.st_nlink != 1 {
            return Err(denied());
        }
        checked(open_at(&self.0, &leaf, mode)?, false, policy)
    }

    pub(super) fn file_identity(
        &self,
        leaf: &OsStr,
        policy: AccessPolicy,
    ) -> io::Result<FileIdentity> {
        identity(&self.existing(leaf, libc::O_RDONLY, policy)?)
    }

    pub(super) fn open_file(&self, leaf: &OsStr, policy: AccessPolicy) -> io::Result<File> {
        self.existing(leaf, libc::O_RDWR, policy)
    }

    pub(super) fn create_file(&self, leaf: &OsStr) -> io::Result<File> {
        let flags = libc::O_CREAT | libc::O_EXCL | libc::O_RDWR;
        checked(
            open_at(&self.0, &name(leaf)?, flags)?,
            false,
            AccessPolicy::Private,
        )
    }

    pub(super) fn publish(
        &self,
        from: &OsStr,
        to: &OsStr,
        mode: PublishMode,
        _file: &File,
    ) -> io::Result<()> {
        let fd = self.0.as_raw_fd();
        let (from, to) = (name(from)?, name(to)?);
        // SAFETY: Each rename operates on two live C strings relative to a
        // single retained directory. Exclusive publication never falls back.
        let status = unsafe {
            match mode {
                PublishMode::Replace => libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()),
                #[cfg(target_os = "linux")]
                PublishMode::NoReplace => libc::syscall(
                    libc::SYS_renameat2,
                    fd,
                    from.as_ptr(),
                    fd,
                    to.as_ptr(),
                    libc::RENAME_NOREPLACE,
                ) as i32,
                #[cfg(target_os = "macos")]
                PublishMode::NoReplace => {
                    libc::renameatx_np(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_EXCL)
                }
            }
        };
        match result(status) {
            Err(e)
                if mode == PublishMode::NoReplace
                    && matches!(
                        e.raw_os_error(),
                        Some(libc::ENOSYS | libc::EINVAL | libc::ENOTSUP)
                    ) =>
            {
                Err(io::Error::new(io::ErrorKind::Unsupported, e))
            }
            other => other,
        }
    }

    pub(super) fn remove(&self, leaf: &OsStr, _file: &File) -> io::Result<()> {
        let leaf = name(leaf)?;
        // SAFETY: The directory is open and leaf is a single C string.
        result(unsafe { libc::unlinkat(self.0.as_raw_fd(), leaf.as_ptr(), 0) })
    }

    pub(super) fn sync(&self) -> io::Result<()> {
        self.0.sync_all()
    }
}

fn result(status: i32) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
