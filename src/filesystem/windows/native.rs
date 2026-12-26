//! Keep creation, rename and removal anchored to kernel objects. The Win32
//! equivalents taking absolute paths would need to resolve the drive again.

use super::{PublishMode, invalid, security::Descriptor};
use std::{
    ffi::OsStr,
    fs::File,
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle},
    },
    ptr::{null, null_mut},
};
use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
            FILE_OPEN_REPARSE_POINT, FILE_RENAME_INFORMATION, FILE_RENAME_POSIX_SEMANTICS,
            FILE_RENAME_REPLACE_IF_EXISTS, FILE_SYNCHRONOUS_IO_NONALERT, FileFsDeviceInformation,
            FileRenameInformation, FileRenameInformationEx, NtCreateFile,
            NtQueryVolumeInformationFile, NtSetInformationFile,
        },
        System::SystemServices::{FILE_FS_DEVICE_INFORMATION, FILE_REMOTE_DEVICE},
    },
    Win32::{
        Foundation::{
            NTSTATUS, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, STATUS_INVALID_INFO_CLASS,
            STATUS_NOT_SUPPORTED, STATUS_OBJECT_NAME_COLLISION, STATUS_SUCCESS, UNICODE_STRING,
        },
        Storage::FileSystem::{
            FILE_ATTRIBUTE_NORMAL, FILE_DEVICE_DISK, FILE_DISPOSITION_FLAG_DELETE,
            FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO_EX, FILE_READ_ATTRIBUTES,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE,
            FileDispositionInfoEx, GetVolumeInformationByHandleW, READ_CONTROL, SYNCHRONIZE,
            SetFileInformationByHandle,
        },
        System::{IO::IO_STATUS_BLOCK, SystemServices::FILE_PERSISTENT_ACLS},
    },
};

fn check_status(status: NTSTATUS) -> io::Result<()> {
    match status {
        STATUS_SUCCESS => Ok(()),
        STATUS_OBJECT_NAME_COLLISION => Err(io::ErrorKind::AlreadyExists.into()),
        STATUS_INVALID_INFO_CLASS | STATUS_NOT_SUPPORTED => Err(io::ErrorKind::Unsupported.into()),
        _ => {
            // SAFETY: The conversion takes an NT status value and no pointers.
            let code = unsafe { RtlNtStatusToDosError(status) };
            Err(io::Error::from_raw_os_error(code as i32))
        }
    }
}

pub(super) fn check_volume(root: &File) -> io::Result<()> {
    let mut device = FILE_FS_DEVICE_INFORMATION::default();
    let mut ios = IO_STATUS_BLOCK::default();
    // SAFETY: The root handle is synchronous. Both output buffers live until return.
    check_status(unsafe {
        NtQueryVolumeInformationFile(
            root.as_raw_handle(),
            &mut ios,
            (&raw mut device).cast(),
            size_of::<FILE_FS_DEVICE_INFORMATION>() as u32,
            FileFsDeviceInformation,
        )
    })?;
    if device.DeviceType != FILE_DEVICE_DISK || device.Characteristics & FILE_REMOTE_DEVICE != 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "expected a local disk",
        ));
    }
    let mut flags = 0;
    // SAFETY: Only the file-system flags are requested. Other outputs are optional.
    let ok = unsafe {
        GetVolumeInformationByHandleW(
            root.as_raw_handle(),
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            &mut flags,
            null_mut(),
            0,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if flags & FILE_PERSISTENT_ACLS == 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "volume lacks persistent ACLs",
        ));
    }
    Ok(())
}

enum Kind {
    Ancestor,
    Root,
    File(u32),
}

pub(super) fn drive_root(drive: u8, last: bool) -> io::Result<File> {
    if !drive.is_ascii_alphabetic() {
        return Err(invalid());
    }
    let name = format!(r"\??\{}:\", char::from(drive));
    let kind = if last { Kind::Root } else { Kind::Ancestor };
    open(None, OsStr::new(&name), kind, None)
}

pub(super) fn directory(
    parent: &File,
    name: &OsStr,
    last: bool,
    descriptor: Option<&Descriptor>,
) -> io::Result<File> {
    let kind = if last { Kind::Root } else { Kind::Ancestor };
    open(Some(parent), name, kind, descriptor)
}

pub(super) fn file(
    parent: &File,
    name: &OsStr,
    access: u32,
    descriptor: Option<&Descriptor>,
) -> io::Result<File> {
    open(Some(parent), name, Kind::File(access), descriptor)
}

fn open(
    parent: Option<&File>,
    name: &OsStr,
    kind: Kind,
    descriptor: Option<&Descriptor>,
) -> io::Result<File> {
    let mut wide = name.encode_wide().collect::<Vec<_>>();
    let length = u16::try_from(wide.len() * 2).map_err(|_| invalid())?;
    let name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: wide.as_mut_ptr(),
    };
    let attrs = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.map_or(null_mut(), AsRawHandle::as_raw_handle),
        ObjectName: &name,
        Attributes: OBJ_CASE_INSENSITIVE,
        SecurityDescriptor: descriptor.map_or(null(), Descriptor::as_ptr),
        ..Default::default()
    };
    // Retain traversable ancestors without delete sharing. Regular files
    // allow readers to keep the old contents open across an atomic replace.
    let (access, share, options) = match kind {
        Kind::Ancestor => (FILE_TRAVERSE, 0, FILE_DIRECTORY_FILE),
        Kind::Root => (READ_CONTROL | FILE_TRAVERSE, 0, FILE_DIRECTORY_FILE),
        Kind::File(access) => (
            READ_CONTROL | access,
            FILE_SHARE_DELETE,
            FILE_NON_DIRECTORY_FILE,
        ),
    };
    let disposition = if descriptor.is_some() {
        FILE_CREATE
    } else {
        FILE_OPEN
    };
    let mut handle = null_mut();
    let mut ios = IO_STATUS_BLOCK::default();
    // SAFETY: The counted UTF-16 name, parent handle, optional security descriptor
    // and NT output buffers are valid for the entire synchronous operation.
    check_status(unsafe {
        NtCreateFile(
            &mut handle,
            access | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
            &attrs,
            &mut ios,
            null(),
            FILE_ATTRIBUTE_NORMAL,
            share | FILE_SHARE_READ | FILE_SHARE_WRITE,
            disposition,
            options | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
            null(),
            0,
        )
    })?;
    // SAFETY: NtCreateFile succeeded and transferred one fresh synchronous handle.
    Ok(unsafe { File::from_raw_handle(handle) })
}

pub(super) fn rename(
    directory: &File,
    stage: &File,
    destination: &OsStr,
    mode: PublishMode,
) -> io::Result<()> {
    let units = destination.encode_wide().collect::<Vec<_>>();
    let name_bytes = u16::try_from(units.len() * 2).map_err(|_| invalid())?;
    let size = size_of::<FILE_RENAME_INFORMATION>() + usize::from(name_bytes);
    let mut buffer = vec![0usize; size.div_ceil(size_of::<usize>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
    // A single rename decides collisions. Never fall back to copying or linking.
    let (class, flags) = match mode {
        PublishMode::NoReplace => (FileRenameInformation, 0),
        PublishMode::Replace => (
            FileRenameInformationEx,
            FILE_RENAME_REPLACE_IF_EXISTS | FILE_RENAME_POSIX_SEMANTICS,
        ),
    };
    let mut ios = IO_STATUS_BLOCK::default();
    // SAFETY: The pointer-aligned allocation holds the header and trailing UTF-16
    // name. Zero flags also set the legacy ReplaceIfExists boolean to false.
    // Both handles and the complete buffer outlive the synchronous rename.
    check_status(unsafe {
        (*info).Anonymous.Flags = flags;
        (*info).RootDirectory = directory.as_raw_handle();
        (*info).FileNameLength = u32::from(name_bytes);
        std::ptr::copy_nonoverlapping(
            units.as_ptr(),
            (&raw mut (*info).FileName).cast::<u16>(),
            units.len(),
        );
        NtSetInformationFile(
            stage.as_raw_handle(),
            &mut ios,
            info.cast(),
            size as u32,
            class,
        )
    })
}

pub(super) fn remove(stage: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO_EX {
        Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
    };
    // SAFETY: This verified handle was opened with DELETE access. The input has
    // the structure and size required by FileDispositionInfoEx.
    let ok = unsafe {
        SetFileInformationByHandle(
            stage.as_raw_handle(),
            FileDispositionInfoEx,
            (&raw const info).cast(),
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
