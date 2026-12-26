//! `/etc/ld.so.cache`: where glibc's loader is told the libraries are.

use std::collections::HashMap;

const NEW: &[u8] = b"glibc-ld.so.cache1.1";
const OLD: &[u8] = b"ld.so-1.7.0";

/// Names and paths. `None` when it is not a cache.
pub(crate) fn read(bytes: &[u8]) -> Option<HashMap<Vec<u8>, Vec<Vec<u8>>>> {
    // In the order of the machine it was made for, which nothing says; the
    // wrong one gives a number of libraries that cannot be.
    [false, true]
        .into_iter()
        .find_map(|big_endian| read_as(bytes, big_endian))
}

fn read_as(bytes: &[u8], big_endian: bool) -> Option<HashMap<Vec<u8>, Vec<Vec<u8>>>> {
    let number = |at: usize| {
        let four: [u8; 4] = bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
        let value = if big_endian {
            u32::from_be_bytes(four)
        } else {
            u32::from_le_bytes(four)
        };
        Some(value as usize)
    };
    // Older ones have the old form first and the new one behind it.
    let (start, new) = if bytes.starts_with(NEW) {
        (0, true)
    } else if bytes.starts_with(OLD) {
        let behind = number(12)?
            .checked_mul(12)?
            .checked_add(16)?
            .checked_next_multiple_of(8)?;
        match bytes.get(behind..) {
            Some(rest) if rest.starts_with(NEW) => (behind, true),
            _ => (0, false),
        }
    } else {
        return None;
    };
    // Each entry: flags, name, path, and two more in the new form.
    let (count_at, entries, size) = if new {
        (start + 20, start + 48, 24)
    } else {
        (start + 12, start + 16, 12)
    };
    let count = number(count_at)?;
    let end = entries.checked_add(count.checked_mul(size)?)?;
    if end > bytes.len() {
        return None;
    }
    // Names are counted from the beginning of the new form, or from the end of
    // the old one's entries.
    let base = if new { start } else { end };
    let text = |at: usize| {
        let from = bytes.get(base.checked_add(at)?..)?;
        Some(&from[..from.iter().position(|b| *b == 0)?])
    };
    let mut found: HashMap<Vec<u8>, Vec<Vec<u8>>> = HashMap::new();
    for index in 0..count {
        let entry = entries + index * size;
        let name = text(number(entry + 4)?)?.to_vec();
        found
            .entry(name)
            .or_default()
            .push(text(number(entry + 8)?)?.to_vec());
    }
    Some(found)
}

/// A cache in the new form.
#[cfg(test)]
pub(crate) fn make(libraries: &[(&str, &str)]) -> Vec<u8> {
    let mut bytes = NEW.to_vec();
    bytes.extend((libraries.len() as u32).to_le_bytes());
    bytes.resize(48, 0);
    let mut strings = Vec::new();
    let base = 48 + 24 * libraries.len();
    for (name, path) in libraries {
        let mut say = |text: &str| {
            let at = (base + strings.len()) as u32;
            strings.extend_from_slice(text.as_bytes());
            strings.push(0);
            at
        };
        for value in [0x0303, say(name), say(path), 0, 0, 0] {
            bytes.extend(value.to_le_bytes());
        }
    }
    bytes.extend(strings);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cache_says_where_a_library_is() {
        let bytes = make(&[
            ("libc.so.6", "/lib/libc.so.6"),
            ("libc.so.6", "/lib32/libc.so.6"),
        ]);
        let cache = read(&bytes).unwrap();
        assert_eq!(
            cache[&b"libc.so.6"[..]],
            [&b"/lib/libc.so.6"[..], b"/lib32/libc.so.6"]
        );
        // With the old form in front.
        let mut old = OLD.to_vec();
        old.resize(12, 0);
        old.extend(1u32.to_le_bytes());
        old.resize(16 + 12, 0);
        old.resize(old.len().next_multiple_of(8), 0);
        old.extend(&bytes);
        assert_eq!(read(&old).unwrap().len(), 1);
    }

    #[test]
    fn garbage_is_no_cache() {
        let bytes = make(&[("libc.so.6", "/lib/libc.so.6")]);
        for end in 0..bytes.len() {
            assert!(read(&bytes[..end]).is_none(), "{end}");
        }
        for at in NEW.len()..bytes.len() {
            let mut bytes = bytes.clone();
            bytes[at] = 0xff;
            let _ = read(&bytes);
        }
        assert!(read(b"").is_none());
    }
}
