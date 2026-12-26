//! Names as one line of text, and patterns over names.
//!
//! A name on the disk is any bytes without `/` and NUL. What a report shows of
//! it must not break its line, hide a part of it or turn it around.

use sha2::{Digest, Sha256};

use crate::TEXT_MAX;

/// Letters that take no room or change the direction of what follows: a name
/// with one of them looks like another name.
fn unseen(letter: char) -> bool {
    matches!(
        letter,
        '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
    )
}

/// What a text that begins with a `\` stands for when [`shown`] wrote it, and
/// how long that is. `\x2d`, as systemd has it in its names, is no such thing:
/// a letter that can be seen is never written so.
fn escaped(text: &str) -> Option<(Vec<u8>, usize)> {
    let of = |letter: char| letter.to_string().into_bytes();
    let rest = text.strip_prefix('\\')?;
    let one = match rest.chars().next()? {
        '\\' => b'\\',
        'n' => b'\n',
        'r' => b'\r',
        't' => b'\t',
        'x' => {
            let byte = u8::from_str_radix(rest.get(1..3)?, 16).ok()?;
            return (!(0x20..0x7f).contains(&byte)).then_some((vec![byte], 4));
        }
        'u' => {
            let number = rest.get(1..)?.strip_prefix('{')?.split_once('}')?.0;
            let letter = u32::from_str_radix(number, 16)
                .ok()
                .and_then(char::from_u32)?;
            return Some((of(letter), number.len() + 4));
        }
        _ => return None,
    };
    Some((vec![one], 2))
}

/// The bytes as one line. A plain name stays as it is; in one that is not,
/// every byte that is no text is `\xNN`, and a `\` is two. So is one in a plain
/// name that could be read as such: no two names are written the same.
pub(crate) fn shown(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        let says_more = |(at, _): (usize, &str)| escaped(&text[at..]).is_some();
        if !text.chars().any(|c| c.is_control() || unseen(c))
            && !text.match_indices('\\').any(says_more)
        {
            return text.to_string();
        }
    }
    let mut out = String::with_capacity(bytes.len() + 8);
    for chunk in bytes.utf8_chunks() {
        for letter in chunk.valid().chars() {
            match letter {
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x80 && c.is_control() => {
                    out.push_str(&format!("\\x{:02x}", c as u32));
                }
                c if c.is_control() || unseen(c) => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
                c => out.push(c),
            }
        }
        for byte in chunk.invalid() {
            out.push_str(&format!("\\x{byte:02x}"));
        }
    }
    out
}

/// The name that is written like this: whoever names a file in a declaration
/// writes it the way a report does.
pub(crate) fn meant(text: &str) -> Vec<u8> {
    let (mut out, mut at) = (Vec::with_capacity(text.len()), 0);
    while let Some(found) = text[at..].find('\\') {
        out.extend_from_slice(&text.as_bytes()[at..at + found]);
        at += found;
        let (bytes, length) = escaped(&text[at..]).unwrap_or((vec![b'\\'], 1));
        out.extend(bytes);
        at += length;
    }
    out.extend_from_slice(&text.as_bytes()[at..]);
    out
}

/// At most [`TEXT_MAX`] bytes of it.
pub(crate) fn cut(text: String) -> String {
    if text.len() <= TEXT_MAX {
        return text;
    }
    let mark = "…";
    let mut end = TEXT_MAX - mark.len();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{mark}", &text[..end])
}

/// The same for what a finding is about: a long path is known by its beginning
/// and by its end, so the middle goes. A few letters made from the whole stand
/// there: another path is still another text.
pub(crate) fn cut_name(text: String) -> String {
    if text.len() <= TEXT_MAX {
        return text;
    }
    let sum = Sha256::digest(&text);
    let mark = format!("…{:02x}{:02x}{:02x}{:02x}…", sum[0], sum[1], sum[2], sum[3]);
    let mut head = TEXT_MAX / 2;
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail = text.len() - (TEXT_MAX - head - mark.len());
    while !text.is_char_boundary(tail) {
        tail += 1;
    }
    format!("{}{mark}{}", &text[..head], &text[tail..])
}

/// `what is wrong` as `What is wrong.`, cut to its length.
pub(crate) fn sentence(text: &str) -> String {
    let mut text = cut(text.trim_end_matches('.').to_string());
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    if text.len() < TEXT_MAX {
        text.push('.');
    }
    text
}

/// `a`, `b` and 3 more.
pub(crate) fn listed<S: AsRef<str>>(names: &[S], most: usize) -> String {
    let quoted: Vec<String> = names
        .iter()
        .take(most)
        .map(|name| format!("`{}`", name.as_ref()))
        .collect();
    let rest = names.len() - quoted.len();
    match (quoted.split_last(), rest) {
        (None, _) => String::new(),
        (Some((only, [])), 0) => only.clone(),
        (Some((last, others)), 0) => format!("{} and {last}", others.join(", ")),
        (Some(_), _) => format!("{} and {rest} more", quoted.join(", ")),
    }
}

/// `1 file`, `12 files`.
pub(crate) fn counted(count: usize, one: &str, many: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    }
}

/// Whether one name fits a pattern of `*`, `?` and `[…]`, the way a shell
/// reads it: a name with a dot in front only fits a pattern that has it too.
pub(crate) fn fits(pattern: &[u8], name: &[u8]) -> bool {
    if name.first() == Some(&b'.') && pattern.first() != Some(&b'.') {
        return false;
    }
    let (mut p, mut n) = (0, 0);
    // Where to go on when a longer run for the last `*` has to be tried.
    let mut again: Option<(usize, usize)> = None;
    while n < name.len() {
        if pattern.get(p) == Some(&b'*') {
            again = Some((p + 1, n));
            p += 1;
            continue;
        }
        if let Some(next) = pattern.get(p).and_then(|_| one_fits(pattern, p, name[n])) {
            p = next;
            n += 1;
            continue;
        }
        match again {
            Some((after, from)) => {
                again = Some((after, from + 1));
                p = after;
                n = from + 1;
            }
            None => return false,
        }
    }
    pattern[p..].iter().all(|b| *b == b'*')
}

/// Whether the part of the pattern at `at` fits this byte; then where the next
/// part begins.
fn one_fits(pattern: &[u8], at: usize, byte: u8) -> Option<usize> {
    match pattern[at] {
        b'?' => Some(at + 1),
        b'\\' if at + 1 < pattern.len() => (pattern[at + 1] == byte).then_some(at + 2),
        b'[' => {
            let negated = matches!(pattern.get(at + 1), Some(b'!' | b'^'));
            let start = at + 1 + usize::from(negated);
            // `]` right after the bracket is a letter of the set.
            let end = (start + 1..pattern.len()).find(|i| pattern[*i] == b']');
            let Some(end) = end else {
                return (byte == b'[').then_some(at + 1);
            };
            let mut within = false;
            let mut i = start;
            while i < end {
                if i + 2 < end && pattern[i + 1] == b'-' {
                    within |= (pattern[i]..=pattern[i + 2]).contains(&byte);
                    i += 3;
                } else {
                    within |= pattern[i] == byte;
                    i += 1;
                }
            }
            (within != negated).then_some(end + 1)
        }
        other => (other == byte).then_some(at + 1),
    }
}

/// Whether a path has a part that [`fits`] would not take as plain letters.
pub(crate) fn has_pattern(path: &[u8]) -> bool {
    path.iter().any(|b| matches!(b, b'*' | b'?' | b'['))
}

/// Text written with 64 letters, as mails do.
pub(crate) fn from_base64(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for letter in text {
        let value = match letter {
            b'A'..=b'Z' => *letter - b'A',
            b'a'..=b'z' => *letter - b'a' + 26,
            b'0'..=b'9' => *letter - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        bits = (bits << 6) | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_shown_on_one_line() {
        assert_eq!(shown(b"/usr/bin/su"), "/usr/bin/su");
        assert_eq!(shown("/srv/año/数据".as_bytes()), "/srv/año/数据");
        // systemd writes such names itself; they stay readable.
        assert_eq!(shown(b"dev-disk\\x2dby.swap"), "dev-disk\\x2dby.swap");
        assert_eq!(shown(b"/a\nb\\c"), "/a\\nb\\\\c");
        assert_eq!(shown(b"/a\xff\x01b"), "/a\\xff\\x01b");
        assert_eq!(shown("/a\u{202e}gpj.sh".as_bytes()), "/a\\u{202e}gpj.sh");
    }

    /// Whoever accepts a finding about one file must not accept it for another.
    #[test]
    fn no_two_names_are_written_the_same() {
        let letters: [&[u8]; 12] = [
            b"a", b"\\", b"x", b"f", b"2", b"d", b"n", b"\n", b"\xff", b"\x01", b"u{", b"7}",
        ];
        let mut names: Vec<Vec<u8>> = vec![Vec::new()];
        let mut seen: std::collections::HashMap<String, Vec<u8>> = Default::default();
        for _ in 0..4 {
            names = names
                .iter()
                .flat_map(|name| letters.iter().map(|letter| [name, *letter].concat()))
                .collect();
            for name in &names {
                let written = shown(name);
                assert_eq!(&meant(&written), name, "{written}");
                if let Some(other) = seen.insert(written.clone(), name.clone()) {
                    assert_eq!(&other, name, "{written}");
                }
            }
        }
        assert_eq!(shown(b"a\\xff"), "a\\\\xff");
        assert_eq!(shown(b"a\xff"), "a\\xff");
        // Long ones are told apart although their middle is left out.
        let long = |middle: &str| {
            cut_name(format!(
                "/usr/{}/{middle}/{}",
                "a".repeat(400),
                "b".repeat(400)
            ))
        };
        assert_ne!(long("one"), long("two"));
        assert_eq!(long("one"), long("one"));
    }

    #[test]
    fn a_long_text_is_cut_between_letters() {
        assert_eq!(cut("short".to_string()), "short");
        let long = cut("é".repeat(TEXT_MAX));
        assert!(long.len() <= TEXT_MAX && long.ends_with('…'), "{long}");
        let long = cut_name(format!("/usr/{}/name", "é".repeat(TEXT_MAX)));
        assert!(long.len() <= TEXT_MAX, "{long}");
        assert!(
            long.starts_with("/usr/") && long.ends_with("/name"),
            "{long}"
        );
    }

    #[test]
    fn a_reason_becomes_a_sentence() {
        assert_eq!(sentence("it is too long"), "It is too long.");
        assert_eq!(sentence("`a` is."), "`a` is.");
        assert_eq!(sentence("é"), "é.");
        assert_eq!(sentence(""), ".");
        assert!(sentence(&"é".repeat(TEXT_MAX)).len() <= TEXT_MAX);
    }

    #[test]
    fn a_list_says_how_many_it_leaves_out() {
        let names = ["a", "b", "c", "d"];
        assert_eq!(listed(&names[..0], 3), "");
        assert_eq!(listed(&names[..1], 3), "`a`");
        assert_eq!(listed(&names[..3], 3), "`a`, `b` and `c`");
        assert_eq!(listed(&names, 2), "`a`, `b` and 2 more");
        assert_eq!(counted(1, "file", "files"), "1 file");
        assert_eq!(counted(0, "file", "files"), "0 files");
    }

    #[test]
    fn patterns_are_read_like_a_shells() {
        for (pattern, name) in [
            ("*.conf", "a.conf"),
            ("S??*", "S01x"),
            ("*", "x"),
            ("lib*.so.*", "libssl.so.3.so.1"),
            ("[a-c]x", "bx"),
            ("[!a-c]x", "dx"),
            ("[]]", "]"),
            (".*", ".cache"),
            ("a**b", "ab"),
            ("x[", "x["),
        ] {
            assert!(
                fits(pattern.as_bytes(), name.as_bytes()),
                "{pattern} {name}"
            );
        }
        for (pattern, name) in [
            ("*.conf", ".conf"),
            ("*", ".cache"),
            ("S??*", "S0"),
            ("[a-c]x", "dx"),
            ("a*b", "a"),
            ("", "a"),
        ] {
            assert!(
                !fits(pattern.as_bytes(), name.as_bytes()),
                "{pattern} {name}"
            );
        }
        // One that would take for ever if every split were tried.
        let name = vec![b'a'; 4000];
        assert!(!fits(b"*a*a*a*a*a*a*a*a*a*a*b", &name));
    }
}
