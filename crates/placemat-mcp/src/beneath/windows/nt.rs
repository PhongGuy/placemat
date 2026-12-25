//! The one open std cannot make yet: NtCreateFile for one name relative to a held folder handle,
//! taking a reparse point as itself. Ported from Rust std's unstable
//! `library/std/src/sys/fs/windows/dir.rs` (1.100.1, MIT); the only unsafe code in the crate.
#![allow(unsafe_code)]
#![deny(clippy::undocumented_unsafe_blocks)]

use std::fs::File;
use std::io;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};

use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
use windows_sys::Wdk::Storage::FileSystem::{
    FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_REPARSE_POINT,
    FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile,
};
use windows_sys::Win32::Foundation::{
    HANDLE, NTSTATUS, RtlNtStatusToDosError, STATUS_OBJECT_NAME_INVALID, STATUS_UNSUCCESSFUL,
    UNICODE_STRING,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ACCESS_RIGHTS, FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_READ_DATA,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, SYNCHRONIZE,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

/// What the name must be: an open of the other kind fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Folder,
    File,
}

/// The access an open asks for; one of the four masks below. Each carries
/// `FILE_READ_ATTRIBUTES`, without which `metadata()` on the handle is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Access(FILE_ACCESS_RIGHTS);

impl Access {
    /// A folder on the way down, and a listed subfolder.
    pub(super) const WALK: Access = Access(FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE);
    /// The folder being listed.
    pub(super) const LIST: Access = Access(Access::WALK.0 | FILE_LIST_DIRECTORY);
    /// The board `read_board` and `render_board` read.
    pub(super) const READ: Access = Access(FILE_READ_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE);
    /// A board entry the listing keeps: its type and length, never its data.
    pub(super) const STAT: Access = Access(FILE_READ_ATTRIBUTES | SYNCHRONIZE);
}

/// A failed NtCreateFile: the status as returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NtError {
    pub(super) status: NTSTATUS,
}

impl NtError {
    /// The status as an OS error, through RtlNtStatusToDosError.
    pub(super) fn io(self) -> io::Error {
        // SAFETY: the call takes a status by value and no pointer. Besides the lookup it only
        // sets the calling thread's last-status value, which nothing here reads.
        let code = unsafe { RtlNtStatusToDosError(self.status) };
        io::Error::from_raw_os_error(code.cast_signed())
    }
}

/// The struct's size, as the field that declares it wants it.
const ATTRIBUTES_BYTES: u32 = size_of::<OBJECT_ATTRIBUTES>() as u32;

/// Opens `name`, one component, relative to `dir`; a reparse point is opened as itself.
/// Names are matched as the file system matches them: case-insensitively on NTFS.
pub(super) fn open_at(dir: &File, name: &str, kind: Kind, access: Access) -> Result<File, NtError> {
    // A UNICODE_STRING counts bytes in a u16; a longer name is refused before the call.
    let wide: Vec<u16> = name.encode_utf16().collect();
    let Some(bytes) = wide
        .len()
        .checked_mul(2)
        .and_then(|b| u16::try_from(b).ok())
    else {
        return Err(NtError {
            status: STATUS_OBJECT_NAME_INVALID,
        });
    };
    let object_name = UNICODE_STRING {
        Length: bytes,
        MaximumLength: bytes,
        Buffer: wide.as_ptr().cast_mut(),
    };
    // No OBJ_CASE_INSENSITIVE, as in std: the system's default makes the lookup case-insensitive anyway.
    let attributes = OBJECT_ATTRIBUTES {
        Length: ATTRIBUTES_BYTES,
        RootDirectory: dir.as_raw_handle(),
        ObjectName: &object_name,
        Attributes: 0,
        SecurityDescriptor: std::ptr::null(),
        SecurityQualityOfService: std::ptr::null(),
    };
    let shape = match kind {
        Kind::Folder => FILE_DIRECTORY_FILE,
        Kind::File => FILE_NON_DIRECTORY_FILE,
    };
    let options = FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT | shape;
    let mut handle: HANDLE = std::ptr::null_mut();
    let mut io_status = IO_STATUS_BLOCK::default();
    // SAFETY: every pointer is to a live local that outlives the call (`wide` backs the name's
    // buffer and is not touched until after it), the root handle is borrowed from `dir`, which
    // stays open for the call, and the allocation size and extended attributes are null with
    // length 0, as NtCreateFile documents for an open.
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access.0,
            &attributes,
            &mut io_status,
            std::ptr::null(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            FILE_OPEN,
            options,
            std::ptr::null(),
            0,
        )
    };
    if status >= 0 && !handle.is_null() {
        // SAFETY: a successful NtCreateFile hands back a new handle that nothing else owns. It
        // was opened with FILE_SYNCHRONOUS_IO_NONALERT, so a read ends before the call returns,
        // as `File` needs.
        return Ok(File::from(unsafe { OwnedHandle::from_raw_handle(handle) }));
    }
    let status = if status < 0 {
        status
    } else {
        STATUS_UNSUCCESSFUL
    };
    Err(NtError { status })
}

/// What the Windows tests build their trees with: junctions, and files and folders carrying a
/// reparse tag that is no link.
#[cfg(test)]
pub(crate) mod fixture {
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::FSCTL_SET_REPARSE_POINT;
    use windows_sys::Win32::System::SystemServices::IO_REPARSE_TAG_AF_UNIX;

    /// A third-party tag, which carries a GUID after the header.
    const THIRD_PARTY_TAG: u32 = 0x0000_1234;

    /// `path` without a `\\?\` prefix, which cmd does not take.
    fn plain(path: &Path) -> PathBuf {
        let text = path.to_string_lossy();
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned())
    }

    /// Makes a junction at `link` to the folder `target`, as `mklink /J` does.
    pub(crate) fn junction(link: &Path, target: &Path) {
        let out = Command::new("cmd")
            .arg("/c")
            .arg("mklink")
            .arg("/J")
            .arg(plain(link))
            .arg(plain(target))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "mklink /J failed: {} {}",
            String::from_utf8_lossy(&out.stdout).trim(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }

    /// Makes an empty file at `path` carrying IO_REPARSE_TAG_AF_UNIX, what a bound AF_UNIX
    /// socket leaves behind.
    pub(crate) fn tagged_file(path: &Path) {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .unwrap();
        set_reparse(&file, &header(IO_REPARSE_TAG_AF_UNIX, 0)).unwrap();
    }

    /// Gives the empty folder at `path` a third-party tag.
    pub(crate) fn tag_folder(path: &Path) {
        let folder = OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .unwrap();
        let payload = [1u8, 2, 3, 4];
        let mut buffer = header(THIRD_PARTY_TAG, payload.len());
        buffer.extend(0x5a5a_1234_9876_fedc_0000_1111_2222_3333_u128.to_le_bytes());
        buffer.extend(payload);
        set_reparse(&folder, &buffer).unwrap();
    }

    /// A reparse buffer's header: the tag, the payload's length, a reserved zero.
    fn header(tag: u32, payload: usize) -> Vec<u8> {
        let mut buffer = Vec::with_capacity(8);
        buffer.extend(tag.to_le_bytes());
        buffer.extend(u16::try_from(payload).unwrap().to_le_bytes());
        buffer.extend(0u16.to_le_bytes());
        buffer
    }

    fn set_reparse(file: &File, buffer: &[u8]) -> io::Result<()> {
        let len = u32::try_from(buffer.len()).unwrap();
        let mut returned = 0u32;
        // SAFETY: the input buffer is live and its length is passed; there is no output buffer
        // and no overlapped structure, so the call is synchronous on a handle `file` keeps open.
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_SET_REPARSE_POINT,
                buffer.as_ptr().cast(),
                len,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
