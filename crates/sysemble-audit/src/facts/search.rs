//! Looking for a few words in everything that is on a disk.

use std::io;

use crate::tree::Reading;

/// A word, and how far to go on where it is not: most bytes of a disk are
/// never looked at.
pub(crate) struct Word {
    word: &'static [u8],
    skip: [u8; 256],
}

impl Word {
    pub const fn new(word: &'static [u8]) -> Word {
        let mut skip = [word.len() as u8; 256];
        let mut at = 0;
        while at + 1 < word.len() {
            skip[word[at] as usize] = (word.len() - 1 - at) as u8;
            at += 1;
        }
        Word { word, skip }
    }

    pub const fn len(&self) -> usize {
        self.word.len()
    }

    /// Where it is, from `from` on.
    pub fn find(&self, bytes: &[u8], from: usize) -> Option<usize> {
        let last = self.word.len() - 1;
        let mut at = from + last;
        while let Some(byte) = bytes.get(at) {
            if *byte == self.word[last] && bytes[at - last..=at] == *self.word {
                return Some(at - last);
            }
            at += usize::from(self.skip[usize::from(*byte)]);
        }
        None
    }

    pub fn is_in(&self, bytes: &[u8]) -> bool {
        self.find(bytes, 0).is_some()
    }
}

/// How much of a file is looked at at once.
pub(crate) const WINDOW: usize = 1024 * 1024;
/// How much of a window is looked at again together with the next one, so that
/// nothing shorter is missed because it lies across the end of one.
const AGAIN: usize = 16 * 1024;

/// Go through a file window by window until `look` finds something. It is told
/// which window is the first one.
pub(crate) fn through<T>(
    file: &Reading,
    buffer: &mut Vec<u8>,
    mut look: impl FnMut(&[u8], bool) -> Option<T>,
) -> io::Result<Option<T>> {
    buffer.resize(WINDOW, 0);
    let (mut at, mut kept) = (0u64, 0);
    loop {
        // What was never written is not read: some files are all holes.
        match file.next_data(at) {
            Some(data) if data > at => (at, kept) = (data, 0),
            Some(_) => {}
            None => return Ok(None),
        }
        let first = at == 0;
        let mut length = kept;
        while length < WINDOW {
            match file.read_at(&mut buffer[length..], at) {
                Ok(0) => break,
                Ok(read) => {
                    length += read;
                    at += read as u64;
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        if let Some(found) = look(&buffer[..length], first) {
            return Ok(Some(found));
        }
        if length < WINDOW {
            return Ok(None);
        }
        buffer.copy_within(WINDOW - AGAIN.., 0);
        kept = AGAIN;
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::FileExt;

    use super::*;
    use crate::little::Little;

    #[test]
    fn a_word_is_found_wherever_it_is() {
        const WORD: Word = Word::new(b"--aba");
        for (text, at) in [
            (&b"--aba"[..], Some(0)),
            (b"---aba", Some(1)),
            (b"x--ab--aba--", Some(5)),
            (b"--ab", None),
            (b"", None),
            (b"-a-b--ab-aba", None),
        ] {
            assert_eq!(WORD.find(text, 0), at, "{text:?}");
        }
        assert_eq!(WORD.find(b"--aba--aba", 1), Some(5));
        assert!(!WORD.is_in(b"abababab"));
    }

    #[test]
    fn a_word_across_the_end_of_a_window_is_found() {
        const WORD: Word = Word::new(b"needle");
        let little = Little::new();
        let mut buffer = Vec::new();
        for at in [
            0,
            WINDOW - 3,
            WINDOW - AGAIN - 1,
            2 * WINDOW + 7,
            3 * WINDOW - 6,
        ] {
            let mut hay = vec![b'x'; 3 * WINDOW];
            hay[at..at + 6].copy_from_slice(b"needle");
            little.file("/hay", 0o644, &hay);
            let file = little.tree.open(b"/hay").unwrap();
            let found = through(&file, &mut buffer, |bytes, _| {
                WORD.is_in(bytes).then_some(())
            });
            assert!(found.unwrap().is_some(), "{at}");
            let none = through(&file, &mut buffer, |bytes, _| {
                Word::new(b"needles").is_in(bytes).then_some(())
            });
            assert!(none.unwrap().is_none(), "{at}");
        }
    }

    #[test]
    fn a_file_that_is_all_holes_is_soon_gone_through() {
        let little = Little::new();
        little.file("/holes", 0o644, "x");
        let path = little.path("/holes");
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_len(1 << 30).unwrap();
        file.write_all_at(b"needle", 1 << 29).unwrap();
        const WORD: Word = Word::new(b"needle");
        let file = little.tree.open(b"/holes").unwrap();
        let mut windows = 0;
        let found = through(&file, &mut Vec::new(), |bytes, _| {
            windows += 1;
            WORD.is_in(bytes).then_some(())
        });
        assert!(found.unwrap().is_some());
        // Where the file system says what is a hole.
        if cfg!(target_os = "linux") {
            assert!(windows < 10, "{windows}");
        }
    }
}
