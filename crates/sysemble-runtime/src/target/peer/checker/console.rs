//! The lines the runtime and the checker say to each other over the
//! checker's serial console (MP2b contract item 9).
//!
//! Eight words a line:
//!
//! ```text
//! ~sc1 <nonce> <kind> <id> <a> <b> <base64 or -> <first 16 of the sha256 of all before>
//! ```
//!
//! The other half is `sysemble-guest target checker`. What the checker says
//! is not trusted: a line that is not exactly this is noise, kept (its end)
//! for a person to read.

use std::collections::VecDeque;
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

pub const MARK: &str = "~sc1";
/// Bytes of a stream in one line.
pub const CHUNK: usize = 3072;
/// A longer line is noise.
pub const LINE_MAX: usize = 64 * 1024;
/// How much of what is not a line of the protocol is kept.
pub const NOISE_MAX: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The runtime asks.
    Request,
    /// The checker is up.
    Hello,
    /// It has the request and is at work on it.
    Alive,
    /// The head of an answer.
    Head,
    /// Chunk `b` of stream `a`.
    Data,
    /// The end of an answer.
    End,
}

impl Kind {
    const ALL: [(Kind, &'static str); 6] = [
        (Kind::Request, "Q"),
        (Kind::Hello, "H"),
        (Kind::Alive, "A"),
        (Kind::Head, "R"),
        (Kind::Data, "D"),
        (Kind::End, "E"),
    ];

    fn word(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(kind, _)| *kind == self)
            .map_or("", |(_, word)| word)
    }

    fn of(word: &str) -> Option<Kind> {
        Self::ALL
            .iter()
            .find(|(_, known)| *known == word)
            .map(|(kind, _)| *kind)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub kind: Kind,
    pub id: u64,
    pub a: u64,
    pub b: u64,
    pub data: Vec<u8>,
}

impl Line {
    pub fn new(kind: Kind, id: u64, data: &[u8]) -> Line {
        Line {
            kind,
            id,
            a: 0,
            b: 0,
            data: data.to_vec(),
        }
    }

    /// The line, with a line end before it as well: it starts one of its own
    /// whatever was being printed.
    pub fn encode(&self, nonce: &str) -> String {
        let data = if self.data.is_empty() {
            "-".to_string()
        } else {
            sysemble_api::base64_encode(&self.data)
        };
        let text = format!(
            "{MARK} {nonce} {} {} {} {} {data}",
            self.kind.word(),
            self.id,
            self.a,
            self.b
        );
        format!("\n{text} {}\n", sum_of(&text))
    }

    /// The line in `bytes`, behind whatever else was printed on it.
    pub fn decode(bytes: &[u8], nonce: &str) -> Option<Line> {
        let text = std::str::from_utf8(bytes).ok()?.trim_end_matches('\r');
        let start = text.rfind(MARK)?;
        let (before, sum) = text[start..].rsplit_once(' ')?;
        if sum != sum_of(before) {
            return None;
        }
        let words: Vec<&str> = before.split(' ').collect();
        let [_, said, kind, id, a, b, data] = words[..] else {
            return None;
        };
        if said != nonce {
            return None;
        }
        Some(Line {
            kind: Kind::of(kind)?,
            id: id.parse().ok()?,
            a: a.parse().ok()?,
            b: b.parse().ok()?,
            data: if data == "-" {
                Vec::new()
            } else {
                sysemble_api::base64_decode(data).ok()?
            },
        })
    }
}

fn sum_of(text: &str) -> String {
    Sha256::digest(text.as_bytes())[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Reads the checker's serial log as it grows.
pub struct Reader {
    path: PathBuf,
    nonce: String,
    at: u64,
    line: Vec<u8>,
    too_long: bool,
    noise: VecDeque<u8>,
}

impl Reader {
    pub fn new(path: PathBuf, nonce: &str) -> Reader {
        Reader {
            path,
            nonce: nonce.to_string(),
            at: 0,
            line: Vec::new(),
            too_long: false,
            noise: VecDeque::new(),
        }
    }

    /// How many bytes have been read in all.
    pub fn read_so_far(&self) -> u64 {
        self.at
    }

    /// The end of what was not a line of the protocol.
    pub fn noise(&self) -> Vec<u8> {
        self.noise.iter().copied().collect()
    }

    /// The lines that came since the last call, at most 4 MiB of log at a
    /// time.
    pub fn poll(&mut self) -> io::Result<Vec<Line>> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut lines = Vec::new();
        let mut buffer = vec![0u8; 256 * 1024];
        for _ in 0..16 {
            let n = match file.read_at(&mut buffer, self.at) {
                Ok(0) => break,
                Ok(n) => n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            self.at += n as u64;
            let mut rest = &buffer[..n];
            while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
                self.take(&rest[..end]);
                rest = &rest[end + 1..];
                let line = std::mem::take(&mut self.line);
                let too_long = std::mem::take(&mut self.too_long);
                match (!too_long)
                    .then(|| Line::decode(&line, &self.nonce))
                    .flatten()
                {
                    Some(line) => lines.push(line),
                    None => self.keep_noise(&line),
                }
            }
            self.take(rest);
        }
        Ok(lines)
    }

    fn take(&mut self, bytes: &[u8]) {
        let room = LINE_MAX - self.line.len();
        self.too_long |= bytes.len() > room;
        self.line.extend_from_slice(&bytes[..bytes.len().min(room)]);
    }

    fn keep_noise(&mut self, line: &[u8]) {
        if line.iter().all(u8::is_ascii_whitespace) {
            return;
        }
        // The nonce is this verdict's alone; it is not written down even
        // where a line of the protocol arrived broken.
        let text = String::from_utf8_lossy(line).replace(&self.nonce, "<nonce>");
        self.noise.extend(text.as_bytes());
        self.noise.push_back(b'\n');
        let over = self.noise.len().saturating_sub(NOISE_MAX);
        self.noise.drain(..over);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const NONCE: &str = "0123456789abcdef0123456789abcdef";

    fn data(a: u64, b: u64, bytes: &[u8]) -> Line {
        Line {
            a,
            b,
            ..Line::new(Kind::Data, 3, bytes)
        }
    }

    #[test]
    fn a_line_comes_back_as_it_was_and_any_change_makes_it_noise() {
        let line = data(1, 2, &[0, 255, b'\n', 7]);
        let text = line.encode(NONCE);
        let text = text.trim_matches('\n');
        assert_eq!(Line::decode(text.as_bytes(), NONCE), Some(line.clone()));
        assert_eq!(
            Line::decode(format!("[ 1.0] {text}\r").as_bytes(), NONCE),
            Some(line)
        );
        for at in 0..text.len() {
            let mut bytes = text.as_bytes().to_vec();
            bytes[at] = if bytes[at] == b'x' { b'y' } else { b'x' };
            assert_eq!(Line::decode(&bytes, NONCE), None, "byte {at}");
            assert_eq!(Line::decode(&text.as_bytes()[..at], NONCE), None);
        }
        assert_eq!(Line::decode(text.as_bytes(), &"a".repeat(32)), None);
    }

    #[test]
    fn the_reader_takes_lines_in_pieces_and_keeps_the_end_of_the_noise() {
        let path = std::env::temp_dir().join(format!("sysemble-sc1-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut reader = Reader::new(path.clone(), NONCE);
        assert!(reader.poll().unwrap().is_empty(), "no log yet");
        let mut log = File::create(&path).unwrap();
        let text = data(0, 0, b"abc").encode(NONCE);
        let (first, second) = text.split_at(30);
        write!(log, "booting\n{first}").unwrap();
        assert!(reader.poll().unwrap().is_empty());
        write!(log, "{second}").unwrap();
        assert_eq!(reader.poll().unwrap(), vec![data(0, 0, b"abc")]);
        assert_eq!(reader.noise(), b"booting\n");

        // A line longer than any may be is noise, and the next one is read.
        log.write_all(&vec![b'z'; LINE_MAX * 2]).unwrap();
        write!(log, "{}", data(0, 1, b"d").encode(NONCE)).unwrap();
        assert_eq!(reader.poll().unwrap(), vec![data(0, 1, b"d")]);
        assert_eq!(reader.noise().len(), NOISE_MAX);
        // A broken line of the protocol does not leave the nonce behind.
        writeln!(log, "{MARK} {NONCE} broken").unwrap();
        reader.poll().unwrap();
        let noise = String::from_utf8(reader.noise()).unwrap();
        assert!(noise.ends_with("~sc1 <nonce> broken\n"));
        assert!(!noise.contains(NONCE));
        let _ = std::fs::remove_file(&path);
    }
}
