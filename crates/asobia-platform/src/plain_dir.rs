//! A folder opened by handle, for code that deletes inside a folder of its
//! own and must never reach outside it (the daemon's media cache).
//!
//! Paths are checked once and then trusted no longer: [`PlainDir`] holds an
//! open handle (a file descriptor on Unix), and every child is opened, read
//! and deleted relative to that handle, never by a path built again. Each
//! open refuses links of any kind (on Windows every reparse point: symbolic
//! links, junctions, mount points; on Unix symbolic links), so a folder
//! swapped for a link between a look and a delete is refused at the open,
//! and an open folder that is moved away meanwhile is still the folder that
//! was checked. Names are single components: no separator, no `.` or `..`.
//!
//!
//! Making things goes the same way: a folder, a new file (never over a name
//! that is taken, never through a link), a plain file opened for reading, and
//! a rename inside the folder are all done relative to the handle, so the
//! file made or read is in the folder that was checked.
//!
//! - Windows: the first folder is opened with `CreateFileW`
//!   (`FILE_FLAG_OPEN_REPARSE_POINT`), each child with `NtCreateFile`
//!   relative to its parent's handle (`FILE_OPEN_REPARSE_POINT`); the
//!   attributes of the opened object are read from the handle and a reparse
//!   point is closed again and refused. A file is deleted by marking its own
//!   handle (`FileDispositionInfoEx` with POSIX semantics, so the name goes
//!   at once even while a reader that allowed deleting still has it open).
//!   A file another program holds open without allowing deletes (FFmpeg
//!   playing it) cannot be opened for deleting: [`PlainDirError::InUse`].
//! - Unix: `openat` with `O_NOFOLLOW` and `O_DIRECTORY`, `fstatat` without
//!   following, `unlinkat`. The last look and the unlink are two calls, so a
//!   name swapped for a symbolic link in between loses the link, never what
//!   it points to (`unlinkat` does not follow).

use std::path::Path;
use std::time::SystemTime;

/// What went wrong, as a stable key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PlainDirError {
    #[error("plain_dir.not_found")]
    NotFound,
    /// A link or another reparse point where a plain folder or file must be.
    #[error("plain_dir.link")]
    Link,
    /// A file where a folder must be, or the other way round.
    #[error("plain_dir.wrong_kind")]
    WrongKind,
    /// Another program has the file open and does not allow deleting it.
    #[error("plain_dir.in_use")]
    InUse,
    #[error("plain_dir.not_empty")]
    NotEmpty,
    /// A new file or folder was asked for under a name that is taken.
    #[error("plain_dir.exists")]
    Exists,
    /// Not a single plain name (a separator, `.`, `..`, a NUL).
    #[error("plain_dir.bad_name")]
    BadName,
    #[error("plain_dir.io")]
    Io,
    /// A listing has more entries than asked for; it stopped at the first one over.
    #[error("plain_dir.too_many")]
    TooMany,
}

impl PlainDirError {
    pub fn key(&self) -> &'static str {
        match self {
            Self::NotFound => "plain_dir.not_found",
            Self::Link => "plain_dir.link",
            Self::WrongKind => "plain_dir.wrong_kind",
            Self::InUse => "plain_dir.in_use",
            Self::NotEmpty => "plain_dir.not_empty",
            Self::Exists => "plain_dir.exists",
            Self::BadName => "plain_dir.bad_name",
            Self::Io => "plain_dir.io",
            Self::TooMany => "plain_dir.too_many",
        }
    }
}

/// What a folder entry is, looked at without following it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    /// A link or another reparse point.
    Link,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// Names that are not valid Unicode are left out of listings.
    pub name: String,
    pub kind: EntryKind,
    /// Bytes, for files.
    pub len: u64,
    pub modified: Option<SystemTime>,
}

/// An open folder that is no link; see the module docs.
pub struct PlainDir {
    inner: imp::Dir,
}

impl PlainDir {
    /// Opens `base` (followed as given: the caller's own folder) and then
    /// each of `parts` beneath it, one at a time, refusing any link on the
    /// way.
    pub fn open_beneath(base: &Path, parts: &[&str]) -> Result<Self, PlainDirError> {
        let mut dir = Self {
            inner: imp::Dir::open_path(base)?,
        };
        for part in parts {
            dir = dir.open_child(part)?;
        }
        Ok(dir)
    }

    /// The child folder `name`, which must be a plain folder.
    pub fn open_child(&self, name: &str) -> Result<Self, PlainDirError> {
        check_name(name)?;
        Ok(Self {
            inner: self.inner.open_child_dir(name)?,
        })
    }

    /// Everything in the folder but `.` and `..`, looked at without
    /// following links.
    pub fn entries(&self) -> Result<Vec<DirEntry>, PlainDirError> {
        self.inner.entries(usize::MAX)
    }

    /// [`PlainDir::entries`], at most `max` of them: the listing stops at the first
    /// entry over ([`PlainDirError::TooMany`]), so a huge folder costs no more than
    /// `max` entries.
    pub fn entries_up_to(&self, max: usize) -> Result<Vec<DirEntry>, PlainDirError> {
        self.inner.entries(max)
    }

    /// Like [`PlainDir::open_beneath`], but makes each folder of `parts` that is not
    /// there yet (a name that is a link, or a file, is refused as ever).
    pub fn create_beneath(base: &Path, parts: &[&str]) -> Result<Self, PlainDirError> {
        let mut dir = Self {
            inner: imp::Dir::open_path(base)?,
        };
        for part in parts {
            dir = dir.create_child(part)?;
        }
        Ok(dir)
    }

    /// The child folder `name`, made when it is not there; it must be a plain folder.
    pub fn create_child(&self, name: &str) -> Result<Self, PlainDirError> {
        check_name(name)?;
        match self.inner.create_child_dir(name) {
            Ok(inner) => Ok(Self { inner }),
            // Made by another ask between the look and the make: looked at as itself.
            Err(PlainDirError::Exists) => self.open_child(name),
            Err(e) => Err(e),
        }
    }

    /// A new, empty file `name` open for writing. Never over a name that is taken
    /// ([`PlainDirError::Exists`]: a file, a link, anything) and never through a link.
    pub fn create_new_file(&self, name: &str) -> Result<std::fs::File, PlainDirError> {
        check_name(name)?;
        self.inner.create_new_file(name)
    }

    /// The plain file `name` open for reading; a link is refused.
    pub fn open_file(&self, name: &str) -> Result<std::fs::File, PlainDirError> {
        check_name(name)?;
        self.inner.open_file(name)
    }

    /// [`PlainDir::open_file`], and only when the file has no other name: a
    /// hard link (one file under two names, which no link check sees, since
    /// each name is as plain as the other) is refused as a link. For a grant
    /// of one exact file: through a second name it could be any file of the
    /// same volume. The count is read from the handle that was opened.
    pub fn open_single_file(&self, name: &str) -> Result<std::fs::File, PlainDirError> {
        let file = self.open_file(name)?;
        if imp::link_count(&file)? != 1 {
            return Err(PlainDirError::Link);
        }
        Ok(file)
    }

    /// Renames the plain file `from` to `to` in this folder, replacing `to` when it is a
    /// plain file (a link or a folder at `to` is refused). A file another program holds
    /// open without allowing deletes at `to` is [`PlainDirError::InUse`].
    pub fn rename_file(&self, from: &str, to: &str) -> Result<(), PlainDirError> {
        check_name(from)?;
        check_name(to)?;
        self.inner.rename_file(from, to)
    }

    /// Deletes the plain file `name`; returns its size. A link is refused
    /// (and left), a file in use is [`PlainDirError::InUse`].
    pub fn remove_file(&self, name: &str) -> Result<u64, PlainDirError> {
        check_name(name)?;
        self.inner.remove_file(name)
    }

    /// Deletes the plain folder `name` when it is empty.
    pub fn remove_empty_dir(&self, name: &str) -> Result<(), PlainDirError> {
        check_name(name)?;
        self.inner.remove_empty_dir(name)
    }
}

fn check_name(name: &str) -> Result<(), PlainDirError> {
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0'])
        || (cfg!(windows) && name.contains(':'));
    if bad {
        Err(PlainDirError::BadName)
    } else {
        Ok(())
    }
}

#[cfg(windows)]
mod imp {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows_sys::Wdk::Storage::FileSystem::{
        FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
        FILE_OPEN_REPARSE_POINT, FILE_RENAME_INFORMATION, FILE_SYNCHRONOUS_IO_NONALERT,
        FileRenameInformation, FileRenameInformationEx, NtCreateFile, NtSetInformationFile,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, ERROR_PATH_NOT_FOUND,
        ERROR_SHARING_VIOLATION, GetLastError, HANDLE, INVALID_HANDLE_VALUE, NTSTATUS,
        STATUS_ACCESS_DENIED, STATUS_DIRECTORY_NOT_EMPTY, STATUS_FILE_IS_A_DIRECTORY,
        STATUS_INVALID_INFO_CLASS, STATUS_INVALID_PARAMETER, STATUS_NOT_A_DIRECTORY,
        STATUS_NOT_SUPPORTED, STATUS_OBJECT_NAME_COLLISION, STATUS_OBJECT_NAME_NOT_FOUND,
        STATUS_OBJECT_PATH_NOT_FOUND, STATUS_SHARING_VIOLATION, UNICODE_STRING,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_ATTRIBUTE_TAG_INFO, FILE_DISPOSITION_FLAG_DELETE,
        FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
        FILE_DISPOSITION_INFO, FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_FULL_DIR_INFO, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FILE_STANDARD_INFO, FILE_TRAVERSE, FileAttributeTagInfo,
        FileDispositionInfo, FileDispositionInfoEx, FileFullDirectoryInfo,
        FileFullDirectoryRestartInfo, FileStandardInfo, GetFileInformationByHandleEx,
        OPEN_EXISTING, SYNCHRONIZE, SetFileInformationByHandle,
    };
    use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

    use super::{DirEntry, EntryKind, PlainDirError};

    /// An owned handle, closed on drop.
    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle is open and owned here; nothing uses it after.
            unsafe { CloseHandle(self.0) };
        }
    }

    pub struct Dir {
        handle: Handle,
    }

    // SAFETY: a folder handle is a kernel object reference; every call on it is
    // safe from any thread, and `Dir` has no state of its own.
    unsafe impl Send for Dir {}
    // SAFETY: as above.
    unsafe impl Sync for Dir {}

    const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    const DIR_ACCESS: u32 =
        FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE;

    /// The attributes of an open handle.
    fn attributes(handle: &Handle) -> Result<u32, PlainDirError> {
        let mut info = FILE_ATTRIBUTE_TAG_INFO {
            FileAttributes: 0,
            ReparseTag: 0,
        };
        // SAFETY: a valid handle and a buffer of exactly the size given.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle.0,
                FileAttributeTagInfo,
                (&raw mut info).cast(),
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        };
        if ok == 0 {
            return Err(PlainDirError::Io);
        }
        Ok(info.FileAttributes)
    }

    /// Refuses a reparse point, and the wrong kind of object.
    fn check(handle: &Handle, want_dir: bool) -> Result<(), PlainDirError> {
        let attrs = attributes(handle)?;
        if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(PlainDirError::Link);
        }
        if (attrs & FILE_ATTRIBUTE_DIRECTORY != 0) != want_dir {
            return Err(PlainDirError::WrongKind);
        }
        Ok(())
    }

    /// How many names the open file has (`FILE_STANDARD_INFO.NumberOfLinks`).
    pub fn link_count(file: &std::fs::File) -> Result<u64, PlainDirError> {
        use std::os::windows::io::AsRawHandle;
        let mut info = FILE_STANDARD_INFO {
            AllocationSize: 0,
            EndOfFile: 0,
            NumberOfLinks: 0,
            DeletePending: false,
            Directory: false,
        };
        // SAFETY: the file's own open handle (borrowed for the call) and a
        // buffer of exactly the size given.
        let ok = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileStandardInfo,
                (&raw mut info).cast(),
                size_of::<FILE_STANDARD_INFO>() as u32,
            )
        };
        if ok == 0 {
            return Err(PlainDirError::Io);
        }
        Ok(u64::from(info.NumberOfLinks))
    }

    fn status_error(status: NTSTATUS) -> PlainDirError {
        match status {
            STATUS_OBJECT_NAME_NOT_FOUND | STATUS_OBJECT_PATH_NOT_FOUND => PlainDirError::NotFound,
            STATUS_OBJECT_NAME_COLLISION => PlainDirError::Exists,
            STATUS_SHARING_VIOLATION => PlainDirError::InUse,
            STATUS_NOT_A_DIRECTORY | STATUS_FILE_IS_A_DIRECTORY => PlainDirError::WrongKind,
            STATUS_DIRECTORY_NOT_EMPTY => PlainDirError::NotEmpty,
            _ => PlainDirError::Io,
        }
    }

    fn last_error() -> PlainDirError {
        // SAFETY: reads the calling thread's last error code.
        match unsafe { GetLastError() } {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => PlainDirError::NotFound,
            ERROR_SHARING_VIOLATION => PlainDirError::InUse,
            _ => PlainDirError::Io,
        }
    }

    impl Dir {
        pub fn open_path(path: &Path) -> Result<Self, PlainDirError> {
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
            // SAFETY: a NUL-terminated wide string that outlives the call; no
            // security attributes, no template.
            let raw = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    DIR_ACCESS,
                    SHARE_ALL,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                    std::ptr::null_mut(),
                )
            };
            if raw == INVALID_HANDLE_VALUE {
                return Err(last_error());
            }
            let handle = Handle(raw);
            check(&handle, true)?;
            Ok(Self { handle })
        }

        /// `NtCreateFile` of `name` relative to this folder, without
        /// following a reparse point.
        fn open_relative(
            &self,
            name: &str,
            access: u32,
            disposition: u32,
            options: u32,
        ) -> Result<Handle, PlainDirError> {
            let mut wide: Vec<u16> = name.encode_utf16().collect();
            let bytes = u16::try_from(wide.len() * 2).map_err(|_| PlainDirError::BadName)?;
            let object_name = UNICODE_STRING {
                Length: bytes,
                MaximumLength: bytes,
                Buffer: wide.as_mut_ptr(),
            };
            let attributes = OBJECT_ATTRIBUTES {
                Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
                RootDirectory: self.handle.0,
                ObjectName: &object_name,
                Attributes: 0,
                SecurityDescriptor: std::ptr::null(),
                SecurityQualityOfService: std::ptr::null(),
            };
            let mut raw: HANDLE = std::ptr::null_mut();
            // SAFETY: an all-zero IO_STATUS_BLOCK is a valid output buffer.
            let mut io: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
            // SAFETY: every pointer points at a live local for the call; the
            // name buffer outlives it; no allocation size, no extended attributes.
            let status = unsafe {
                NtCreateFile(
                    &mut raw,
                    access,
                    &attributes,
                    &mut io,
                    std::ptr::null(),
                    0,
                    SHARE_ALL,
                    disposition,
                    options | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
                    std::ptr::null(),
                    0,
                )
            };
            if status < 0 {
                return Err(status_error(status));
            }
            Ok(Handle(raw))
        }

        pub fn open_child_dir(&self, name: &str) -> Result<Self, PlainDirError> {
            let handle = self.open_relative(name, DIR_ACCESS, FILE_OPEN, FILE_DIRECTORY_FILE)?;
            check(&handle, true)?;
            Ok(Self { handle })
        }

        pub fn create_child_dir(&self, name: &str) -> Result<Self, PlainDirError> {
            let handle = self.open_relative(name, DIR_ACCESS, FILE_CREATE, FILE_DIRECTORY_FILE)?;
            check(&handle, true)?;
            Ok(Self { handle })
        }

        /// A file handle as a `File` (the handle is synchronous, as `File` expects).
        fn into_file(handle: Handle) -> std::fs::File {
            let handle = std::mem::ManuallyDrop::new(handle);
            // SAFETY: the handle is open and owned here; `ManuallyDrop` keeps `Handle`
            // from closing it, so the `File` is its only owner from now on.
            std::fs::File::from(unsafe { OwnedHandle::from_raw_handle(handle.0) })
        }

        pub fn create_new_file(&self, name: &str) -> Result<std::fs::File, PlainDirError> {
            let handle = self.open_relative(
                name,
                FILE_GENERIC_WRITE | FILE_READ_ATTRIBUTES,
                FILE_CREATE,
                FILE_NON_DIRECTORY_FILE,
            )?;
            check(&handle, false)?;
            Ok(Self::into_file(handle))
        }

        pub fn open_file(&self, name: &str) -> Result<std::fs::File, PlainDirError> {
            let handle =
                self.open_relative(name, FILE_GENERIC_READ, FILE_OPEN, FILE_NON_DIRECTORY_FILE)?;
            check(&handle, false)?;
            Ok(Self::into_file(handle))
        }

        pub fn rename_file(&self, from: &str, to: &str) -> Result<(), PlainDirError> {
            let handle = self.open_relative(
                from,
                DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                FILE_OPEN,
                FILE_NON_DIRECTORY_FILE,
            )?;
            check(&handle, false)?;
            let name: Vec<u16> = to.encode_utf16().collect();
            let bytes = name.len() * 2;
            let head = std::mem::offset_of!(FILE_RENAME_INFORMATION, FileName);
            // 8-byte aligned, as the record holds a handle.
            let mut buffer = vec![0u64; (head + bytes).div_ceil(8)];
            let total = u32::try_from(head + bytes).map_err(|_| PlainDirError::BadName)?;
            let base = buffer.as_mut_ptr().cast::<u8>();
            // Replace what is there; POSIX semantics (the name goes at once even while a
            // reader that allowed deleting has the old file open) where the file system
            // has them, the classic rename otherwise.
            const REPLACE_POSIX: u32 = 0x1 | 0x2;
            for (class, flags) in [
                (FileRenameInformationEx, REPLACE_POSIX),
                (FileRenameInformation, 1),
            ] {
                // SAFETY: the buffer holds a FILE_RENAME_INFORMATION header followed by
                // `bytes` bytes of name, all inside the allocation; the folder handle
                // outlives the call.
                let status = unsafe {
                    let info = base.cast::<FILE_RENAME_INFORMATION>();
                    (*info).Anonymous.Flags = flags;
                    (*info).RootDirectory = self.handle.0;
                    (*info).FileNameLength = bytes as u32;
                    std::ptr::copy_nonoverlapping(
                        name.as_ptr().cast::<u8>(),
                        base.add(head),
                        bytes,
                    );
                    let mut io: IO_STATUS_BLOCK = std::mem::zeroed();
                    NtSetInformationFile(handle.0, &mut io, base.cast(), total, class)
                };
                if status >= 0 {
                    return Ok(());
                }
                let no_extended = matches!(
                    status,
                    STATUS_INVALID_INFO_CLASS | STATUS_INVALID_PARAMETER | STATUS_NOT_SUPPORTED
                );
                if !no_extended || class == FileRenameInformation {
                    return Err(match status {
                        STATUS_ACCESS_DENIED => PlainDirError::InUse,
                        other => status_error(other),
                    });
                }
            }
            Err(PlainDirError::Io)
        }

        pub fn entries(&self, max: usize) -> Result<Vec<DirEntry>, PlainDirError> {
            // 64 KiB, 8-byte aligned (the records hold 64-bit fields).
            let mut buffer = vec![0u64; 8192];
            let mut out = Vec::new();
            let mut class = FileFullDirectoryRestartInfo;
            loop {
                // SAFETY: a valid folder handle and a buffer of the size given.
                let ok = unsafe {
                    GetFileInformationByHandleEx(
                        self.handle.0,
                        class,
                        buffer.as_mut_ptr().cast(),
                        (buffer.len() * 8) as u32,
                    )
                };
                if ok == 0 {
                    // SAFETY: reads the calling thread's last error code.
                    return match unsafe { GetLastError() } {
                        ERROR_NO_MORE_FILES => Ok(out),
                        _ => Err(PlainDirError::Io),
                    };
                }
                class = FileFullDirectoryInfo;
                let base = buffer.as_ptr().cast::<u8>();
                let mut offset = 0usize;
                loop {
                    // SAFETY: the system wrote whole FILE_FULL_DIR_INFO records into
                    // the buffer, each at an offset the previous one gave, with
                    // FileNameLength bytes of name after the fixed part.
                    let (info, name) = unsafe {
                        let info = &*base.add(offset).cast::<FILE_FULL_DIR_INFO>();
                        let name = std::slice::from_raw_parts(
                            std::ptr::addr_of!(info.FileName).cast::<u16>(),
                            info.FileNameLength as usize / 2,
                        );
                        (info, name)
                    };
                    if let Ok(name) = String::from_utf16(name)
                        && name != "."
                        && name != ".."
                    {
                        let attrs = info.FileAttributes;
                        let kind = if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                            EntryKind::Link
                        } else if attrs & FILE_ATTRIBUTE_DIRECTORY != 0 {
                            EntryKind::Dir
                        } else {
                            EntryKind::File
                        };
                        if out.len() >= max {
                            return Err(PlainDirError::TooMany);
                        }
                        out.push(DirEntry {
                            name,
                            kind,
                            len: u64::try_from(info.EndOfFile).unwrap_or(0),
                            modified: filetime(info.LastWriteTime),
                        });
                    }
                    if info.NextEntryOffset == 0 {
                        break;
                    }
                    offset += info.NextEntryOffset as usize;
                }
            }
        }

        /// Marks an open handle for deletion (POSIX semantics where the file
        /// system has them, the classic way otherwise).
        fn delete(handle: &Handle) -> Result<(), PlainDirError> {
            let ex = FILE_DISPOSITION_INFO_EX {
                Flags: FILE_DISPOSITION_FLAG_DELETE
                    | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS
                    | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE,
            };
            // SAFETY: a valid handle opened with DELETE, a buffer of the size given.
            let ok = unsafe {
                SetFileInformationByHandle(
                    handle.0,
                    FileDispositionInfoEx,
                    (&raw const ex).cast(),
                    size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
                )
            };
            if ok != 0 {
                return Ok(());
            }
            let classic = FILE_DISPOSITION_INFO { DeleteFile: true };
            // SAFETY: as above.
            let ok = unsafe {
                SetFileInformationByHandle(
                    handle.0,
                    FileDispositionInfo,
                    (&raw const classic).cast(),
                    size_of::<FILE_DISPOSITION_INFO>() as u32,
                )
            };
            if ok != 0 {
                return Ok(());
            }
            // SAFETY: reads the calling thread's last error code.
            Err(match unsafe { GetLastError() } {
                145 => PlainDirError::NotEmpty, // ERROR_DIR_NOT_EMPTY
                _ => PlainDirError::Io,
            })
        }

        pub fn remove_file(&self, name: &str) -> Result<u64, PlainDirError> {
            let handle = self.open_relative(
                name,
                DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                FILE_OPEN,
                FILE_NON_DIRECTORY_FILE,
            )?;
            check(&handle, false)?;
            let mut info: FILE_STANDARD_INFO = FILE_STANDARD_INFO {
                AllocationSize: 0,
                EndOfFile: 0,
                NumberOfLinks: 0,
                DeletePending: false,
                Directory: false,
            };
            // SAFETY: a valid handle and a buffer of the size given.
            let ok = unsafe {
                GetFileInformationByHandleEx(
                    handle.0,
                    FileStandardInfo,
                    (&raw mut info).cast(),
                    size_of::<FILE_STANDARD_INFO>() as u32,
                )
            };
            let len = if ok != 0 {
                u64::try_from(info.EndOfFile).unwrap_or(0)
            } else {
                0
            };
            Self::delete(&handle)?;
            Ok(len)
        }

        pub fn remove_empty_dir(&self, name: &str) -> Result<(), PlainDirError> {
            let handle = self.open_relative(
                name,
                DELETE | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
                FILE_OPEN,
                FILE_DIRECTORY_FILE,
            )?;
            check(&handle, true)?;
            Self::delete(&handle)
        }
    }

    /// 100 ns since 1601 to a system time.
    fn filetime(ticks: i64) -> Option<SystemTime> {
        const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
        let since = ticks.checked_sub(UNIX_EPOCH_TICKS)?;
        let since = u64::try_from(since).ok()?;
        SystemTime::UNIX_EPOCH.checked_add(Duration::from_nanos(since.checked_mul(100)?))
    }
}

#[cfg(unix)]
mod imp {
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use super::{DirEntry, EntryKind, PlainDirError};

    /// An owned descriptor, closed on drop.
    struct Fd(libc::c_int);

    impl Drop for Fd {
        fn drop(&mut self) {
            // SAFETY: the descriptor is open and owned here.
            unsafe { libc::close(self.0) };
        }
    }

    pub struct Dir {
        fd: Fd,
    }

    /// How many names the open file has (`st_nlink`).
    pub fn link_count(file: &std::fs::File) -> Result<u64, PlainDirError> {
        use std::os::unix::fs::MetadataExt;
        file.metadata()
            .map(|meta| meta.nlink())
            .map_err(|_| PlainDirError::Io)
    }

    fn errno_error() -> PlainDirError {
        match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::ENOENT) => PlainDirError::NotFound,
            Some(libc::ELOOP) => PlainDirError::Link,
            Some(libc::ENOTDIR | libc::EISDIR) => PlainDirError::WrongKind,
            Some(libc::ENOTEMPTY | libc::EEXIST) => PlainDirError::NotEmpty,
            Some(libc::EBUSY) => PlainDirError::InUse,
            _ => PlainDirError::Io,
        }
    }

    /// What a create that met a taken name says.
    fn exists_or(error: PlainDirError) -> PlainDirError {
        if std::io::Error::last_os_error().raw_os_error() == Some(libc::EEXIST) {
            PlainDirError::Exists
        } else {
            error
        }
    }

    fn cstring(name: &str) -> Result<CString, PlainDirError> {
        CString::new(name).map_err(|_| PlainDirError::BadName)
    }

    /// `fstatat` without following.
    fn stat_at(dir: libc::c_int, name: &CStr) -> Result<libc::stat, PlainDirError> {
        // SAFETY: an all-zero stat is a valid output buffer.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: a valid descriptor, a NUL-terminated name, a live buffer.
        if unsafe { libc::fstatat(dir, name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            return Err(errno_error());
        }
        Ok(st)
    }

    fn kind(mode: libc::mode_t) -> EntryKind {
        match mode & libc::S_IFMT {
            libc::S_IFREG => EntryKind::File,
            libc::S_IFDIR => EntryKind::Dir,
            libc::S_IFLNK => EntryKind::Link,
            _ => EntryKind::Other,
        }
    }

    fn open_dir_at(dir: libc::c_int, name: &CStr) -> Result<Dir, PlainDirError> {
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        // SAFETY: a valid descriptor (or AT_FDCWD) and a NUL-terminated name.
        let fd = unsafe { libc::openat(dir, name.as_ptr(), flags) };
        if fd < 0 {
            return Err(errno_error());
        }
        Ok(Dir { fd: Fd(fd) })
    }

    impl Dir {
        pub fn open_path(path: &Path) -> Result<Self, PlainDirError> {
            let path =
                CString::new(path.as_os_str().as_bytes()).map_err(|_| PlainDirError::BadName)?;
            open_dir_at(libc::AT_FDCWD, &path)
        }

        pub fn open_child_dir(&self, name: &str) -> Result<Self, PlainDirError> {
            let name = cstring(name)?;
            let st = stat_at(self.fd.0, &name)?;
            match kind(st.st_mode) {
                EntryKind::Dir => open_dir_at(self.fd.0, &name),
                EntryKind::Link => Err(PlainDirError::Link),
                _ => Err(PlainDirError::WrongKind),
            }
        }

        pub fn entries(&self, max: usize) -> Result<Vec<DirEntry>, PlainDirError> {
            // SAFETY: duplicates a valid descriptor; fdopendir takes the copy.
            let copy = unsafe { libc::fcntl(self.fd.0, libc::F_DUPFD_CLOEXEC, 0) };
            if copy < 0 {
                return Err(errno_error());
            }
            // SAFETY: `copy` is an open folder descriptor owned by the stream from here.
            let stream = unsafe { libc::fdopendir(copy) };
            if stream.is_null() {
                // SAFETY: fdopendir failed, so the copy is still ours to close.
                unsafe { libc::close(copy) };
                return Err(errno_error());
            }
            // The copy shares the read position with `fd`: start from the beginning.
            // SAFETY: a valid stream.
            unsafe { libc::rewinddir(stream) };
            let mut out = Vec::new();
            let mut too_many = false;
            loop {
                // SAFETY: a valid stream; the entry lives until the next readdir.
                let entry = unsafe { libc::readdir(stream) };
                if entry.is_null() {
                    break;
                }
                // SAFETY: d_name is NUL-terminated within the entry.
                let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
                let Ok(text) = name.to_str() else { continue };
                if text == "." || text == ".." {
                    continue;
                }
                if out.len() >= max {
                    too_many = true;
                    break;
                }
                let Ok(st) = stat_at(self.fd.0, name) else {
                    continue;
                };
                let modified = u64::try_from(st.st_mtime)
                    .ok()
                    .and_then(|s| SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(s)));
                out.push(DirEntry {
                    name: text.to_owned(),
                    kind: kind(st.st_mode),
                    len: u64::try_from(st.st_size).unwrap_or(0),
                    modified,
                });
            }
            // SAFETY: closes the stream (and the copied descriptor) once.
            unsafe { libc::closedir(stream) };
            if too_many {
                return Err(PlainDirError::TooMany);
            }
            Ok(out)
        }

        pub fn create_child_dir(&self, name: &str) -> Result<Self, PlainDirError> {
            let name = cstring(name)?;
            // SAFETY: a valid descriptor and a NUL-terminated name; mkdirat never follows
            // a link at the last component (it fails with EEXIST).
            if unsafe { libc::mkdirat(self.fd.0, name.as_ptr(), 0o700) } != 0 {
                return Err(exists_or(errno_error()));
            }
            open_dir_at(self.fd.0, &name)
        }

        /// The file opened at `name` without following a link (and without blocking on a
        /// pipe), as a `File`; `flags` say how.
        fn open_at(
            &self,
            name: &CStr,
            flags: libc::c_int,
            mode: libc::c_uint,
        ) -> Result<std::fs::File, PlainDirError> {
            let flags = flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK;
            // SAFETY: a valid descriptor and a NUL-terminated name.
            let fd = unsafe { libc::openat(self.fd.0, name.as_ptr(), flags, mode) };
            if fd < 0 {
                return Err(exists_or(errno_error()));
            }
            let fd = Fd(fd);
            // SAFETY: an all-zero stat is a valid output buffer.
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            // SAFETY: a valid descriptor and a live buffer.
            if unsafe { libc::fstat(fd.0, &mut st) } != 0 {
                return Err(errno_error());
            }
            if kind(st.st_mode) != EntryKind::File {
                return Err(PlainDirError::WrongKind);
            }
            // SAFETY: the descriptor is open and owned here; `File` is its only owner after.
            let file = unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(fd.0) };
            std::mem::forget(fd);
            Ok(file)
        }

        pub fn create_new_file(&self, name: &str) -> Result<std::fs::File, PlainDirError> {
            let name = cstring(name)?;
            self.open_at(&name, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL, 0o600)
        }

        pub fn open_file(&self, name: &str) -> Result<std::fs::File, PlainDirError> {
            let name = cstring(name)?;
            self.open_at(&name, libc::O_RDONLY, 0)
        }

        pub fn rename_file(&self, from: &str, to: &str) -> Result<(), PlainDirError> {
            let (from, to) = (cstring(from)?, cstring(to)?);
            match kind(stat_at(self.fd.0, &from)?.st_mode) {
                EntryKind::File => {}
                EntryKind::Link => return Err(PlainDirError::Link),
                _ => return Err(PlainDirError::WrongKind),
            }
            // SAFETY: a valid descriptor twice and NUL-terminated names; renameat replaces
            // a link at `to` itself, never what it points to.
            if unsafe { libc::renameat(self.fd.0, from.as_ptr(), self.fd.0, to.as_ptr()) } != 0 {
                return Err(errno_error());
            }
            Ok(())
        }

        pub fn remove_file(&self, name: &str) -> Result<u64, PlainDirError> {
            let name = cstring(name)?;
            let st = stat_at(self.fd.0, &name)?;
            match kind(st.st_mode) {
                EntryKind::File => {}
                EntryKind::Link => return Err(PlainDirError::Link),
                _ => return Err(PlainDirError::WrongKind),
            }
            // SAFETY: a valid descriptor and a NUL-terminated name; unlinkat
            // never follows a link.
            if unsafe { libc::unlinkat(self.fd.0, name.as_ptr(), 0) } != 0 {
                return Err(errno_error());
            }
            Ok(u64::try_from(st.st_size).unwrap_or(0))
        }

        pub fn remove_empty_dir(&self, name: &str) -> Result<(), PlainDirError> {
            let name = cstring(name)?;
            let st = stat_at(self.fd.0, &name)?;
            match kind(st.st_mode) {
                EntryKind::Dir => {}
                EntryKind::Link => return Err(PlainDirError::Link),
                _ => return Err(PlainDirError::WrongKind),
            }
            // SAFETY: as above; AT_REMOVEDIR removes only an empty folder.
            if unsafe { libc::unlinkat(self.fd.0, name.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
                return Err(errno_error());
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::links::make_dir_link;

    fn put(path: &Path, bytes: usize) {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(path, vec![7u8; bytes]).unwrap();
    }

    #[test]
    fn a_single_file_is_refused_when_it_has_another_name() {
        let dir = tempfile::tempdir().unwrap();
        put(&dir.path().join("secret.json"), 6);
        put(&dir.path().join("plain.json"), 4);
        std::fs::hard_link(
            dir.path().join("secret.json"),
            dir.path().join("list.jsonl"),
        )
        .unwrap();
        let d = PlainDir::open_beneath(dir.path(), &[]).unwrap();
        assert_eq!(
            d.open_single_file("list.jsonl").err(),
            Some(PlainDirError::Link)
        );
        assert_eq!(
            d.open_single_file("secret.json").err(),
            Some(PlainDirError::Link),
            "both names of the file are refused"
        );
        assert!(d.open_single_file("plain.json").is_ok());
        assert_eq!(
            d.open_single_file("missing").err(),
            Some(PlainDirError::NotFound)
        );
        // The other name gone: one name again.
        std::fs::remove_file(dir.path().join("secret.json")).unwrap();
        assert!(d.open_single_file("list.jsonl").is_ok());
    }

    #[test]
    fn lists_removes_and_refuses_links() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("a").join("b");
        put(&root.join("f.bin"), 10);
        put(&root.join("sub").join("g.bin"), 3);
        let outside = dir.path().join("outside");
        put(&outside.join("keep.bin"), 5);
        make_dir_link(&outside, &root.join("link")).unwrap();

        let d = PlainDir::open_beneath(dir.path(), &["a", "b"]).unwrap();
        let mut entries = d.entries().unwrap();
        entries.sort_by(|x, y| x.name.cmp(&y.name));
        let kinds: Vec<(&str, EntryKind)> =
            entries.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(
            kinds,
            [
                ("f.bin", EntryKind::File),
                ("link", EntryKind::Link),
                ("sub", EntryKind::Dir)
            ]
        );
        assert_eq!(entries[0].len, 10);
        assert!(entries[0].modified.is_some());

        assert_eq!(d.open_child("link").err(), Some(PlainDirError::Link));
        assert!(d.remove_file("link").is_err());
        assert!(outside.join("keep.bin").exists());
        assert_eq!(d.remove_file("f.bin"), Ok(10));
        assert!(!root.join("f.bin").exists());
        assert_eq!(d.remove_empty_dir("sub"), Err(PlainDirError::NotEmpty));
        let sub = d.open_child("sub").unwrap();
        assert_eq!(sub.remove_file("g.bin"), Ok(3));
        drop(sub);
        assert_eq!(d.remove_empty_dir("sub"), Ok(()));
        assert_eq!(d.open_child("nope").err(), Some(PlainDirError::NotFound));
        for bad in ["", ".", "..", "x/y", "x\\y"] {
            assert_eq!(d.remove_file(bad), Err(PlainDirError::BadName), "{bad:?}");
        }
    }

    /// A link on the way down (`media` itself a link) is refused.
    #[test]
    fn a_link_on_the_way_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("Videos");
        put(&outside.join("trailers").join("10").join("video.mp4"), 4);
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        make_dir_link(&outside, &data.join("media")).unwrap();
        assert_eq!(
            PlainDir::open_beneath(&data, &["media", "trailers"]).err(),
            Some(PlainDirError::Link)
        );
    }

    /// The folder stays the folder that was opened: renamed away and replaced by a
    /// link, deletes still happen in the folder itself.
    #[test]
    fn an_open_folder_stays_itself_after_a_swap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        put(&root.join("10").join("v.mp4"), 2);
        let outside = dir.path().join("outside");
        put(&outside.join("v.mp4"), 9);
        let d = PlainDir::open_beneath(&root, &[]).unwrap();
        let entry = d.open_child("10").unwrap();
        std::fs::rename(root.join("10"), root.join("aside")).unwrap();
        make_dir_link(&outside, &root.join("10")).unwrap();
        assert_eq!(entry.remove_file("v.mp4"), Ok(2));
        assert!(outside.join("v.mp4").exists());
        assert!(!root.join("aside").join("v.mp4").exists());
        assert_eq!(d.open_child("10").err(), Some(PlainDirError::Link));
    }

    /// New files and folders land in the folder that was opened, even after a swap of
    /// its path for a link; a taken name (a file, a link, a folder) is never written.
    #[test]
    fn making_goes_by_the_handle_and_never_over_a_name() {
        use std::io::{Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let outside = dir.path().join("outside");
        put(&outside.join("keep.bin"), 5);
        std::fs::create_dir_all(&root).unwrap();
        let d = PlainDir::create_beneath(&root, &["a", "b"]).unwrap();
        assert!(root.join("a").join("b").is_dir());

        let mut f = d.create_new_file("x.draft").unwrap();
        f.write_all(b"one").unwrap();
        drop(f);
        assert_eq!(
            d.create_new_file("x.draft").err(),
            Some(PlainDirError::Exists)
        );
        assert_eq!(std::fs::read(root.join("a/b/x.draft")).unwrap(), b"one");

        // A link at the name: not written through.
        make_dir_link(&outside, &root.join("a").join("b").join("l.draft")).unwrap();
        assert!(d.create_new_file("l.draft").is_err());
        assert!(d.open_file("l.draft").is_err());
        assert!(d.rename_file("l.draft", "z").is_err());
        assert_eq!(std::fs::read(outside.join("keep.bin")).unwrap().len(), 5);

        // Read, rename over a plain file.
        put(&root.join("a/b/x.jpg"), 3);
        d.rename_file("x.draft", "x.jpg").unwrap();
        let mut text = String::new();
        d.open_file("x.jpg")
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "one");
        assert_eq!(
            d.rename_file("x.draft", "y").err(),
            Some(PlainDirError::NotFound)
        );

        // The folder swapped for a link after it was opened: still the folder that was opened.
        std::fs::rename(root.join("a").join("b"), root.join("a").join("aside")).unwrap();
        make_dir_link(&outside, &root.join("a").join("b")).unwrap();
        let mut f = d.create_new_file("late.draft").unwrap();
        f.write_all(b"late").unwrap();
        drop(f);
        d.rename_file("late.draft", "late.jpg").unwrap();
        assert!(root.join("a/aside/late.jpg").exists());
        assert!(!outside.join("late.jpg").exists());
        assert!(!outside.join("late.draft").exists());
        // A made-again path that is now a link is refused.
        assert_eq!(
            PlainDir::create_beneath(&root, &["a", "b"]).err(),
            Some(PlainDirError::Link)
        );
        // A plain file where a folder must be.
        put(&root.join("file"), 1);
        assert_eq!(
            PlainDir::create_beneath(&root, &["file"]).err(),
            Some(PlainDirError::WrongKind)
        );
    }

    #[test]
    fn a_listing_stops_at_the_first_entry_over_its_limit() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        for i in 0..10 {
            std::fs::write(dir.path().join(format!("f{i}")), b"x")
                .unwrap_or_else(|e| panic!("{e}"));
        }
        let plain = PlainDir::open_beneath(dir.path(), &[]).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(plain.entries_up_to(3).err(), Some(PlainDirError::TooMany));
        assert_eq!(plain.entries_up_to(10).map(|e| e.len()), Ok(10));
        assert_eq!(plain.entries().map(|e| e.len()), Ok(10));
    }
}
