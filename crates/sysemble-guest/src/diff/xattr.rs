//! Extended attributes, read-only.
//!
//! Extended attributes are only available on Linux builds; elsewhere the
//! scanner simply records none (they are not part of the required comparison
//! anyway, but they are cheap and catch `security.capability` changes).

use std::collections::BTreeMap;
use std::path::Path;

#[cfg(target_os = "linux")]
pub fn list_xattrs(path: &Path) -> BTreeMap<Vec<u8>, Vec<u8>> {
    use std::ffi::CString;
    use std::os::raw::{c_char, c_void};
    use std::os::unix::ffi::OsStrExt;

    unsafe extern "C" {
        fn llistxattr(path: *const c_char, list: *mut c_char, size: usize) -> isize;
        fn lgetxattr(
            path: *const c_char,
            name: *const c_char,
            value: *mut c_void,
            size: usize,
        ) -> isize;
    }

    let mut out = BTreeMap::new();
    let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
        return out;
    };
    let size = unsafe { llistxattr(cpath.as_ptr(), std::ptr::null_mut(), 0) };
    if size <= 0 {
        return out;
    }
    let mut buffer = vec![0u8; size as usize];
    let got = unsafe {
        llistxattr(
            cpath.as_ptr(),
            buffer.as_mut_ptr() as *mut c_char,
            buffer.len(),
        )
    };
    if got <= 0 {
        return out;
    }
    buffer.truncate(got as usize);

    for name in buffer.split(|byte| *byte == 0).filter(|s| !s.is_empty()) {
        let Ok(cname) = CString::new(name) else {
            continue;
        };
        let value_size =
            unsafe { lgetxattr(cpath.as_ptr(), cname.as_ptr(), std::ptr::null_mut(), 0) };
        if value_size < 0 {
            continue;
        }
        let mut value = vec![0u8; value_size as usize];
        let got = unsafe {
            lgetxattr(
                cpath.as_ptr(),
                cname.as_ptr(),
                value.as_mut_ptr() as *mut c_void,
                value.len(),
            )
        };
        if got < 0 {
            continue;
        }
        value.truncate(got as usize);
        out.insert(name.to_vec(), value);
    }
    out
}

#[cfg(not(target_os = "linux"))]
pub fn list_xattrs(_path: &Path) -> BTreeMap<Vec<u8>, Vec<u8>> {
    BTreeMap::new()
}
