//! What a file system keeps beside an entry, and which kind it is.

use std::ffi::CStr;

use super::Tree;

impl Tree {
    /// The capabilities a file gives to whoever starts it, as the kernel keeps
    /// them; or why nobody can say whether it has any.
    pub fn capabilities(&self, real: &[u8]) -> Result<Option<Vec<u8>>, String> {
        #[cfg(test)]
        if self.given.on() {
            return Ok(self.given.capabilities(real));
        }
        self.attribute(real, c"security.capability")
    }

    /// The list of further names who may use an entry, as the kernel keeps it.
    pub fn access_list(&self, real: &[u8]) -> Result<Option<Vec<u8>>, String> {
        #[cfg(test)]
        if self.given.on() {
            return Ok(self.given.access_list(real));
        }
        self.attribute(real, c"system.posix_acl_access")
    }

    /// Where an entry is, as the kernel wants it said.
    #[cfg(target_os = "linux")]
    fn for_the_kernel(&self, real: &[u8]) -> Result<std::ffi::CString, String> {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::CString::new(self.outside(real).into_os_string().into_vec())
            .map_err(|error| error.to_string())
    }

    /// Something the file system keeps beside an entry.
    #[cfg(target_os = "linux")]
    fn attribute(&self, real: &[u8], name: &CStr) -> Result<Option<Vec<u8>>, String> {
        let path = self.for_the_kernel(real)?;
        // No attribute is longer than this.
        let mut value = vec![0u8; 1024];
        loop {
            // SAFETY: both names end with NUL and `value` has the length given.
            let length = unsafe {
                libc::lgetxattr(
                    path.as_ptr(),
                    name.as_ptr(),
                    value.as_mut_ptr().cast(),
                    value.len(),
                )
            };
            if let Ok(length) = usize::try_from(length) {
                value.truncate(length);
                return Ok(Some(value));
            }
            let error = std::io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::ENODATA) => return Ok(None),
                // The file system has none, or this machine's kernel cannot
                // read those it has.
                Some(libc::EOPNOTSUPP) if !self.keeps_lists(&path) => return Ok(None),
                Some(libc::EOPNOTSUPP) => {
                    return Err("the kernel that looks at the disk cannot read it".to_string())
                }
                Some(libc::ERANGE) if value.len() < 64 * 1024 => value.resize(64 * 1024, 0),
                _ => return Err(error.to_string()),
            }
        }
    }

    /// Whether files of this file system can have a list of further names.
    #[cfg(target_os = "linux")]
    fn keeps_lists(&self, path: &CStr) -> bool {
        const WITH_LISTS: &[u64] = &[
            0xef53,      // ext2, ext3, ext4
            0x5846_5342, // xfs
            0x9123_683e, // btrfs
            0xf2f5_2010, // f2fs
            0x3153_464a, // jfs
            0xe0f5_e1e2, // erofs
        ];
        file_system(path).is_some_and(|kind| WITH_LISTS.contains(&kind))
    }

    /// Other systems keep no such thing.
    #[cfg(not(target_os = "linux"))]
    fn attribute(&self, _real: &[u8], _name: &CStr) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }

    /// Whether a directory another file system is mounted on is one the kernel
    /// makes up, such as `/proc`: there is no end to it, and nothing of it is
    /// on a disk.
    #[cfg(target_os = "linux")]
    pub fn made_up(&self, real: &[u8]) -> bool {
        const MADE_UP: &[u64] = &[
            0x9fa0,      // proc
            0x6265_6572, // sysfs
            0x1cd1,      // devpts
            0x0027_e0eb, // cgroup
            0x6367_7270, // cgroup2
            0x6462_6720, // debugfs
            0x7472_6163, // tracefs
            0x7363_6673, // securityfs
            0xcafe_4a11, // bpf
            0x6165_676c, // pstore
            0xde5e_81e4, // efivarfs
            0x6265_6570, // configfs
            0xf97c_ff8c, // selinuxfs
            0x4249_4e4d, // binfmt_misc
            0x6573_5543, // fusectl
            0x0187,      // autofs
        ];
        self.for_the_kernel(real)
            .ok()
            .and_then(|path| file_system(&path))
            .is_some_and(|kind| MADE_UP.contains(&kind))
    }

    #[cfg(not(target_os = "linux"))]
    pub fn made_up(&self, _real: &[u8]) -> bool {
        false
    }

    /// Whether what is in a directory is that of others, laid over each other.
    #[cfg(target_os = "linux")]
    pub fn is_laid_over_others(&self, real: &[u8]) -> bool {
        const OVERLAY: u64 = 0x794c_7630;
        self.for_the_kernel(real)
            .ok()
            .and_then(|path| file_system(&path))
            .is_some_and(|kind| kind == OVERLAY)
    }

    #[cfg(not(target_os = "linux"))]
    pub fn is_laid_over_others(&self, _real: &[u8]) -> bool {
        false
    }
}

/// The number of the kind of file system a path is on.
#[cfg(target_os = "linux")]
fn file_system(path: &CStr) -> Option<u64> {
    // SAFETY: `path` ends with NUL, and a zeroed statfs is a valid one.
    unsafe {
        let mut says: libc::statfs = std::mem::zeroed();
        (libc::statfs(path.as_ptr(), &mut says) == 0).then_some(says.f_type as u64 & 0xffff_ffff)
    }
}
