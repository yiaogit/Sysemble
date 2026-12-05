//! The directory both sides can see (design 0008 §5.1, §5.2).
//!
//! The host hands the driver its inputs (a launch description, keys to
//! press) and receives its bulk outputs (serial bytes, a frame, the text
//! buffer) through one directory that is shared with the virtual machine.
//! Inside a workspace the agent is root and can put anything there, so:
//!
//! * the directory is reached from a directory only the host can write, one
//!   level at a time, never through a symbolic link;
//! * an output is read only if it is a regular file with a single name, no
//!   larger than what that kind of output may be, opened without following a
//!   link and without blocking, and the whole read has a time limit;
//! * what was read has to have the length and digest the driver reported;
//! * file names are chosen by the host; nothing the driver says is used as a
//!   path.

use std::ffi::CString;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::driver::DriverError;
use super::launch::Instance;
use crate::nodes::repo::{open_dir_at, open_root};

/// How long reading one output may take.
pub const READ_TIME_LIMIT: Duration = Duration::from_secs(5);

/// The shared directory, held open.
pub struct Exchange {
    dir: OwnedFd,
    guest_dir: String,
}

fn refused(what: &str) -> DriverError {
    DriverError::malformed(what)
}

fn c_name(name: &str) -> Result<CString, DriverError> {
    if name.is_empty() || name.contains('/') || name == "." || name == ".." {
        return Err(refused("a file name that is not a plain name"));
    }
    CString::new(name).map_err(|_| refused("a file name with a NUL in it"))
}

impl Exchange {
    /// Open (creating it when missing) the directory `name` inside the shared
    /// directory `shared`, which itself lies in `root`. `root` must be a
    /// directory the virtual machine cannot write; `guest_dir` is where the
    /// same directory is inside the virtual machine.
    pub fn open(
        root: &Path,
        shared: &str,
        name: &str,
        guest_dir: &str,
    ) -> Result<Self, DriverError> {
        let root =
            open_root(root).ok_or_else(|| refused("the workspace directory cannot be opened"))?;
        let shared = open_dir_at(&root, shared)
            .ok_or_else(|| refused("the shared directory is not a plain directory"))?;
        let c = c_name(name)?;
        // SAFETY: `shared` is an open directory and `c` a valid C string.
        // An existing directory is fine; anything else in its place is
        // caught by the open below, which does not follow links.
        unsafe { libc::mkdirat(shared.as_raw_fd(), c.as_ptr(), 0o755) };
        let dir = open_dir_at(&shared, name)
            .ok_or_else(|| refused("the exchange directory is not a plain directory"))?;
        Ok(Self {
            dir,
            guest_dir: guest_dir.trim_end_matches('/').to_string(),
        })
    }

    /// A name nobody else will pick: `stem` plus 32 random hexadecimal digits.
    pub fn fresh_name(stem: &str) -> String {
        format!("{stem}-{}", Instance::generate())
    }

    /// Where `name` is inside the virtual machine.
    pub fn guest_path(&self, name: &str) -> String {
        format!("{}/{name}", self.guest_dir)
    }

    /// Write an input file readable only by its owner (a login note).
    pub fn put_private(&self, name: &str, bytes: &[u8]) -> Result<(), DriverError> {
        self.put_mode(name, bytes, 0o600)
    }

    /// Write an input file. It must not exist yet.
    pub fn put(&self, name: &str, bytes: &[u8]) -> Result<(), DriverError> {
        self.put_mode(name, bytes, 0o644)
    }

    fn put_mode(&self, name: &str, bytes: &[u8], mode: u32) -> Result<(), DriverError> {
        let c = c_name(name)?;
        // SAFETY: `self.dir` is an open directory and `c` a valid C string.
        let fd = unsafe {
            libc::openat(
                self.dir.as_raw_fd(),
                c.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                mode as libc::c_uint,
            )
        };
        if fd < 0 {
            return Err(refused("an input file could not be created"));
        }
        // SAFETY: a non-negative result is a file descriptor this call owns.
        let mut file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        file.write_all(bytes)
            .and_then(|()| file.flush())
            .map_err(|_| refused("an input file could not be written"))
    }

    /// Read the output file `name` — at most `max` bytes — and remove it.
    /// Refused unless it is a regular file with one name, opened without
    /// following a link; the read gives up after [`READ_TIME_LIMIT`].
    pub fn take(&self, name: &str, max: u64) -> Result<Vec<u8>, DriverError> {
        let result = self.read(name, max);
        self.remove(name);
        result
    }

    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>, DriverError> {
        let c = c_name(name)?;
        // O_NONBLOCK: a FIFO put in the file's place opens at once instead
        // of waiting for a writer; the type check below then refuses it.
        // SAFETY: `self.dir` is an open directory and `c` a valid C string.
        let fd = unsafe {
            libc::openat(
                self.dir.as_raw_fd(),
                c.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(refused("the output file is missing or is a link"));
        }
        // SAFETY: a non-negative result is a file descriptor this call owns.
        let mut file = File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        let metadata = file
            .metadata()
            .map_err(|_| refused("the output file cannot be examined"))?;
        if !metadata.is_file() || metadata.nlink() != 1 {
            return Err(refused("the output is not a regular file with one name"));
        }
        if metadata.len() > max {
            return Err(refused(
                "the output file is larger than this kind of output may be",
            ));
        }
        let started = Instant::now();
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        let mut chunk = vec![0u8; 256 * 1024];
        loop {
            if started.elapsed() > READ_TIME_LIMIT {
                return Err(refused("reading the output file took too long"));
            }
            // The size was checked on the open file, but the file can still
            // grow while it is read; one byte past `max` is enough to know.
            let room = (max + 1 - bytes.len() as u64).min(chunk.len() as u64) as usize;
            if room == 0 {
                return Err(refused("the output file grew past what it may be"));
            }
            match file.read(&mut chunk[..room]) {
                Ok(0) => break,
                Ok(count) => bytes.extend_from_slice(&chunk[..count]),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return Err(refused("the output file could not be read")),
            }
        }
        if bytes.len() as u64 > max {
            return Err(refused("the output file grew past what it may be"));
        }
        Ok(bytes)
    }

    /// Remove `name` if it is there. Never follows a link: the name itself
    /// is removed, whatever it is.
    pub fn remove(&self, name: &str) {
        if let Ok(c) = c_name(name) {
            // SAFETY: `self.dir` is an open directory and `c` a valid C string.
            unsafe { libc::unlinkat(self.dir.as_raw_fd(), c.as_ptr(), 0) };
        }
    }
}

/// `bytes` if they have the length and SHA-256 the driver reported. They do
/// not when the file was replaced or changed between the driver writing it
/// and the host reading it.
pub fn verified(bytes: Vec<u8>, length: u64, sha256: &str) -> Result<Vec<u8>, DriverError> {
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if bytes.len() as u64 != length || digest != sha256 {
        return Err(refused(
            "the output file is not the one the driver described",
        ));
    }
    Ok(bytes)
}

/// Width and height from the header of a PNG file, when `bytes` starts like
/// one. Nothing else about the picture is checked here.
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 24 || &bytes[..8] != SIGNATURE || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let number =
        |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    Some((number(16), number(20)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::target::driver::DriverErrorKind;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    /// A workspace directory with a shared `control` directory in it.
    pub(crate) struct Home(pub PathBuf);

    impl Home {
        pub(crate) fn new(tag: &str) -> Home {
            let dir = std::env::temp_dir().join(format!(
                "sysemble-target-exchange-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("control")).unwrap();
            Home(dir)
        }

        pub(crate) fn exchange(&self) -> Exchange {
            Exchange::open(&self.0, "control", "target", "/run/sysemble/target").unwrap()
        }

        /// The exchange directory as the "guest" sees it, on this host.
        pub(crate) fn shared(&self) -> PathBuf {
            self.0.join("control/target")
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn refused_as_malformed<T: std::fmt::Debug>(result: Result<T, DriverError>) {
        match result {
            Err(error) => assert_eq!(error.kind, DriverErrorKind::Malformed, "{error:?}"),
            Ok(value) => panic!("accepted: {value:?}"),
        }
    }

    #[test]
    fn inputs_go_in_and_outputs_come_out_once() {
        let home = Home::new("roundtrip");
        let exchange = home.exchange();
        assert_eq!(exchange.guest_path("x"), "/run/sysemble/target/x");
        let name = Exchange::fresh_name("launch");
        assert_ne!(name, Exchange::fresh_name("launch"));
        exchange.put(&name, b"{}").unwrap();
        assert_eq!(fs::read(home.shared().join(&name)).unwrap(), b"{}");
        // The same name twice is refused: an input never overwrites.
        refused_as_malformed(exchange.put(&name, b"other"));
        exchange.remove(&name);
        assert!(!home.shared().join(&name).exists());

        fs::write(home.shared().join("out"), b"serial bytes").unwrap();
        assert_eq!(exchange.take("out", 100).unwrap(), b"serial bytes");
        assert!(!home.shared().join("out").exists(), "taken means gone");
        refused_as_malformed(exchange.take("out", 100));
        // An empty output is an output.
        fs::write(home.shared().join("empty"), b"").unwrap();
        assert_eq!(exchange.take("empty", 100).unwrap(), b"");
    }

    #[test]
    fn the_exchange_directory_is_never_reached_through_a_link() {
        let home = Home::new("dirlink");
        let elsewhere = home.0.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        symlink(&elsewhere, home.shared()).unwrap();
        refused_as_malformed(
            Exchange::open(&home.0, "control", "target", "/run/sysemble/target").map(|_| ()),
        );
        // Nor is the shared directory itself.
        let other = Home::new("sharedlink");
        fs::remove_dir_all(other.0.join("control")).unwrap();
        symlink(&elsewhere, other.0.join("control")).unwrap();
        refused_as_malformed(
            Exchange::open(&other.0, "control", "target", "/run/sysemble/target").map(|_| ()),
        );
        // A file where the directory should be.
        let third = Home::new("dirfile");
        fs::write(third.shared(), b"not a directory").unwrap();
        refused_as_malformed(
            Exchange::open(&third.0, "control", "target", "/run/sysemble/target").map(|_| ()),
        );
    }

    #[test]
    fn an_output_that_is_a_link_or_has_two_names_is_not_read() {
        let home = Home::new("links");
        let exchange = home.exchange();
        let secret = home.0.join("secret");
        fs::write(&secret, b"host secret").unwrap();
        symlink(&secret, home.shared().join("out")).unwrap();
        refused_as_malformed(exchange.take("out", 100));
        // The link is gone, what it pointed at is not.
        assert!(!home.shared().join("out").exists());
        assert_eq!(fs::read(&secret).unwrap(), b"host secret");

        fs::hard_link(&secret, home.shared().join("out")).unwrap();
        refused_as_malformed(exchange.take("out", 100));
        assert_eq!(fs::read(&secret).unwrap(), b"host secret");

        fs::create_dir(home.shared().join("out")).unwrap();
        refused_as_malformed(exchange.take("out", 100));
    }

    #[test]
    fn a_fifo_in_place_of_an_output_does_not_block() {
        let home = Home::new("fifo");
        let exchange = home.exchange();
        let path = home.shared().join("out");
        let c = CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: `c` is a valid C string.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o644) }, 0);
        let started = Instant::now();
        refused_as_malformed(exchange.take("out", 100));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn an_output_larger_than_allowed_is_not_read() {
        let home = Home::new("large");
        let exchange = home.exchange();
        fs::write(home.shared().join("out"), vec![7u8; 101]).unwrap();
        refused_as_malformed(exchange.take("out", 100));
        fs::write(home.shared().join("out"), vec![7u8; 100]).unwrap();
        assert_eq!(exchange.take("out", 100).unwrap().len(), 100);
    }

    #[test]
    fn names_are_plain_names() {
        let home = Home::new("names");
        let exchange = home.exchange();
        for bad in ["", ".", "..", "a/b", "../x", "/etc/passwd", "a\0b"] {
            refused_as_malformed(exchange.put(bad, b"x"));
            refused_as_malformed(exchange.take(bad, 10));
        }
    }

    #[test]
    fn what_was_read_has_to_be_what_was_described() {
        let sha = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        assert_eq!(verified(b"test".to_vec(), 4, sha).unwrap(), b"test");
        refused_as_malformed(verified(b"test".to_vec(), 5, sha));
        refused_as_malformed(verified(b"tesT".to_vec(), 4, sha));
        refused_as_malformed(verified(b"test".to_vec(), 4, &sha.to_uppercase()));
    }

    #[test]
    fn png_dimensions_come_from_the_header_only() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&720u32.to_be_bytes());
        png.extend_from_slice(&400u32.to_be_bytes());
        png.extend_from_slice(&[8, 2, 0, 0, 0]);
        assert_eq!(png_dimensions(&png), Some((720, 400)));
        assert_eq!(png_dimensions(&png[..23]), None);
        assert_eq!(png_dimensions(b"P6\n720 400\n255\n"), None);
        let mut other_chunk = png.clone();
        other_chunk[12..16].copy_from_slice(b"IDAT");
        assert_eq!(png_dimensions(&other_chunk), None);
    }
}
