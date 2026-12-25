//! What the checker needs for a verdict, put at the end of its disk (MP2b
//! contract item 7): the login, the commands and the files to copy in never
//! cross a command line, a shared directory or the console.
//!
//! ```text
//! | the checker's image | files, each from a whole sector | index (JSON) | last sector |
//! ```
//!
//! The last sector: 32 bytes of mark, the index's offset and length (eight
//! bytes each, little endian), the SHA-256 of the index.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::super::hex_sha256;
use super::PROTOCOL;

pub const TRAILER_MAGIC: &[u8; 32] = b"SYSEMBLE-CHECKER-PAYLOAD-1\n\0\0\0\0\0";
const SECTOR: u64 = 512;

/// A file to go along, and what it has to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub path: PathBuf,
    pub sha256: String,
}

/// What to put there.
#[derive(Clone, Default)]
pub struct Payload {
    pub nonce: String,
    /// As the tool in the guest reads it: `version`, `user`, and `password`
    /// (or `key`, whose value the checker fills in).
    pub login: Value,
    pub key: Option<Source>,
    /// The text of every command the definition runs.
    pub commands: Vec<String>,
    /// By their path under `/work`.
    pub files: BTreeMap<String, Source>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blob {
    pub offset: u64,
    pub bytes: u64,
    pub sha256: String,
}

/// The index as it is written.
#[derive(Clone, Serialize, Deserialize)]
pub struct Index {
    pub version: u64,
    pub nonce: String,
    pub login: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Blob>,
    pub commands: BTreeMap<String, String>,
    pub files: BTreeMap<String, Blob>,
}

/// The name a command is asked for by.
pub fn command_name(command: &str) -> String {
    hex_sha256(command.as_bytes())
}

fn pad(file: &mut File) -> io::Result<u64> {
    let at = file.stream_position()?;
    let over = at % SECTOR;
    if over > 0 {
        file.write_all(&vec![0u8; (SECTOR - over) as usize])?;
    }
    file.stream_position()
}

/// Put `payload` at the end of `disk`, the checker's own copy of its image.
pub fn append(disk: &Path, payload: &Payload) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).open(disk)?;
    file.seek(SeekFrom::End(0))?;
    pad(&mut file)?;
    let mut place = |source: &Source| -> io::Result<Blob> {
        let offset = pad(&mut file)?;
        let mut from = File::open(&source.path)?;
        let mut hash = Sha256::new();
        let mut bytes = 0;
        let mut buffer = vec![0u8; 256 * 1024];
        loop {
            let n = match from.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            hash.update(&buffer[..n]);
            file.write_all(&buffer[..n])?;
            bytes += n as u64;
        }
        let sha256: String = hash
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if sha256 != source.sha256 {
            return Err(io::Error::other(
                "a file of the verdict is not what was taken for it",
            ));
        }
        Ok(Blob {
            offset,
            bytes,
            sha256,
        })
    };
    let key = payload.key.as_ref().map(&mut place).transpose()?;
    let mut files = BTreeMap::new();
    for (path, source) in &payload.files {
        files.insert(path.clone(), place(source)?);
    }
    let index = serde_json::to_vec(&Index {
        version: PROTOCOL,
        nonce: payload.nonce.clone(),
        login: payload.login.clone(),
        key,
        commands: payload
            .commands
            .iter()
            .map(|command| (command_name(command), command.clone()))
            .collect(),
        files,
    })?;
    let offset = pad(&mut file)?;
    file.write_all(&index)?;
    pad(&mut file)?;
    let mut trailer = [0u8; SECTOR as usize];
    trailer[..32].copy_from_slice(TRAILER_MAGIC);
    trailer[32..40].copy_from_slice(&offset.to_le_bytes());
    trailer[40..48].copy_from_slice(&(index.len() as u64).to_le_bytes());
    trailer[48..80].copy_from_slice(&Sha256::digest(&index));
    file.write_all(&trailer)?;
    file.sync_all()
}

/// Read it back, as the checker does (the stand-in of the tests).
pub fn read(disk: &Path) -> io::Result<Index> {
    let wrong = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_string());
    let mut file = File::open(disk)?;
    let mut trailer = [0u8; SECTOR as usize];
    file.seek(SeekFrom::End(-(SECTOR as i64)))?;
    file.read_exact(&mut trailer)?;
    if &trailer[..32] != TRAILER_MAGIC {
        return Err(wrong("no payload"));
    }
    let number = |at: usize| u64::from_le_bytes(trailer[at..at + 8].try_into().unwrap_or([0; 8]));
    let mut index = vec![0u8; number(40) as usize];
    file.seek(SeekFrom::Start(number(32)))?;
    file.read_exact(&mut index)?;
    if Sha256::digest(&index)[..] != trailer[48..80] {
        return Err(wrong("a broken index"));
    }
    serde_json::from_slice(&index).map_err(|error| wrong(&error.to_string()))
}

/// The bytes of one file of the index.
pub fn read_blob(disk: &Path, blob: &Blob) -> io::Result<Vec<u8>> {
    let mut file = File::open(disk)?;
    let mut bytes = vec![0u8; blob.bytes as usize];
    file.seek(SeekFrom::Start(blob.offset))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_is_put_at_the_end_is_found_there_and_the_image_is_untouched() {
        let dir = std::env::temp_dir().join(format!("sysemble-payload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let disk = dir.join("disk.img");
        std::fs::write(&disk, vec![9u8; 1536]).unwrap();
        let source = |name: &str, bytes: &[u8]| {
            std::fs::write(dir.join(name), bytes).unwrap();
            Source {
                path: dir.join(name),
                sha256: hex_sha256(bytes),
            }
        };
        let mut payload = Payload {
            nonce: "n".repeat(32),
            login: json!({"version": 1, "user": "root", "key": ""}),
            key: Some(source("key", b"secret key")),
            commands: vec!["id -un".to_string()],
            files: BTreeMap::from([
                ("a/empty".to_string(), source("empty", b"")),
                ("a/large".to_string(), source("large", &[3u8; 700_000])),
            ]),
        };
        append(&disk, &payload).unwrap();
        let bytes = std::fs::read(&disk).unwrap();
        assert_eq!(bytes[..1536], [9u8; 1536]);
        assert_eq!(bytes.len() % 512, 0);
        let index = read(&disk).unwrap();
        assert_eq!(index.nonce, payload.nonce);
        assert_eq!(index.login, payload.login);
        assert_eq!(index.commands[&command_name("id -un")], "id -un");
        assert_eq!(
            read_blob(&disk, index.key.as_ref().unwrap()).unwrap(),
            b"secret key"
        );
        assert_eq!(read_blob(&disk, &index.files["a/empty"]).unwrap(), b"");
        let large = &index.files["a/large"];
        assert_eq!(large.offset % 512, 0);
        assert_eq!(read_blob(&disk, large).unwrap(), vec![3u8; 700_000]);

        // A file that is not what was taken stops it.
        payload.files.get_mut("a/large").unwrap().sha256 = "0".repeat(64);
        assert!(append(&disk, &payload).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
