//! The one masking of credential values (M4 contract Q7 item 4).
//!
//! Every text the tool hands out or writes passes through here before it
//! leaves the runtime: where the value of a `token` attached to any
//! workspace appears verbatim, it becomes `[credential:<name>]`. Only the
//! exact bytes are recognised; a value that was encoded, split or cut short
//! is not (the contract says so in item 5).
//!
//! Two exits use it: answers and events (`mask_value`, and `StreamMask`,
//! which holds back just enough of a stream's tail to see a value that is
//! cut across two pieces), and the files the runtime writes down
//! (`mask_file`).

use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::{Arc, RwLock};

use aho_corasick::{AhoCorasick, MatchKind};
use serde_json::Value;

/// What the values are replaced with.
pub fn placeholder(name: &str) -> String {
    format!("[credential:{name}]")
}

struct Compiled {
    finder: AhoCorasick,
    replacements: Vec<String>,
    longest: usize,
}

/// The values to hide, as they are now. Cheap to read; rebuilt whenever a
/// token is attached or detached.
#[derive(Default)]
pub struct Masker {
    current: RwLock<Option<Arc<Compiled>>>,
}

impl Masker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the set of values. Empty values are ignored; when two values
    /// overlap, the longest match wins.
    pub fn set(&self, values: &[(String, Vec<u8>)]) {
        let kept: Vec<&(String, Vec<u8>)> = values
            .iter()
            .filter(|(_, value)| !value.is_empty())
            .collect();
        let compiled = if kept.is_empty() {
            None
        } else {
            let finder = AhoCorasick::builder()
                .match_kind(MatchKind::LeftmostLongest)
                .build(kept.iter().map(|(_, value)| value.as_slice()))
                .ok();
            finder.map(|finder| {
                Arc::new(Compiled {
                    finder,
                    replacements: kept.iter().map(|(name, _)| placeholder(name)).collect(),
                    longest: kept.iter().map(|(_, value)| value.len()).max().unwrap_or(0),
                })
            })
        };
        *self.current.write().unwrap_or_else(|p| p.into_inner()) = compiled;
    }

    fn compiled(&self) -> Option<Arc<Compiled>> {
        self.current
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Whether anything is being hidden at all.
    pub fn active(&self) -> bool {
        self.compiled().is_some()
    }

    pub fn mask_str<'a>(&self, text: &'a str) -> Cow<'a, str> {
        match self.compiled() {
            Some(compiled) if compiled.finder.is_match(text) => {
                Cow::Owned(compiled.finder.replace_all(text, &compiled.replacements))
            }
            _ => Cow::Borrowed(text),
        }
    }

    pub fn mask_bytes<'a>(&self, bytes: &'a [u8]) -> Cow<'a, [u8]> {
        match self.compiled() {
            Some(compiled) if compiled.finder.is_match(bytes) => {
                let replacements: Vec<&[u8]> = compiled
                    .replacements
                    .iter()
                    .map(|text| text.as_bytes())
                    .collect();
                Cow::Owned(compiled.finder.replace_all_bytes(bytes, &replacements))
            }
            _ => Cow::Borrowed(bytes),
        }
    }

    /// Every string in a JSON value, keys included.
    pub fn mask_value(&self, value: &mut Value) {
        let Some(compiled) = self.compiled() else {
            return;
        };
        mask_in(&compiled, value);
    }

    /// A masking filter for one stream that is written out in pieces. It
    /// reads the current values at every piece, so a token attached while
    /// the stream runs is hidden from then on.
    pub fn stream(self: &Arc<Self>) -> StreamMask {
        StreamMask {
            masker: Arc::clone(self),
            carry: Vec::new(),
            found: 0,
        }
    }

    /// Mask one file in place: read it in pieces and, only when a value is
    /// in it, write the masked copy beside it and put that in its place.
    /// Returns in how many places a value was found. A link is not
    /// followed.
    pub fn mask_file(self: &Arc<Self>, path: &Path) -> io::Result<usize> {
        if !self.active() || !fs::symlink_metadata(path)?.is_file() {
            return Ok(0);
        }
        let found = self.pass(path, &mut io::sink())?;
        if found == 0 {
            return Ok(0);
        }
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let temp = path.with_file_name(format!(".{name}.masking"));
        let written = (|| {
            let mut output = File::create(&temp)?;
            self.pass(path, &mut output)?;
            output.sync_all()?;
            fs::set_permissions(&temp, fs::metadata(path)?.permissions())?;
            fs::rename(&temp, path)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temp);
        }
        written.map(|()| found)
    }

    fn pass(self: &Arc<Self>, path: &Path, output: &mut dyn Write) -> io::Result<usize> {
        let mut input = File::open(path)?;
        let mut stream = self.stream();
        let mut piece = vec![0u8; 1 << 20];
        loop {
            let read = input.read(&mut piece)?;
            if read == 0 {
                break;
            }
            output.write_all(&stream.push(&piece[..read]))?;
        }
        let (rest, found) = stream.finish_counted();
        output.write_all(&rest)?;
        Ok(found)
    }
}

fn mask_in(compiled: &Compiled, value: &mut Value) {
    match value {
        Value::String(text) => {
            if compiled.finder.is_match(text.as_str()) {
                *text = compiled.finder.replace_all(text, &compiled.replacements);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| mask_in(compiled, item)),
        Value::Object(map) => {
            // Raw bytes travel base64-encoded under a `*_b64` key (event
            // frames, `env.run` steps, `job.logs`): the value is looked for
            // in the bytes, not in their encoding.
            for (key, item) in map.iter_mut() {
                if key.ends_with("_b64") {
                    mask_encoded(compiled, item);
                }
            }
            if map.keys().any(|key| compiled.finder.is_match(key.as_str())) {
                let taken = std::mem::take(map);
                for (key, mut item) in taken {
                    if !key.ends_with("_b64") {
                        mask_in(compiled, &mut item);
                    }
                    map.insert(
                        compiled.finder.replace_all(&key, &compiled.replacements),
                        item,
                    );
                }
            } else {
                map.iter_mut()
                    .filter(|(key, _)| !key.ends_with("_b64"))
                    .for_each(|(_, item)| mask_in(compiled, item));
            }
        }
        _ => {}
    }
}

fn mask_encoded(compiled: &Compiled, value: &mut Value) {
    let Value::String(text) = value else {
        return mask_in(compiled, value);
    };
    // Not base64 after all: then it is text like any other.
    let Ok(bytes) = sysemble_api::base64_decode(text) else {
        return mask_in(compiled, value);
    };
    if compiled.finder.is_match(&bytes) {
        let replacements: Vec<&[u8]> = compiled
            .replacements
            .iter()
            .map(|text| text.as_bytes())
            .collect();
        *text =
            sysemble_api::base64_encode(&compiled.finder.replace_all_bytes(&bytes, &replacements));
    }
}

/// See [`Masker::stream`].
pub struct StreamMask {
    masker: Arc<Masker>,
    carry: Vec<u8>,
    /// How many values were replaced so far.
    found: usize,
}

impl StreamMask {
    /// Take one piece; give back what can be written now. A value that may
    /// still be completed by the next piece stays held back.
    pub fn push(&mut self, piece: &[u8]) -> Vec<u8> {
        self.carry.extend_from_slice(piece);
        let Some(compiled) = self.masker.compiled() else {
            return std::mem::take(&mut self.carry);
        };
        // Anything that starts before this point is complete if it is a
        // value at all: a value is at most `longest` bytes.
        let boundary = self
            .carry
            .len()
            .saturating_sub(compiled.longest.saturating_sub(1));
        let mut out = Vec::with_capacity(self.carry.len());
        let mut at = 0;
        for found in compiled.finder.find_iter(&self.carry) {
            if found.start() >= boundary {
                break;
            }
            out.extend_from_slice(&self.carry[at..found.start()]);
            out.extend_from_slice(compiled.replacements[found.pattern().as_usize()].as_bytes());
            at = found.end();
            self.found += 1;
        }
        let flush = at.max(boundary);
        out.extend_from_slice(&self.carry[at..flush]);
        self.carry.drain(..flush);
        out
    }

    /// The end of the stream: whatever was held back, masked.
    pub fn finish(self) -> Vec<u8> {
        self.finish_counted().0
    }

    /// [`finish`](Self::finish), and how many values the whole stream had.
    pub fn finish_counted(mut self) -> (Vec<u8>, usize) {
        let rest = std::mem::take(&mut self.carry);
        let found = match self.masker.compiled() {
            Some(compiled) => compiled.finder.find_iter(&rest).count(),
            None => 0,
        };
        (
            self.masker.mask_bytes(&rest).into_owned(),
            self.found + found,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn masker(values: &[(&str, &str)]) -> Arc<Masker> {
        let masker = Arc::new(Masker::new());
        masker.set(
            &values
                .iter()
                .map(|(name, value)| (name.to_string(), value.as_bytes().to_vec()))
                .collect::<Vec<_>>(),
        );
        masker
    }

    #[test]
    fn nothing_attached_changes_nothing() {
        let masker = masker(&[]);
        assert!(!masker.active());
        assert!(matches!(masker.mask_str("abc"), Cow::Borrowed(_)));
        let mut value = json!({"a": "abc"});
        masker.mask_value(&mut value);
        assert_eq!(value, json!({"a": "abc"}));
    }

    #[test]
    fn values_are_replaced_by_their_names_everywhere_in_an_answer() {
        let masker = masker(&[("gh", "ghp_SECRET0123456789"), ("lab", "glpat-OTHER")]);
        let mut value = json!({
            "stdout": "token=ghp_SECRET0123456789\n",
            "nested": [{"x": "a glpat-OTHER b ghp_SECRET0123456789"}, 7, null],
            "ghp_SECRET0123456789": "as a key"
        });
        masker.mask_value(&mut value);
        let text = value.to_string();
        assert!(
            !text.contains("SECRET") && !text.contains("OTHER"),
            "{text}"
        );
        assert_eq!(value["stdout"], "token=[credential:gh]\n");
        assert_eq!(
            value["nested"][0]["x"],
            "a [credential:lab] b [credential:gh]"
        );
        assert_eq!(value["[credential:gh]"], "as a key");
        assert_eq!(value["nested"][1], 7);
    }

    #[test]
    fn a_file_is_rewritten_only_when_a_value_is_in_it() {
        let dir = std::env::temp_dir().join(format!("sysemble-mask-file-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let masker = masker(&[("gh", "ghp_SECRET0123456789")]);
        // A value cut across the 1 MiB pieces the file is read in.
        let mut big = vec![b'x'; (1 << 20) - 5];
        big.extend_from_slice(b"ghp_SECRET0123456789 tail\n");
        fs::write(dir.join("big"), &big).unwrap();
        fs::write(dir.join("clean"), b"nothing here\n").unwrap();
        std::os::unix::fs::symlink(dir.join("big"), dir.join("link")).unwrap();
        let before = fs::metadata(dir.join("clean")).unwrap().modified().unwrap();

        assert_eq!(masker.mask_file(&dir.join("big")).unwrap(), 1);
        assert_eq!(masker.mask_file(&dir.join("clean")).unwrap(), 0);
        assert_eq!(masker.mask_file(&dir.join("link")).unwrap(), 0);

        let masked = fs::read(dir.join("big")).unwrap();
        assert!(masked.ends_with(b"[credential:gh] tail\n"));
        assert_eq!(masked.len(), (1 << 20) - 5 + "[credential:gh] tail\n".len());
        assert_eq!(fs::read(dir.join("clean")).unwrap(), b"nothing here\n");
        assert_eq!(
            fs::metadata(dir.join("clean")).unwrap().modified().unwrap(),
            before
        );
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 3, "no temporary file is left: {names:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn values_inside_base64_encoded_bytes_are_hidden_too() {
        let masker = masker(&[("gh", "ghp_SECRET0123456789")]);
        let raw = b"\xff\xfe token ghp_SECRET0123456789 \x80";
        let mut value = json!({
            "stdout": String::from_utf8_lossy(raw),
            "stdout_b64": sysemble_api::base64_encode(raw),
            "data_b64": "not base64 at all ghp_SECRET0123456789",
            "other": sysemble_api::base64_encode(raw),
        });
        masker.mask_value(&mut value);
        let decoded = sysemble_api::base64_decode(value["stdout_b64"].as_str().unwrap()).unwrap();
        assert_eq!(decoded, b"\xff\xfe token [credential:gh] \x80".to_vec());
        assert!(!value["stdout"].as_str().unwrap().contains("SECRET"));
        // Not base64: masked as text.
        assert_eq!(value["data_b64"], "not base64 at all [credential:gh]");
        // Only `*_b64` keys are decoded.
        assert_eq!(value["other"], sysemble_api::base64_encode(raw));
    }

    #[test]
    fn the_longest_of_two_overlapping_values_wins() {
        let masker = masker(&[("short", "abcdefgh"), ("long", "abcdefgh-ijkl")]);
        assert_eq!(
            masker.mask_str("x abcdefgh-ijkl y abcdefgh"),
            "x [credential:long] y [credential:short]"
        );
    }

    #[test]
    fn only_the_exact_bytes_are_recognised() {
        let masker = masker(&[("gh", "ghp_SECRET0123456789")]);
        // Encoded or cut short: not recognised (contract Q7 item 5).
        assert_eq!(masker.mask_str("Z2hwX1NFQ1JFVA=="), "Z2hwX1NFQ1JFVA==");
        assert_eq!(
            masker.mask_str("ghp_SECRET012345678"),
            "ghp_SECRET012345678"
        );
    }

    #[test]
    fn a_value_cut_across_pieces_is_still_hidden() {
        let masker = masker(&[("gh", "ghp_SECRET0123456789")]);
        let text = b"line one\ntoken ghp_SECRET0123456789 and again ghp_SECRET0123456789\nend\n";
        // Every way of cutting the stream into two, and into single bytes.
        for cut in 0..=text.len() {
            let mut stream = masker.stream();
            let mut out = stream.push(&text[..cut]);
            out.extend(stream.push(&text[cut..]));
            out.extend(stream.finish());
            assert_eq!(
                String::from_utf8(out).unwrap(),
                "line one\ntoken [credential:gh] and again [credential:gh]\nend\n",
                "cut at {cut}"
            );
        }
        let mut stream = masker.stream();
        let mut out = Vec::new();
        for byte in text.iter() {
            let piece = stream.push(std::slice::from_ref(byte));
            // Nothing of the value ever leaves before it is known whole.
            assert!(!String::from_utf8_lossy(&out).contains("ghp_"));
            out.extend(piece);
        }
        out.extend(stream.finish());
        assert!(!String::from_utf8_lossy(&out).contains("SECRET"));
    }

    #[test]
    fn a_stream_holds_back_no_more_than_a_value_needs() {
        let masker = masker(&[("gh", "0123456789")]);
        let mut stream = masker.stream();
        let out = stream.push(b"abcdefghijklmnopqrstuvwxyz");
        // At most nine bytes (a value's length less one) are held back.
        assert_eq!(out, b"abcdefghijklmnopq");
        assert_eq!(stream.finish(), b"rstuvwxyz");
        // With nothing to hide, nothing is held back.
        let none = Arc::new(Masker::new());
        let mut stream = none.stream();
        assert_eq!(stream.push(b"abc"), b"abc");
    }

    #[test]
    fn a_value_attached_while_a_stream_runs_is_hidden_from_then_on() {
        let masker = masker(&[]);
        let mut stream = masker.stream();
        let mut out = stream.push(b"before ghp_SECRET0123456789\n");
        masker.set(&[("gh".to_string(), b"ghp_SECRET0123456789".to_vec())]);
        out.extend(stream.push(b"after ghp_SECRET0123456789\n"));
        out.extend(stream.finish());
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "before ghp_SECRET0123456789\nafter [credential:gh]\n"
        );
    }
}
