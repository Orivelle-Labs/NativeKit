//! Local disk directories. Only the drive root is opened by absolute name.
//! All other lookups are single-component, relative to a retained handle.

use super::{AccessPolicy, FileIdentity, PublishMode, invalid, leaf};
use std::{
    ffi::OsStr,
    fs::File,
    io,
    os::windows::io::AsRawHandle,
    path::{Component, Path, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_ID_INFO, FileIdInfo, GetFileInformationByHandle,
    GetFileInformationByHandleEx,
};

mod native;
mod security;

#[cfg(test)]
mod tests;

fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "untrusted filesystem object",
    )
}

pub(super) fn identity(file: &File) -> io::Result<FileIdentity> {
    let mut id = FILE_ID_INFO::default();
    // SAFETY: The handle stays open and the output has the layout required by FileIdInfo.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileIdInfo,
            (&raw mut id).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(FileIdentity(
        id.VolumeSerialNumber,
        u128::from_le_bytes(id.FileId.Identifier),
    ))
}

fn check_kind(file: &File, directory: bool) -> io::Result<()> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: The API initializes a caller-owned fixed-size structure.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != directory
        || (!directory && info.nNumberOfLinks != 1)
    {
        return Err(denied());
    }
    Ok(())
}

pub(super) struct Directory {
    root: File,
    _ancestors: Vec<File>,
    user: security::User,
}

impl Directory {
    pub(super) fn open(path: &Path, policy: AccessPolicy) -> io::Result<Self> {
        Self::resolve(path, policy, false)
    }

    pub(super) fn create(path: &Path) -> io::Result<Self> {
        Self::resolve(path, AccessPolicy::Private, true)
    }

    fn resolve(path: &Path, policy: AccessPolicy, create: bool) -> io::Result<Self> {
        let mut components = path.components();
        let Some(Component::Prefix(prefix)) = components.next() else {
            return Err(invalid());
        };
        let (Prefix::Disk(drive) | Prefix::VerbatimDisk(drive)) = prefix.kind() else {
            return Err(invalid());
        };
        if components.next() != Some(Component::RootDir) {
            return Err(invalid());
        }
        let mut components = components.peekable();
        if create && components.peek().is_none() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }

        let user = security::User::current()?;
        let mut ancestors = Vec::new();
        let mut root = native::drive_root(drive, components.peek().is_none())?;
        native::check_volume(&root)?;
        check_kind(&root, true)?;
        while let Some(part) = components.next() {
            let Component::Normal(name) = part else {
                return Err(invalid());
            };
            let last = components.peek().is_none();
            let descriptor = if create && last {
                Some(user.descriptor(true)?)
            } else {
                None
            };
            let next = native::directory(&root, leaf(name)?, last, descriptor.as_ref())?;
            check_kind(&next, true)?;
            ancestors.push(root);
            root = next;
        }
        user.check(&root, policy)?;
        identity(&root)?;
        Ok(Self {
            root,
            _ancestors: ancestors,
            user,
        })
    }

    fn existing(&self, name: &OsStr, policy: AccessPolicy, access: u32) -> io::Result<File> {
        let file = native::file(&self.root, name, access, None)?;
        check_kind(&file, false)?;
        self.user.check(&file, policy)?;
        Ok(file)
    }

    pub(super) fn file_identity(
        &self,
        name: &OsStr,
        policy: AccessPolicy,
    ) -> io::Result<FileIdentity> {
        identity(&self.existing(name, policy, 0)?)
    }

    pub(super) fn open_file(&self, name: &OsStr, policy: AccessPolicy) -> io::Result<File> {
        self.existing(name, policy, FILE_GENERIC_READ | FILE_GENERIC_WRITE)
    }

    pub(super) fn create_file(&self, name: &OsStr) -> io::Result<File> {
        let descriptor = self.user.descriptor(false)?;
        let file = native::file(
            &self.root,
            name,
            FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE,
            Some(&descriptor),
        )?;
        check_kind(&file, false)?;
        self.user.check(&file, AccessPolicy::Private)?;
        Ok(file)
    }

    pub(super) fn publish(
        &self,
        _from: &OsStr,
        to: &OsStr,
        mode: PublishMode,
        stage: &File,
    ) -> io::Result<()> {
        native::rename(&self.root, stage, to, mode)
    }

    pub(super) fn remove(&self, _name: &OsStr, stage: &File) -> io::Result<()> {
        native::remove(stage)
    }

    pub(super) fn sync(&self) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "directory sync is unavailable on Windows",
        ))
    }
}
