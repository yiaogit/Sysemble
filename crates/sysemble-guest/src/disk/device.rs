//! The disk that is looked at and its partitions, as devices of this machine.

use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

use super::table::{Disk, Slice};

const BLKPG: libc::c_ulong = 0x1269;
const BLKPG_ADD_PARTITION: libc::c_int = 1;

#[repr(C)]
struct BlkpgCall {
    op: libc::c_int,
    flags: libc::c_int,
    length: libc::c_int,
    data: *mut BlkpgPartition,
}

#[repr(C)]
struct BlkpgPartition {
    start: libc::c_longlong,
    length: libc::c_longlong,
    number: libc::c_int,
    device: [libc::c_char; 64],
    volume: [libc::c_char; 64],
}

/// The disk that is looked at.
pub struct Device {
    file: File,
    path: PathBuf,
    bytes: u64,
}

impl Disk for Device {
    fn bytes(&self) -> u64 {
        self.bytes
    }

    fn read_at(&self, buffer: &mut [u8], at: u64) -> io::Result<()> {
        self.file.read_exact_at(buffer, at)
    }
}

impl Device {
    pub fn open(path: &Path) -> Result<Device, String> {
        let failed = |error: io::Error| format!("cannot open {}: {error}", path.display());
        let mut file = File::open(path).map_err(failed)?;
        let bytes = io::Seek::seek(&mut file, io::SeekFrom::End(0)).map_err(failed)?;
        Ok(Device {
            file,
            path: path.to_path_buf(),
            bytes,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The device of one partition: as the kernel has found it, else made
    /// after the table that was read here.
    pub fn partition(&self, slice: &Slice) -> Result<PathBuf, String> {
        if let Some(found) = self.found(slice) {
            return Ok(found);
        }
        let mut partition = BlkpgPartition {
            start: slice.start as libc::c_longlong,
            length: slice.bytes as libc::c_longlong,
            number: slice.number as libc::c_int,
            device: [0; 64],
            volume: [0; 64],
        };
        let mut call = BlkpgCall {
            op: BLKPG_ADD_PARTITION,
            flags: 0,
            length: std::mem::size_of::<BlkpgPartition>() as libc::c_int,
            data: &mut partition,
        };
        // SAFETY: both structures are laid out as <linux/blkpg.h> says and
        // outlive the call.
        let done = unsafe { libc::ioctl(self.file.as_raw_fd(), BLKPG as _, &mut call) };
        if done != 0 {
            let error = io::Error::last_os_error();
            return Err(format!("the kernel does not take it: {error}"));
        }
        self.found(slice)
            .ok_or_else(|| "the kernel does not show it".to_string())
    }

    fn found(&self, slice: &Slice) -> Option<PathBuf> {
        let disk = self.path.file_name()?.to_str()?;
        let number =
            |path: PathBuf| -> Option<u64> { fs::read_to_string(path).ok()?.trim().parse().ok() };
        let sizes = Path::new("/sys/class/block").join(disk);
        fs::read_dir(sizes).ok()?.flatten().find_map(|entry| {
            let directory = entry.path();
            number(directory.join("partition"))?;
            // Always in units of 512 bytes.
            let same = number(directory.join("start"))? * 512 == slice.start
                && number(directory.join("size"))? * 512 == slice.bytes;
            same.then(|| Path::new("/dev").join(entry.file_name()))
        })
    }
}

/// Whether the kernel refuses to write to a device.
pub fn only_readable(device: &str) -> bool {
    let name = device.rsplit('/').next().unwrap_or_default();
    fs::read_to_string(format!("/sys/class/block/{name}/ro")).is_ok_and(|ro| ro.trim() == "1")
}
