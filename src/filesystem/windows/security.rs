//! Inspect the descriptor on the open handle. Never repair existing permissions.

use super::{AccessPolicy, denied};
use std::{
    ffi::{CStr, c_void},
    fs::File,
    io,
    mem::offset_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{GENERIC_EXECUTE, GENERIC_READ, LocalFree},
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL,
        Authorization::{
            ConvertSidToStringSidA, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetSecurityInfo, SDDL_REVISION_1, SE_FILE_OBJECT,
        },
        DACL_SECURITY_INFORMATION, GetAce, GetTokenInformation, INHERIT_ONLY_ACE, IsValidAcl,
        IsValidSid, OWNER_SECURITY_INFORMATION, PSID, SECURITY_DESCRIPTOR, SECURITY_MAX_SID_SIZE,
        TOKEN_QUERY, TOKEN_USER, TokenUser,
    },
    Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ},
    System::{
        SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE},
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

const SYSTEM: &str = "S-1-5-18";
const ADMINISTRATORS: &str = "S-1-5-32-544";
const READ_ONLY: u32 = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE | GENERIC_READ | GENERIC_EXECUTE;

struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: Each Local owns a single allocation returned by a security API.
        unsafe { LocalFree(self.0) };
    }
}

pub(super) struct Descriptor {
    allocation: Local,
}

impl Descriptor {
    fn from_sddl(text: &str) -> io::Result<Self> {
        let wide = text.encode_utf16().chain([0]).collect::<Vec<_>>();
        let mut descriptor = null_mut();
        // SAFETY: The input is NUL-terminated. On success the API transfers one
        // self-relative security descriptor, released by Local.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            allocation: Local(descriptor),
        })
    }

    pub(super) fn as_ptr(&self) -> *const SECURITY_DESCRIPTOR {
        self.allocation.0.cast()
    }
}

/// The caller keeps the storage containing the complete SID alive.
unsafe fn sid_string(sid: PSID) -> io::Result<String> {
    // SAFETY: The caller supplied storage for the SID and its subauthorities.
    if sid.is_null() || unsafe { IsValidSid(sid) } == 0 {
        return Err(denied());
    }
    let mut text = null_mut();
    // SAFETY: The validated SID is live. The allocated SID string is ASCII.
    if unsafe { ConvertSidToStringSidA(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _allocation = Local(text.cast());
    // SAFETY: The returned string is NUL-terminated and still owned here.
    unsafe { CStr::from_ptr(text.cast()) }
        .to_str()
        .map(str::to_owned)
        .map_err(|_| denied())
}

pub(super) struct User(String);

impl User {
    pub(super) fn current() -> io::Result<Self> {
        let mut handle = null_mut();
        // SAFETY: The process pseudo-handle is valid, and handle is an output.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: OpenProcessToken succeeded, transferring one token handle.
        let token = unsafe { OwnedHandle::from_raw_handle(handle) };
        #[repr(C)]
        struct TokenBuffer {
            user: TOKEN_USER,
            sid: [u8; SECURITY_MAX_SID_SIZE as usize],
        }
        let mut buffer = TokenBuffer {
            user: TOKEN_USER::default(),
            sid: [0; SECURITY_MAX_SID_SIZE as usize],
        };
        let mut length = 0;
        // SAFETY: TokenBuffer is aligned for TOKEN_USER with room for its SID.
        let ok = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                (&raw mut buffer).cast(),
                size_of::<TokenBuffer>() as u32,
                &mut length,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: The SID is backed by the still-live token information buffer.
        unsafe { sid_string(buffer.user.User.Sid) }.map(Self)
    }

    pub(super) fn descriptor(&self, directory: bool) -> io::Result<Descriptor> {
        let sid = &self.0;
        let flags = if directory { "OICI" } else { "" };
        // Protect the DACL from the parent at creation. Descendants can inherit
        // the same grants, but every existing object is validated independently.
        Descriptor::from_sddl(&format!(
            "O:{sid}D:P(A;{flags};FA;;;{sid})(A;{flags};FA;;;SY)"
        ))
    }

    pub(super) fn check(&self, file: &File, policy: AccessPolicy) -> io::Result<()> {
        let mut owner = null_mut();
        let mut acl = null_mut();
        let mut descriptor = null_mut();
        // SAFETY: The handle has READ_CONTROL. The owner and ACL outputs borrow
        // the descriptor returned in the last argument.
        let status = unsafe {
            GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut acl,
                null_mut(),
                &mut descriptor,
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let _allocation = Local(descriptor);
        // SAFETY: GetSecurityInfo returned the owner in the live descriptor.
        let owner = unsafe { sid_string(owner)? };
        if owner != self.0
            && !(policy == AccessPolicy::TrustedWriters
                && matches!(owner.as_str(), SYSTEM | ADMINISTRATORS))
        {
            return Err(denied());
        }
        // SAFETY: GetSecurityInfo returned an optional ACL within the descriptor.
        if acl.is_null() || unsafe { IsValidAcl(acl) } == 0 {
            return Err(denied());
        }
        // SAFETY: The checked ACL is immutable and live until this method returns.
        unsafe { self.check_grants(acl, policy) }
    }

    unsafe fn check_grants(&self, acl: *const ACL, policy: AccessPolicy) -> io::Result<()> {
        let mut user_grant = false;
        // SAFETY: The caller validated the ACL and owns its storage.
        let count = unsafe { (*acl).AceCount };
        for index in 0..count {
            let mut raw = null_mut();
            // SAFETY: The index is in bounds and the output points into the ACL.
            if unsafe { GetAce(acl, u32::from(index), &mut raw) } == 0 || raw.is_null() {
                return Err(denied());
            }
            // SAFETY: GetAce on a valid ACL returns an aligned ACE header.
            let header = unsafe { *raw.cast::<ACE_HEADER>() };
            if u32::from(header.AceFlags) & INHERIT_ONLY_ACE != 0 {
                continue;
            }
            match u32::from(header.AceType) {
                ACCESS_DENIED_ACE_TYPE => continue,
                ACCESS_ALLOWED_ACE_TYPE => {}
                _ => return Err(denied()),
            }
            // An ordinary SID has an eight-byte prefix and a variable number
            // of four-byte subauthorities. Keep the SID inside this one ACE.
            const OFFSET: usize = offset_of!(ACCESS_ALLOWED_ACE, SidStart);
            let size = usize::from(header.AceSize);
            if size < OFFSET + 8 {
                return Err(denied());
            }
            // SAFETY: The checked prefix contains the SID's SubAuthorityCount.
            let sid = unsafe { raw.cast::<u8>().add(OFFSET) };
            // SAFETY: Byte one is within the checked SID prefix.
            if OFFSET + 8 + 4 * usize::from(unsafe { *sid.add(1) }) > size {
                return Err(denied());
            }
            // SAFETY: The full SID fits and its backing ACL remains live.
            let principal = unsafe { sid_string(sid.cast())? };
            // SAFETY: This allow ACE includes a complete mask before its SID.
            let mask = unsafe { (*raw.cast::<ACCESS_ALLOWED_ACE>()).Mask };
            if principal == self.0 {
                user_grant |= mask != 0;
            } else if principal != SYSTEM
                && !(policy == AccessPolicy::TrustedWriters
                    && (principal == ADMINISTRATORS || mask & !READ_ONLY == 0))
            {
                return Err(denied());
            }
        }
        if policy == AccessPolicy::Private && !user_grant {
            return Err(denied());
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn fixture_descriptor(&self, extra: &str) -> io::Result<Descriptor> {
        let sid = &self.0;
        Descriptor::from_sddl(&format!("O:{sid}D:P(A;;FA;;;{sid}){extra}"))
    }
}
