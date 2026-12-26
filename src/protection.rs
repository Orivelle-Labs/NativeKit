//! Current-user data protection, without a file format or a credential store.
//!
//! On Windows this uses noninteractive DPAPI with the exact context bytes as
//! additional entropy. Store the returned bytes unchanged. Use a stable,
//! nonempty context per purpose and provision separate size budgets for clear
//! and protected data. The host owns versioning and migration.
//!
//! Other platforms return [`io::ErrorKind::Unsupported`]. No fallback writes
//! cleartext. Protection at rest does not isolate processes running as the
//! same user and does not establish the origin of a record.

use std::{fmt, io};
use zeroize::Zeroizing;

/// Maximum sizes in bytes, applied in both directions.
///
/// Ciphertext needs room for platform metadata. Check the length of a stored
/// record before allocating a buffer to read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Maximum size of cleartext.
    pub plaintext: usize,
    /// Maximum size of the platform blob.
    pub ciphertext: usize,
}

/// Owned cleartext. Its allocation is wiped on drop. The caller is responsible
/// for the lifetime and erasure of any copies it makes.
pub struct SecretBytes(Zeroizing<Vec<u8>>);

impl SecretBytes {
    /// Borrows the cleartext without making an additional copy.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretBytes([REDACTED])")
    }
}

/// Protect nonempty bytes for the current user. The input remains caller-owned.
///
/// # Errors
///
/// Returns an error for invalid input, an unsupported platform, an OS error,
/// or an output larger than the configured ciphertext limit.
pub fn seal(context: &[u8], data: &[u8], limits: Limits) -> io::Result<Vec<u8>> {
    validate(context, data, limits.plaintext, limits.ciphertext)?;
    platform::transform(context, data, limits.ciphertext, Operation::Seal)
}

/// Unprotect a blob using the original user's profile and exact context.
///
/// # Errors
///
/// Rejects empty or oversized input, unsupported platforms, failed system
/// operations, and empty or oversized output. Validate the decoded record's
/// schema before using it.
pub fn open(context: &[u8], data: &[u8], limits: Limits) -> io::Result<SecretBytes> {
    validate(context, data, limits.ciphertext, limits.plaintext)?;
    platform::transform(context, data, limits.plaintext, Operation::Open)
        .map(|bytes| SecretBytes(Zeroizing::new(bytes)))
}

#[derive(Clone, Copy)]
enum Operation {
    Seal,
    Open,
}

fn validate(context: &[u8], input: &[u8], input_max: usize, output_max: usize) -> io::Result<()> {
    let valid = |len| (1..=u32::MAX as usize).contains(&len);
    if !valid(context.len())
        || !valid(input_max)
        || !valid(output_max)
        || !(1..=input_max).contains(&input.len())
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(())
}

#[cfg(not(windows))]
mod platform {
    use super::*;

    pub(super) fn transform(_: &[u8], _: &[u8], _: usize, _: Operation) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB as Blob, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    use zeroize::Zeroize;

    struct Output(Blob);

    impl Drop for Output {
        fn drop(&mut self) {
            if !self.0.pbData.is_null() {
                let len = self.0.cbData as usize;
                // SAFETY: DPAPI allocates cbData writable bytes using the local
                // allocator. This guard is the only owner of that allocation.
                unsafe {
                    if len <= isize::MAX as usize {
                        std::slice::from_raw_parts_mut(self.0.pbData, len).zeroize();
                    }
                    LocalFree(self.0.pbData.cast());
                }
            }
        }
    }

    pub(super) fn transform(
        context: &[u8],
        input: &[u8],
        limit: usize,
        op: Operation,
    ) -> io::Result<Vec<u8>> {
        let blob = |data: &[u8]| Blob {
            cbData: data.len() as u32,
            pbData: data.as_ptr().cast_mut(),
        };
        let mut output = Output(Blob::default());
        // SAFETY: Both inputs are read-only for the duration of the synchronous
        // call. validate checked both lengths fit in a DWORD. No prompts or
        // machine-scope flags are used. The descriptor starts out empty.
        let ok = unsafe {
            match op {
                Operation::Seal => CryptProtectData(
                    &blob(input),
                    null(),
                    &blob(context),
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output.0,
                ),
                Operation::Open => CryptUnprotectData(
                    &blob(input),
                    null_mut(),
                    &blob(context),
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output.0,
                ),
            }
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let len = output.0.cbData as usize;
        if output.0.pbData.is_null() || !(1..=limit.min(isize::MAX as usize)).contains(&len) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // SAFETY: The successful call initialized these bytes and the guard
        // remains alive throughout the copy, including the allocation.
        Ok(unsafe { std::slice::from_raw_parts(output.0.pbData, len) }.to_vec())
    }
}
