//! Read-only xattr access via the kernel, plus decoding of
//! `security.capability` into capability names.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::os::raw::{c_char, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

extern "C" {
    fn llistxattr(path: *const c_char, list: *mut c_char, size: usize) -> isize;
    fn lgetxattr(path: *const c_char, name: *const c_char, value: *mut c_void, size: usize)
        -> isize;
}

const CAP_NAMES: [&str; 41] = [
    "chown",
    "dac_override",
    "dac_read_search",
    "fowner",
    "fsetid",
    "kill",
    "setgid",
    "setuid",
    "setpcap",
    "linux_immutable",
    "net_bind_service",
    "net_broadcast",
    "net_admin",
    "net_raw",
    "ipc_lock",
    "ipc_owner",
    "sys_module",
    "sys_rawio",
    "sys_chroot",
    "sys_ptrace",
    "sys_pacct",
    "sys_admin",
    "sys_boot",
    "sys_nice",
    "sys_resource",
    "sys_time",
    "sys_tty_config",
    "mknod",
    "lease",
    "audit_write",
    "audit_control",
    "setfcap",
    "mac_override",
    "mac_admin",
    "syslog",
    "wake_alarm",
    "block_suspend",
    "audit_read",
    "perfmon",
    "bpf",
    "checkpoint_restore",
];

pub fn list_xattrs(path: &Path) -> BTreeMap<Vec<u8>, Vec<u8>> {
    let mut out = BTreeMap::new();
    let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
        return out;
    };
    let size = unsafe { llistxattr(cpath.as_ptr(), std::ptr::null_mut(), 0) };
    if size <= 0 {
        return out;
    }
    let mut buf = vec![0u8; size as usize];
    let n = unsafe {
        llistxattr(
            cpath.as_ptr(),
            buf.as_mut_ptr() as *mut c_char,
            buf.len(),
        )
    };
    if n <= 0 {
        return out;
    }
    buf.truncate(n as usize);
    for name in buf.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        let Ok(cname) = CString::new(name) else {
            continue;
        };
        let vsize = unsafe {
            lgetxattr(
                cpath.as_ptr(),
                cname.as_ptr(),
                std::ptr::null_mut(),
                0,
            )
        };
        if vsize < 0 {
            continue;
        }
        let mut val = vec![0u8; vsize as usize];
        let got = unsafe {
            lgetxattr(
                cpath.as_ptr(),
                cname.as_ptr(),
                val.as_mut_ptr() as *mut c_void,
                val.len(),
            )
        };
        if got < 0 {
            continue;
        }
        val.truncate(got as usize);
        out.insert(name.to_vec(), val);
    }
    out
}

pub struct Caps {
    pub permitted: Vec<&'static str>,
    pub effective: bool,
}

/// Decode a VFS_CAP_REVISION_{1,2,3} xattr value.
pub fn decode_caps(value: &[u8]) -> Option<Caps> {
    if value.len() < 4 {
        return None;
    }
    let magic = u32::from_le_bytes([value[0], value[1], value[2], value[3]]);
    let rev = magic & 0xff00_0000;
    let effective = magic & 1 != 0;
    let (words, off) = match rev {
        0x0100_0000 => (1, 4),
        0x0200_0000 | 0x0300_0000 => (2, 4),
        _ => return None,
    };
    if value.len() < off + words * 4 {
        return None;
    }
    let mut permitted: u64 = 0;
    for i in 0..words {
        let w = u32::from_le_bytes([
            value[off + i * 4],
            value[off + i * 4 + 1],
            value[off + i * 4 + 2],
            value[off + i * 4 + 3],
        ]);
        permitted |= (w as u64) << (i * 32);
    }
    let names = (0..41)
        .filter(|b| permitted & (1u64 << b) != 0)
        .map(|b| CAP_NAMES[b])
        .collect();
    Some(Caps {
        permitted: names,
        effective,
    })
}

pub fn caps_string(caps: &Caps) -> String {
    let mut s = caps.permitted.join(",");
    if caps.effective {
        s.push_str("+e");
    }
    s
}
