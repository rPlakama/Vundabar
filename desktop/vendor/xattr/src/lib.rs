//! Minimal Linux-safe `xattr 0.2.3` compatibility shim for `gpui 0.2.2` ->
//! `zed-async-tar`. Upstream `xattr 0.2.3` fails to compile against modern
//! `libc` on Linux because it references `libc::ENOATTR` instead of `ENODATA`.

use std::ffi::{CString, OsStr};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

fn path_cstring(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL byte"))
}

fn name_cstring(name: &OsStr) -> io::Result<CString> {
    CString::new(name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "xattr name contains NUL byte"))
}

/// Set an extended attribute on `path` without following symlinks (`lsetxattr`).
pub fn set<N: AsRef<OsStr>, P: AsRef<Path>>(path: P, name: N, value: &[u8]) -> io::Result<()> {
    let c_path = path_cstring(path.as_ref())?;
    let c_name = name_cstring(name.as_ref())?;
    // SAFETY: `c_path` and `c_name` are valid NUL-terminated C strings and
    // `value` is a valid byte slice of length `value.len()`.
    let rc = unsafe {
        libc::lsetxattr(
            c_path.as_ptr(),
            c_name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Read an extended attribute from `path`, returning `Ok(None)` on `ENODATA`.
pub fn get<N: AsRef<OsStr>, P: AsRef<Path>>(path: P, name: N) -> io::Result<Option<Vec<u8>>> {
    let c_path = path_cstring(path.as_ref())?;
    let c_name = name_cstring(name.as_ref())?;
    // SAFETY: passing null buffer with size 0 queries the attribute length.
    let len = unsafe { libc::lgetxattr(c_path.as_ptr(), c_name.as_ptr(), std::ptr::null_mut(), 0) };
    if len < 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENODATA) {
            return Ok(None);
        }
        return Err(err);
    }
    let size = usize::try_from(len).unwrap_or(0);
    let mut buf = vec![0u8; size];
    // SAFETY: `buf` has exact capacity `size` and valid pointers.
    let read = unsafe {
        libc::lgetxattr(
            c_path.as_ptr(),
            c_name.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    if read < 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ENODATA) {
            return Ok(None);
        }
        return Err(err);
    }
    buf.truncate(usize::try_from(read).unwrap_or(0));
    Ok(Some(buf))
}

/// Remove an extended attribute from `path` (`lremovexattr`).
pub fn remove<N: AsRef<OsStr>, P: AsRef<Path>>(path: P, name: N) -> io::Result<()> {
    let c_path = path_cstring(path.as_ref())?;
    let c_name = name_cstring(name.as_ref())?;
    // SAFETY: `c_path` and `c_name` are valid NUL-terminated C strings.
    let rc = unsafe { libc::lremovexattr(c_path.as_ptr(), c_name.as_ptr()) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
