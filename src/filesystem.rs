//! Private files and same-directory publication on local filesystems.
//!
//! Start from an absolute, application-controlled path. A directory handle
//! anchors all later operations. Names are single components. Opening a root
//! rejects symbolic links and Windows reparse points in its path. The policy
//! applies to the selected root and its files, not to the entire parent tree.
//!
//! Use a trusted parent when creating a root. Coordinate writers running under
//! the same identity. A peer with authority to rename files can also change
//! a name after any check. File identity is for comparison while a handle
//! remains open, not a permanent identifier. Do not use these operations on a
//! live database or its journal.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Component, Path};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fmt, process};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

/// Required access on an existing directory or file. New files are private.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessPolicy {
    /// Only the current user (and SYSTEM on Windows) may have data access.
    Private,
    /// Additional readers are permitted. Other writers are rejected except
    /// for SYSTEM and local administrators on Windows.
    TrustedWriters,
}

/// What to do if the destination already exists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PublishMode {
    /// Publish only under a vacant name, atomically.
    #[default]
    NoReplace,
    /// Atomically replace an eligible existing file, or create a new one.
    Replace,
}

/// Requested synchronization. These operations cannot compensate for a
/// filesystem or device that does not honor flush requests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Durability {
    /// No explicit sync.
    None,
    /// Sync the staged file before rename.
    #[default]
    Data,
    /// Additionally sync the directory after rename. Unsupported on Windows.
    DataAndDirectory,
}

/// The default protects existing files against replacement and syncs the data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WriteOptions {
    /// Replacement policy.
    pub mode: PublishMode,
    /// Requested level of synchronization.
    pub durability: Durability,
}

/// Volume and file identity, comparable across handles to the same file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileIdentity(u64, u128);

/// Obtain the identity of an open file without reopening its path.
pub fn identity(file: &File) -> io::Result<FileIdentity> {
    platform::identity(file)
}

/// The side of the atomic rename on which a write failed.
#[derive(Debug)]
pub enum WriteError {
    /// Creation, validation, synchronization, or rename failed.
    BeforePublish(io::Error),
    /// Rename succeeded but identity verification or directory sync failed.
    /// Inspect the destination before deciding whether to retry.
    AfterPublish(io::Error),
}

impl WriteError {
    /// The underlying I/O error, including its platform error code if present.
    pub fn io_error(&self) -> &io::Error {
        match self {
            Self::BeforePublish(e) | Self::AfterPublish(e) => e,
        }
    }
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BeforePublish(e) => write!(f, "could not publish file: {e}"),
            Self::AfterPublish(e) => write!(f, "published file needs verification: {e}"),
        }
    }
}

impl std::error::Error for WriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.io_error())
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "invalid local path or file name",
    )
}

fn leaf(name: &OsStr) -> io::Result<&OsStr> {
    let mut parts = Path::new(name).components();
    if parts.next() != Some(Component::Normal(name))
        || parts.next().is_some()
        || name.as_encoded_bytes().contains(&0)
    {
        return Err(invalid());
    }
    #[cfg(windows)]
    {
        let text = name.to_str().ok_or_else(invalid)?;
        let stem = text
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        let device = stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"));
        if text.ends_with(['.', ' '])
            || text.contains([':', '*', '?', '"', '<', '>', '|'])
            || text.chars().any(|c| c.is_ascii_control())
            || matches!(
                stem.as_str(),
                "NUL" | "CON" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
            )
            || device.is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s))
        {
            return Err(invalid());
        }
    }
    Ok(name)
}

fn root_path(path: &Path) -> io::Result<&Path> {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(invalid());
    }
    Ok(path)
}

/// A checked local directory. Each operation addresses one direct child.
pub struct Directory {
    inner: platform::Directory,
    policy: AccessPolicy,
}

impl Directory {
    /// Open an existing directory under the given access policy.
    pub fn open(path: impl AsRef<Path>, policy: AccessPolicy) -> io::Result<Self> {
        let inner = platform::Directory::open(root_path(path.as_ref())?, policy)?;
        Ok(Self { inner, policy })
    }

    /// Exclusively create a private directory in an existing parent.
    pub fn create_private(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = root_path(path.as_ref())?;
        leaf(path.file_name().ok_or_else(invalid)?)?;
        let inner = platform::Directory::create(path)?;
        Ok(Self {
            inner,
            policy: AccessPolicy::Private,
        })
    }

    /// Open an existing, single-link regular file for read and write without truncating it.
    pub fn open_checked(&self, name: impl AsRef<OsStr>) -> io::Result<File> {
        let name = leaf(name.as_ref())?;
        let file = self.inner.open_file(name, self.policy)?;
        self.verify(name, &file, self.policy)?;
        Ok(file)
    }

    /// Atomically reserve a new private file. Its name is immediately visible.
    /// Use [`Self::atomic_write`] for complete-file publication.
    pub fn create_new(&self, name: impl AsRef<OsStr>) -> io::Result<File> {
        let name = leaf(name.as_ref())?;
        let file = self.inner.create_file(name)?;
        self.verify(name, &file, AccessPolicy::Private)?;
        Ok(file)
    }

    /// Recheck a file's policy and whether the name still refers to this handle.
    pub fn verify_identity(&self, name: impl AsRef<OsStr>, file: &File) -> io::Result<()> {
        self.verify(leaf(name.as_ref())?, file, self.policy)
    }

    fn verify(&self, name: &OsStr, file: &File, policy: AccessPolicy) -> io::Result<()> {
        if identity(file)? != self.inner.file_identity(name, policy)? {
            return Err(io::Error::other("file identity changed"));
        }
        Ok(())
    }

    /// Create a private file for streaming writes before publication.
    pub fn stage(&self) -> io::Result<StagedFile<'_>> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        for _ in 0..64 {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = OsString::from(format!(".nativekit-{}-{id}.tmp", process::id()));
            match self.create_new(&name) {
                Ok(file) => {
                    return Ok(StagedFile {
                        directory: self,
                        file,
                        name: Some(name),
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// Write a private file and publish it with a single same-directory rename.
    pub fn atomic_write(
        &self,
        name: impl AsRef<OsStr>,
        bytes: &[u8],
        options: WriteOptions,
    ) -> Result<FileIdentity, WriteError> {
        let name = leaf(name.as_ref()).map_err(WriteError::BeforePublish)?;
        let mut staged = self.stage().map_err(WriteError::BeforePublish)?;
        staged.write_all(bytes).map_err(WriteError::BeforePublish)?;
        staged.publish(name, options)
    }
}

/// An unpublished private file. Drop attempts to remove the same file if its
/// identity is unchanged. Process termination may leave a private staging file.
#[must_use = "write and publish the staged file or drop it to discard it"]
pub struct StagedFile<'a> {
    directory: &'a Directory,
    file: File,
    name: Option<OsString>,
}

impl Write for StagedFile<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.file.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl StagedFile<'_> {
    /// Publish the staged bytes. The returned identity belongs to the new file.
    /// No fallback to copying, linking, deleting the destination or truncating
    /// in place is attempted.
    pub fn publish(
        mut self,
        name: impl AsRef<OsStr>,
        options: WriteOptions,
    ) -> Result<FileIdentity, WriteError> {
        use WriteError::{AfterPublish, BeforePublish};
        let to = leaf(name.as_ref()).map_err(BeforePublish)?;
        let from = self.name.as_deref().expect("unpublished staging name");
        let dir = self.directory;
        let prepare = || -> io::Result<FileIdentity> {
            if cfg!(windows) && options.durability == Durability::DataAndDirectory {
                return Err(io::ErrorKind::Unsupported.into());
            }
            let id = identity(&self.file)?;
            match dir.inner.file_identity(to, dir.policy) {
                Ok(existing) if existing == id => return Err(invalid()),
                Ok(_) if options.mode == PublishMode::NoReplace => {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                Ok(_) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
            if options.durability != Durability::None {
                self.file.sync_all()?;
            }
            dir.verify(from, &self.file, AccessPolicy::Private)?;
            dir.inner.publish(from, to, options.mode, &self.file)?;
            Ok(id)
        };
        let id = prepare().map_err(BeforePublish)?;
        self.name = None;
        dir.verify(to, &self.file, AccessPolicy::Private)
            .map_err(AfterPublish)?;
        if options.durability == Durability::DataAndDirectory {
            dir.inner.sync().map_err(AfterPublish)?;
        }
        Ok(id)
    }
}

impl Drop for StagedFile<'_> {
    fn drop(&mut self) {
        if let Some(name) = &self.name
            && self
                .directory
                .verify(name, &self.file, AccessPolicy::Private)
                .is_ok()
        {
            let _ = self.directory.inner.remove(name, &self.file);
        }
    }
}
