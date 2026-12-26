//! What a disk says when it cannot be read. That is something else than that
//! nothing is there: whoever took the one for the other would find no fault
//! with an account file that is damaged.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::{FileExt, MetadataExt};

use super::Tree;
#[cfg(test)]
use crate::little::Damage;
use crate::text::shown;

/// Whether an error says that there is nothing. No file has a name that is too
/// long, or one with a zero in it.
pub(super) fn is_absence(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::InvalidInput
    ) || error.raw_os_error() == Some(libc::ENAMETOOLONG)
}

impl Tree {
    /// Pass on what the file system said, and keep it in mind when that is an
    /// error of the disk.
    pub(super) fn kept<T>(&self, path: &[u8], said: io::Result<T>) -> io::Result<T> {
        // Whoever has seen so many needs no more to know that it is damaged.
        const MANY: usize = 1000;
        if let Err(error) = &said {
            if !is_absence(error) && error.kind() != ErrorKind::Interrupted {
                if let Ok(mut faults) = self.faults.lock() {
                    if faults.len() < MANY {
                        let first = faults.entry(path.to_vec());
                        first.or_insert_with(|| error.to_string());
                    }
                }
            }
        }
        said
    }

    /// The same places and errors, for a copy in which they are not read again.
    pub fn all_faults(&self) -> BTreeMap<Vec<u8>, String> {
        let faults = self.faults.lock();
        faults.map(|faults| faults.clone()).unwrap_or_default()
    }

    pub fn expect_faults<'f>(&self, more: impl Iterator<Item = (&'f Vec<u8>, &'f String)>) {
        if let Ok(mut faults) = self.faults.lock() {
            faults.extend(more.map(|(path, error)| (path.clone(), error.clone())));
        }
    }

    /// The places the disk gave an error for so far, in words.
    pub fn faults(&self) -> Vec<String> {
        let faults = self.faults.lock().ok();
        let faults = faults.iter().flat_map(|faults| faults.iter());
        faults
            .map(|(path, error)| {
                format!(
                    "the disk gives an error for `{}` ({error}), so what is there is not known",
                    shown(path)
                )
            })
            .collect()
    }

    #[cfg(test)]
    pub(super) fn asked(&self, path: &[u8], what: Damage) -> io::Result<()> {
        self.given.damage(path, what)
    }
}

/// A file that is open. What goes wrong while it is read is kept in mind too.
pub(crate) struct Reading<'a> {
    pub(super) tree: &'a Tree,
    pub(super) path: Vec<u8>,
    pub(super) file: File,
}

impl Reading<'_> {
    pub fn read_at(&self, into: &mut [u8], at: u64) -> io::Result<usize> {
        let read = self.file.read_at(into, at);
        #[cfg(test)]
        let read = self.tree.asked(&self.path, Damage::Read).and(read);
        self.tree.kept(&self.path, read)
    }

    pub fn read_exact_at(&self, into: &mut [u8], at: u64) -> io::Result<()> {
        let mut done = 0;
        while done < into.len() {
            match self.read_at(&mut into[done..], at + done as u64) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(read) => done += read,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// How many of its bytes the disk holds: what was never written takes no
    /// room.
    pub fn stored(&self) -> u64 {
        let metadata = self.tree.kept(&self.path, self.file.metadata());
        metadata.map_or(u64::MAX, |metadata| metadata.blocks() * 512)
    }

    /// The next place with something in it; `None` when nothing follows.
    #[cfg(target_os = "linux")]
    pub fn next_data(&self, at: u64) -> Option<u64> {
        use std::os::fd::AsRawFd;
        let offset = libc::off_t::try_from(at).ok()?;
        // SAFETY: the file is open, and nobody uses its position.
        let found = unsafe { libc::lseek(self.file.as_raw_fd(), offset, libc::SEEK_DATA) };
        match u64::try_from(found) {
            Ok(found) => Some(found),
            Err(_) => match io::Error::last_os_error().raw_os_error() {
                Some(libc::ENXIO) => None,
                // A file system that does not know: everything counts.
                _ => Some(at),
            },
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub fn next_data(&self, at: u64) -> Option<u64> {
        Some(at)
    }
}

impl Read for Reading<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.file.read(into);
        #[cfg(test)]
        let read = self.tree.asked(&self.path, Damage::Read).and(read);
        self.tree.kept(&self.path, read)
    }
}
