//! Mounting the compared filesystems read-only.
//!
//! `diff` accepts either two directory trees (tests, and anything that already
//! has the filesystems mounted) or two block devices. Block devices are mounted
//! by the tool itself, read-only and without replaying the journal (`ro,noload`
//! for ext4), so comparing two disks can never modify them. Mount points are
//! removed on every exit path, including signals and errors.

use std::path::Path;

#[allow(dead_code)] // BlockDevice is only produced by Linux builds
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideKind {
    Directory,
    BlockDevice,
}

/// Why an input argument cannot be used.
#[derive(Debug)]
pub enum ClassifyError {
    /// The path does not exist or cannot be inspected: a bad argument.
    Io(String),
    /// The path exists but is neither a directory nor a block device.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    NotAnInput(String),
    /// Block devices are only supported on Linux.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    Unsupported(String),
}

/// What the argument is. Directories are compared in place on any platform;
/// block devices need Linux.
pub fn classify(path: &Path) -> Result<SideKind, ClassifyError> {
    let metadata = std::fs::metadata(path)
        .map_err(|err| ClassifyError::Io(format!("cannot access {}: {err}", path.display())))?;
    if metadata.is_dir() {
        return Ok(SideKind::Directory);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::FileTypeExt;
        if metadata.file_type().is_block_device() {
            return Ok(SideKind::BlockDevice);
        }
        Err(ClassifyError::NotAnInput(format!(
            "{} is neither a directory nor a block device",
            path.display()
        )))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = metadata;
        Err(ClassifyError::Unsupported(format!(
            "comparing block devices requires Linux; this sysemble-guest binary was built for {} (pass directories instead)",
            std::env::consts::OS
        )))
    }
}

/// A read-only mount created by `diff`, removed when dropped.
pub struct MountedSide {
    target: std::path::PathBuf,
    active: bool,
}

impl MountedSide {
    pub fn path(&self) -> &Path {
        &self.target
    }
}

impl Drop for MountedSide {
    fn drop(&mut self) {
        let _ = self.unmount();
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::ffi::{CStr, CString};
    use std::fs::File;
    use std::io::Read;
    use std::os::raw::{c_char, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use super::MountedSide;

    pub(super) struct Filesystem {
        pub(super) name: &'static str,
        /// Mount options in addition to `MS_RDONLY`. ext4 must not replay its
        /// journal: replaying would write to the disk being compared.
        pub(super) options: &'static str,
    }

    pub fn mount_read_only(source: &Path) -> Result<MountedSide, String> {
        let filesystem = identify(source)?;
        let target = make_temp_directory()
            .map_err(|err| format!("cannot create a temporary mount point: {err}"))?;
        if let Err(err) = do_mount(source, &target, &filesystem) {
            let _ = std::fs::remove_dir(&target);
            return Err(format!(
                "cannot mount {} read-only as {}: {err}",
                source.display(),
                filesystem.name
            ));
        }
        Ok(MountedSide {
            target,
            active: true,
        })
    }

    fn identify(device: &Path) -> Result<Filesystem, String> {
        let mut file =
            File::open(device).map_err(|err| format!("cannot open {}: {err}", device.display()))?;
        // 0x10040 is the btrfs superblock offset; read through its 8-byte
        // magic (and a little more for the other filesystems).
        let mut header = vec![0u8; 0x10040 + 8];
        let mut filled = 0usize;
        while filled < header.len() {
            match file.read(&mut header[filled..]) {
                Ok(0) => break,
                Ok(read) => filled += read,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => return Err(format!("cannot read {}: {err}", device.display())),
            }
        }
        header.truncate(filled);
        if let Some(filesystem) = match_magic(&header) {
            return Ok(filesystem);
        }
        // Unknown filesystem: report what the superblock actually looks like
        // instead of guessing a mount option.
        let take = filled.min(8);
        Err(format!(
            "cannot identify the filesystem on {} (first bytes {}); refusing to mount it",
            device.display(),
            crate::util::hex(&header[..take])
        ))
    }

    pub(super) fn match_magic(header: &[u8]) -> Option<Filesystem> {
        let at =
            |offset: usize, length: usize| -> Option<&[u8]> { header.get(offset..offset + length) };
        // ext2/ext3/ext4 share this magic; the ext4 driver handles all three.
        if at(0x438, 2) == Some(&b"\x53\xef"[..]) {
            return Some(Filesystem {
                name: "ext4",
                options: "noload",
            });
        }
        if at(0, 4) == Some(&b"XFSB"[..]) {
            return Some(Filesystem {
                name: "xfs",
                options: "norecovery",
            });
        }
        if at(0x10040, 8) == Some(&b"_BHRfS_M"[..]) {
            return Some(Filesystem {
                name: "btrfs",
                options: "nologreplay",
            });
        }
        if at(0x400, 4) == Some(&0xF2F5_2010u32.to_le_bytes()[..]) {
            return Some(Filesystem {
                name: "f2fs",
                options: "",
            });
        }
        if at(0, 4) == Some(&b"hsqs"[..]) {
            return Some(Filesystem {
                name: "squashfs",
                options: "",
            });
        }
        if at(3, 8) == Some(&b"EXFAT   "[..]) {
            return Some(Filesystem {
                name: "exfat",
                options: "",
            });
        }
        if at(3, 8) == Some(&b"NTFS    "[..]) {
            return Some(Filesystem {
                name: "ntfs3",
                options: "",
            });
        }
        if at(0x36, 8) == Some(&b"FAT12   "[..])
            || at(0x36, 8) == Some(&b"FAT16   "[..])
            || at(0x52, 8) == Some(&b"FAT32   "[..])
        {
            return Some(Filesystem {
                name: "vfat",
                options: "",
            });
        }
        None
    }

    fn make_temp_directory() -> std::io::Result<PathBuf> {
        let mut template = std::env::temp_dir();
        template.push(format!("sysemble-guest-diff-{}", std::process::id()));
        let mut bytes = template.as_os_str().as_bytes().to_vec();
        bytes.extend_from_slice(b"-XXXXXX\0");
        let created = unsafe { libc::mkdtemp(bytes.as_mut_ptr() as *mut c_char) };
        if created.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let path = unsafe { CStr::from_ptr(created) };
        Ok(PathBuf::from(std::ffi::OsStr::from_bytes(path.to_bytes())))
    }

    fn do_mount(source: &Path, target: &Path, filesystem: &Filesystem) -> Result<(), String> {
        let source_c = CString::new(source.as_os_str().as_bytes())
            .map_err(|_| "source path contains a NUL byte".to_string())?;
        let target_c = CString::new(target.as_os_str().as_bytes())
            .map_err(|_| "mount point contains a NUL byte".to_string())?;
        let fstype_c = CString::new(filesystem.name)
            .map_err(|_| "filesystem name contains a NUL byte".to_string())?;
        let options_c = CString::new(filesystem.options)
            .map_err(|_| "mount options contain a NUL byte".to_string())?;
        let rc = unsafe {
            libc::mount(
                source_c.as_ptr(),
                target_c.as_ptr(),
                fstype_c.as_ptr(),
                libc::MS_RDONLY,
                options_c.as_ptr() as *const c_void,
            )
        };
        if rc == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error().to_string())
        }
    }

    /// Unmount and remove the mount point. Called explicitly at the end and
    /// from `Drop`; idempotent.
    pub fn unmount(side: &mut MountedSide) -> Result<(), String> {
        if !side.active {
            return Ok(());
        }
        side.active = false;
        let target = side.target.clone();
        let target_c = CString::new(target.as_os_str().as_bytes())
            .map_err(|_| "mount point contains a NUL byte".to_string())?;
        let mut last_error = None;
        let mut detached = false;
        // A read-only mount that nothing holds should unmount immediately; a
        // briefly busy mount gets a bounded number of chances before detaching.
        for attempt in 0..100 {
            let rc = unsafe { libc::umount2(target_c.as_ptr(), 0) };
            if rc == 0 {
                break;
            }
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EBUSY) {
                last_error = Some(err.to_string());
                break;
            }
            if attempt == 99 {
                if unsafe { libc::umount2(target_c.as_ptr(), libc::MNT_DETACH) } == 0 {
                    detached = true;
                } else {
                    last_error = Some(std::io::Error::last_os_error().to_string());
                }
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let removed = std::fs::remove_dir(&target);
        match (last_error, removed) {
            (None, Ok(())) => Ok(()),
            (Some(err), _) => Err(format!("cannot unmount {}: {err}", target.display())),
            (None, Err(err)) => Err(format!(
                "unmounted {}{} but cannot remove the mount point: {err}",
                target.display(),
                if detached { " (detached)" } else { "" }
            )),
        }
    }
}

#[cfg(target_os = "linux")]
pub fn sniff_filesystem(header: &[u8]) -> Option<&'static str> {
    platform::match_magic(header).map(|filesystem| filesystem.name)
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)] // the Linux-only target comparison is the caller
pub fn sniff_filesystem(_header: &[u8]) -> Option<&'static str> {
    None
}

#[cfg(target_os = "linux")]
pub fn mount_block_device(source: &Path) -> Result<MountedSide, String> {
    platform::mount_read_only(source)
}

#[cfg(target_os = "linux")]
impl MountedSide {
    pub fn unmount(&mut self) -> Result<(), String> {
        platform::unmount(self)
    }
}

#[cfg(not(target_os = "linux"))]
impl MountedSide {
    pub fn unmount(&mut self) -> Result<(), String> {
        self.active = false;
        Ok(())
    }
}

#[cfg(not(target_os = "linux"))]
pub fn mount_block_device(_source: &Path) -> Result<MountedSide, String> {
    Err(format!(
        "comparing block devices requires Linux; this sysemble-guest binary was built for {} (pass directories instead)",
        std::env::consts::OS
    ))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::platform::{match_magic, Filesystem};

    fn header(offset: usize, magic: &[u8]) -> Vec<u8> {
        let size = 0x10040 + 8;
        let mut header = vec![0u8; size];
        header[offset..offset + magic.len()].copy_from_slice(magic);
        header
    }

    fn name(header: &[u8]) -> &'static str {
        let Filesystem { name, .. } = match_magic(header).expect("a filesystem should match");
        name
    }

    #[test]
    fn every_documented_magic_is_recognised() {
        assert_eq!(name(&header(0x438, &[0x53, 0xef])), "ext4");
        assert_eq!(name(&header(0, b"XFSB")), "xfs");
        // Regression: the btrfs magic is at 0x10040 and needs the read window
        // to extend past it.
        assert_eq!(name(&header(0x10040, b"_BHRfS_M")), "btrfs");
        assert_eq!(name(&header(0x400, &0xF2F5_2010u32.to_le_bytes())), "f2fs");
        assert_eq!(name(&header(0, b"hsqs")), "squashfs");
        assert_eq!(name(&header(3, b"EXFAT   ")), "exfat");
        assert_eq!(name(&header(3, b"NTFS    ")), "ntfs3");
        assert_eq!(name(&header(0x36, b"FAT12   ")), "vfat");
        assert_eq!(name(&header(0x36, b"FAT16   ")), "vfat");
        assert_eq!(name(&header(0x52, b"FAT32   ")), "vfat");
    }

    #[test]
    fn unknown_data_is_not_guessed() {
        assert!(match_magic(&vec![0u8; 0x10040 + 8]).is_none());
        let mut header = header(0, b"hsqs");
        header[0] = 0;
        assert!(match_magic(&header).is_none());
    }
}
