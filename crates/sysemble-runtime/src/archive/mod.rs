//! The one-file archives images and checkpoints travel in (design 0034 §2).
//!
//! A tar whose first member is a manifest with every other member's length
//! and SHA-256, so that it can be written and read from front to back, one
//! block in memory at a time. Files with holes use GNU sparse format 1.0,
//! which stock tar programs unpack too.
//!
//! * [`Source::scan`] reads a file once: its digest and where its data is.
//!   [`digest_of`] is the same digest without the rest.
//! * [`write`] puts the manifest and the scanned files into the output.
//! * [`Reader`] takes the manifest, then each member the manifest lists, in
//!   that order, into files of a directory of the caller's, checking each
//!   digest. Everything the manifest does not say is refused.
//!
//! This module knows the shell only. What the manifest of an image or of a
//! checkpoint says is `supervisor/portable.rs`'s.

mod tar;

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::artifacts::next_data;

/// The first member.
pub const MANIFEST: &str = "manifest.json";
/// A manifest is no longer than this.
pub const MANIFEST_MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Data is looked at in pieces of this size, at multiples of it; a piece
/// that is all zeros is left out as a hole.
pub const GRAIN: u64 = 64 * 1024;
/// A file has at most this many stretches of data.
const STRETCHES_MAX: usize = 1 << 22;
const BLOCK: usize = 1024 * 1024;

/// One member, as the manifest lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub path: String,
    /// The length of the file as unpacked, holes included.
    pub size: u64,
    /// SHA-256 of the file as unpacked, hex.
    pub sha256: String,
}

/// Why an archive was not written or not read.
#[derive(Debug)]
pub enum ArchiveError {
    /// The caller called it off.
    Stopped,
    /// The archive is not what its manifest says, or not an archive.
    Damaged(String),
    /// Reading or writing failed.
    Io(String, io::Error),
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArchiveError::Stopped => write!(f, "stopped"),
            ArchiveError::Damaged(what) => write!(f, "{what}"),
            ArchiveError::Io(what, error) => write!(f, "{what}: {error}"),
        }
    }
}

fn damaged(what: impl Into<String>) -> ArchiveError {
    ArchiveError::Damaged(what.into())
}

/// An archive that ends early is damaged, not unreadable.
fn reading(what: &str, error: io::Error) -> ArchiveError {
    if error.kind() == io::ErrorKind::UnexpectedEof {
        damaged(format!("the archive ends in the middle of {what}"))
    } else {
        ArchiveError::Io(format!("cannot read {what}"), error)
    }
}

pub(crate) fn hex(digest: impl AsRef<[u8]>) -> String {
    digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(crate) fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

static ZEROS: [u8; GRAIN as usize] = [0; GRAIN as usize];

/// Feed `bytes` zeros to `hasher`; `false` when told to stop.
fn hash_zeros(hasher: &mut Sha256, mut bytes: u64, keep_going: &dyn Fn() -> bool) -> bool {
    let mut fed = 0u64;
    while bytes > 0 {
        if fed.is_multiple_of(BLOCK as u64) && !keep_going() {
            return false;
        }
        let step = bytes.min(GRAIN);
        hasher.update(&ZEROS[..step as usize]);
        bytes -= step;
        fed += step;
    }
    true
}

/// Read `file` to its end, holes counted as zeros: its length and digest.
/// `piece` is given every piece of [`GRAIN`] bytes that is not all zeros,
/// with where it is.
fn read_through(
    path: &str,
    file: &mut File,
    keep_going: &dyn Fn() -> bool,
    piece: &mut dyn FnMut(u64, &[u8]),
) -> Result<(u64, String), ArchiveError> {
    let io = |error| ArchiveError::Io(format!("cannot read `{path}`"), error);
    let size = file.metadata().map_err(io)?.len();
    let mut whole = Sha256::new();
    let mut block = vec![0u8; BLOCK];
    let mut at = 0u64;
    while at < size {
        let (start, stop) = match next_data(file, at, size) {
            Some(Some((start, stop))) => (
                (start - start % GRAIN).max(at),
                stop.div_ceil(GRAIN).saturating_mul(GRAIN).min(size),
            ),
            Some(None) => (size, size),
            None => (at, size),
        };
        if !hash_zeros(&mut whole, start - at, keep_going) {
            return Err(ArchiveError::Stopped);
        }
        at = start;
        file.seek(SeekFrom::Start(at)).map_err(io)?;
        while at < stop {
            if !keep_going() {
                return Err(ArchiveError::Stopped);
            }
            let want = (stop - at).min(BLOCK as u64) as usize;
            file.read_exact(&mut block[..want]).map_err(io)?;
            whole.update(&block[..want]);
            for part in block[..want].chunks(GRAIN as usize) {
                if part != &ZEROS[..part.len()] {
                    piece(at, part);
                }
                at += part.len() as u64;
            }
        }
    }
    Ok((size, hex(whole.finalize())))
}

/// The digest a disk has in an archive, without making one: one block in
/// memory at a time, and holes are not read.
pub fn digest_of(
    path: &str,
    mut file: File,
    keep_going: &dyn Fn() -> bool,
) -> Result<String, ArchiveError> {
    read_through(path, &mut file, keep_going, &mut |_, _| {}).map(|(_, sha256)| sha256)
}

/// A file to go into an archive, read through once.
pub struct Source {
    file: File,
    member: Member,
    /// Where data is: start and length, ascending, never touching.
    stretches: Vec<(u64, u64)>,
    /// SHA-256 of the data alone, to notice a file that changes between
    /// the two times it is read.
    data_sha256: String,
}

impl Source {
    /// Read `file` to its end as the member `path`.
    pub fn scan(
        path: &str,
        mut file: File,
        keep_going: &dyn Fn() -> bool,
    ) -> Result<Self, ArchiveError> {
        let mut data = Sha256::new();
        let mut stretches: Vec<(u64, u64)> = Vec::new();
        let (size, sha256) = read_through(path, &mut file, keep_going, &mut |at, piece| {
            data.update(piece);
            match stretches.last_mut() {
                Some((from, length)) if *from + *length == at => *length += piece.len() as u64,
                _ => stretches.push((at, piece.len() as u64)),
            }
        })?;
        if stretches.len() > STRETCHES_MAX {
            return Err(damaged(format!("`{path}` is in too many pieces")));
        }
        Ok(Self {
            file,
            member: Member {
                path: path.to_string(),
                size,
                sha256,
            },
            stretches,
            data_sha256: hex(data.finalize()),
        })
    }

    pub fn member(&self) -> &Member {
        &self.member
    }

    /// Bytes of data, holes left out.
    pub fn data_bytes(&self) -> u64 {
        self.stretches.iter().map(|(_, length)| length).sum()
    }

    fn write(
        &mut self,
        out: &mut impl Write,
        keep_going: &dyn Fn() -> bool,
    ) -> Result<(), ArchiveError> {
        let path = self.member.path.clone();
        let writing = |error| ArchiveError::Io("cannot write the archive".to_string(), error);
        let data = self.data_bytes();
        if data == self.member.size {
            tar::write_header(out, tar::FILE, &path, data).map_err(writing)?;
        } else {
            let map = tar::sparse_map(&self.stretches, self.member.size);
            tar::write_sparse_header(out, &path, self.member.size, map.len() as u64 + data)
                .map_err(writing)?;
            out.write_all(&map).map_err(writing)?;
        }
        let mut hasher = Sha256::new();
        let mut block = vec![0u8; BLOCK];
        for (start, length) in &self.stretches {
            let reading = |error| ArchiveError::Io(format!("cannot read `{path}`"), error);
            self.file.seek(SeekFrom::Start(*start)).map_err(reading)?;
            let mut left = *length;
            while left > 0 {
                if !keep_going() {
                    return Err(ArchiveError::Stopped);
                }
                let want = left.min(BLOCK as u64) as usize;
                self.file.read_exact(&mut block[..want]).map_err(reading)?;
                hasher.update(&block[..want]);
                out.write_all(&block[..want]).map_err(writing)?;
                left -= want as u64;
            }
        }
        tar::pad(out, data).map_err(writing)?;
        if hex(hasher.finalize()) != self.data_sha256 {
            return Err(damaged(format!("`{path}` changed while it was read")));
        }
        Ok(())
    }
}

/// Write a whole archive: the manifest, the sources in order, the end.
pub fn write(
    out: &mut impl Write,
    manifest: &[u8],
    sources: &mut [Source],
    keep_going: &dyn Fn() -> bool,
) -> Result<(), ArchiveError> {
    let writing = |error| ArchiveError::Io("cannot write the archive".to_string(), error);
    if manifest.len() as u64 > MANIFEST_MAX_BYTES {
        return Err(damaged("the manifest is longer than a manifest may be"));
    }
    tar::write_header(out, tar::FILE, MANIFEST, manifest.len() as u64).map_err(writing)?;
    out.write_all(manifest).map_err(writing)?;
    tar::pad(out, manifest.len() as u64).map_err(writing)?;
    for source in sources {
        source.write(out, keep_going)?;
    }
    out.write_all(&[0; 2 * tar::BLOCK]).map_err(writing)
}

/// Reads an archive from front to back.
pub struct Reader<R> {
    input: R,
    manifest: Vec<u8>,
}

impl<R: Read> Reader<R> {
    /// Read the manifest. Nothing of it is believed yet.
    pub fn open(mut input: R) -> Result<Self, ArchiveError> {
        let header = tar::read_header(&mut input)
            .map_err(|error| reading("its first member", error))?
            .map_err(damaged)?
            .ok_or_else(|| damaged("the archive is empty"))?;
        if header.kind != tar::FILE || header.path != MANIFEST {
            return Err(damaged(format!(
                "not an archive of this kind: its first member is not `{MANIFEST}`"
            )));
        }
        if header.size > MANIFEST_MAX_BYTES {
            return Err(damaged("the manifest is longer than a manifest may be"));
        }
        let mut manifest = vec![0u8; header.size as usize];
        input
            .read_exact(&mut manifest)
            .and_then(|()| tar::skip_padding(&mut input, header.size))
            .map_err(|error| reading("the manifest", error))?;
        Ok(Self { input, manifest })
    }

    /// The manifest, byte for byte.
    pub fn manifest(&self) -> &[u8] {
        &self.manifest
    }

    /// Take exactly `members`, in that order, into `dir`, which is the
    /// caller's own and empty; `allowed` says which paths this kind of
    /// archive may have. The digests are checked; on any error the caller
    /// throws `dir` away.
    pub fn unpack(
        mut self,
        members: &[Member],
        allowed: &dyn Fn(&str) -> bool,
        dir: &Path,
        keep_going: &dyn Fn() -> bool,
    ) -> Result<(), ArchiveError> {
        let mut seen = BTreeSet::new();
        for member in members {
            if !is_plain(&member.path) || !allowed(&member.path) {
                return Err(damaged(format!(
                    "the manifest lists `{}`, which such an archive does not hold",
                    member.path
                )));
            }
            if !seen.insert(member.path.as_str()) {
                return Err(damaged(format!("`{}` is listed twice", member.path)));
            }
            if !is_digest(&member.sha256) {
                return Err(damaged(format!("`{}` has no digest", member.path)));
            }
        }
        for member in members {
            self.take(member, dir, keep_going)?;
        }
        match tar::read_header(&mut self.input).map_err(|error| reading("its end", error))? {
            Ok(None) => {}
            Ok(Some(header)) => {
                return Err(damaged(format!(
                    "`{}` is in the archive and not in its manifest",
                    header.path
                )))
            }
            Err(what) => return Err(damaged(what)),
        }
        // Nothing but zeros after the end.
        let mut rest = [0u8; 4096];
        loop {
            match self.input.read(&mut rest) {
                Ok(0) => return Ok(()),
                Ok(read) if rest[..read].iter().all(|byte| *byte == 0) => {}
                Ok(_) => return Err(damaged("there is something after the end of the archive")),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(reading("its end", error)),
            }
        }
    }

    fn take(
        &mut self,
        member: &Member,
        dir: &Path,
        keep_going: &dyn Fn() -> bool,
    ) -> Result<(), ArchiveError> {
        let path = &member.path;
        let here = format!("`{path}`");
        let header = tar::read_member(&mut self.input)
            .map_err(|error| reading(&here, error))?
            .map_err(damaged)?
            .ok_or_else(|| damaged(format!("{here} is missing from the archive")))?;
        if header.path != *path {
            return Err(damaged(format!(
                "`{}` is where the manifest says {here} is",
                header.path
            )));
        }
        let size = header.real_size.unwrap_or(header.size);
        if size != member.size {
            return Err(damaged(format!(
                "{here} is {size} bytes, not the {} its manifest says",
                member.size
            )));
        }
        let stretches = match header.real_size {
            None => vec![(0, size)],
            Some(_) => {
                let (map, bytes) = tar::read_sparse_map(&mut self.input, header.size, size)
                    .map_err(|error| reading(&here, error))?
                    .map_err(|what| damaged(format!("{here}: {what}")))?;
                let data: u64 = map.iter().map(|(_, length)| length).sum();
                if bytes + data != header.size {
                    return Err(damaged(format!("{here}: its map and its length disagree")));
                }
                map
            }
        };

        let place = dir.join(path);
        let writing = |error| ArchiveError::Io(format!("cannot write {here}"), error);
        if let Some(parent) = place.parent() {
            std::fs::create_dir_all(parent).map_err(writing)?;
        }
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&place)
            .map_err(writing)?;
        let mut hasher = Sha256::new();
        let mut block = vec![0u8; BLOCK];
        let mut at = 0u64;
        for (start, length) in &stretches {
            if !hash_zeros(&mut hasher, start - at, keep_going) {
                return Err(ArchiveError::Stopped);
            }
            at = *start;
            out.seek(SeekFrom::Start(at)).map_err(writing)?;
            let mut left = *length;
            while left > 0 {
                if !keep_going() {
                    return Err(ArchiveError::Stopped);
                }
                let want = left.min(BLOCK as u64) as usize;
                self.input
                    .read_exact(&mut block[..want])
                    .map_err(|error| reading(&here, error))?;
                hasher.update(&block[..want]);
                out.write_all(&block[..want]).map_err(writing)?;
                left -= want as u64;
                at += want as u64;
            }
        }
        if !hash_zeros(&mut hasher, size - at, keep_going) {
            return Err(ArchiveError::Stopped);
        }
        tar::skip_padding(&mut self.input, header.size).map_err(|error| reading(&here, error))?;
        let sha256 = hex(hasher.finalize());
        if sha256 != member.sha256 {
            return Err(damaged(format!(
                "{here} has the digest {sha256}, not the {} its manifest says",
                member.sha256
            )));
        }
        out.set_len(size).map_err(writing)?;
        out.sync_all().map_err(writing)
    }
}

/// A relative path of plain parts: nothing that leads out of a directory.
pub(crate) fn is_plain(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\0', '\\', '\n'])
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

#[cfg(test)]
mod tests;
