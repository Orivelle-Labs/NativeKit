//! Nonblocking, whole-file locks for cooperating processes.
//!
//! The caller chooses and opens a stable lock file. A lock covers the open
//! file, not its path. Replacing or deleting the path can let another process
//! lock a different file. Keep the lock file in place across acquisitions.
//! Ordinary reads and writes by other processes are platform dependent.

use std::fs::File;
use std::{fmt, io};

pub use std::fs::TryLockError;

/// How this acquisition interacts with independent lock holders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockMode {
    /// Allows other shared locks, but excludes an exclusive lock.
    Shared,
    /// Excludes both shared and exclusive locks.
    Exclusive,
}

/// Owns the file and releases its lock on drop.
///
/// Drop cannot report errors. Use [`LockGuard::unlock`] when the caller needs
/// to observe the result. Dropping this guard never deletes the lock file.
#[must_use = "dropping the guard releases the lock"]
pub struct LockGuard {
    file: Option<File>,
    mode: LockMode,
}

impl fmt::Debug for LockGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LockGuard")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl LockGuard {
    /// Returns the mode acquired by this guard.
    pub fn mode(&self) -> LockMode {
        self.mode
    }

    /// Releases the lock and closes the owned file, consuming the guard.
    ///
    /// # Errors
    ///
    /// Returns the operating system's unlock error. The file is closed even
    /// on error and the guard will not issue a second unlock.
    pub fn unlock(mut self) -> io::Result<()> {
        self.release()
    }

    fn release(&mut self) -> io::Result<()> {
        if let Some(file) = self.file.take() {
            file.unlock()?;
        }
        Ok(())
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

/// Attempts to lock a file once without waiting for other holders.
///
/// Pass a freshly opened, unlocked file dedicated to this guard. Open it
/// for reading and writing for portability. Do not retain duplicate handles
/// or pass a clone of an already locked file. Re-locking through a duplicate
/// has platform-dependent behavior and can deadlock.
///
/// The guard owns the file on success. On failure the file is closed. This
/// function does not create, truncate, validate or remove a path.
///
/// # Errors
///
/// [`TryLockError::WouldBlock`] means a conflicting lock is held.
/// [`TryLockError::Error`] preserves all other I/O failures.
pub fn try_lock(file: File, mode: LockMode) -> Result<LockGuard, TryLockError> {
    match mode {
        LockMode::Shared => file.try_lock_shared()?,
        LockMode::Exclusive => file.try_lock()?,
    }
    Ok(LockGuard {
        file: Some(file),
        mode,
    })
}
