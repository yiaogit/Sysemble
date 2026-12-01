//! Small helpers: JSON string escaping, path display for arbitrary bytes,
//! human-readable sizes, glob matching.

/// Escape a valid UTF-8 string for inclusion in JSON.
pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Render arbitrary bytes as a single line. Invalid UTF-8 and control bytes
/// become `\xNN`; this keeps the exact byte values visible in text and is also
/// valid ASCII, so it can be embedded in JSON as-is.
pub fn bytes_display(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() + 8);
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                for c in s.chars() {
                    push_char(&mut out, c);
                }
                break;
            }
            Err(e) => {
                let valid = e.valid_up_to();
                let s = std::str::from_utf8(&rest[..valid]).unwrap();
                for c in s.chars() {
                    push_char(&mut out, c);
                }
                let bad_len = e.error_len().unwrap_or(rest.len() - valid);
                for b in &rest[valid..valid + bad_len] {
                    out.push_str(&format!("\\x{:02x}", b));
                }
                rest = &rest[valid + bad_len..];
                if rest.is_empty() {
                    break;
                }
            }
        }
    }
    out
}

fn push_char(out: &mut String, c: char) {
    match c {
        '\n' => out.push_str("\\n"),
        '\r' => out.push_str("\\r"),
        '\t' => out.push_str("\\t"),
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        c if (c as u32) < 0x20 || c == '\u{7f}' => out.push_str(&format!("\\x{:02x}", c as u32)),
        c => out.push(c),
    }
}

pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

pub fn human_size(n: u64) -> String {
    const K: f64 = 1024.0;
    if n < 1024 {
        return format!("{} B", n);
    }
    let n = n as f64;
    if n < K * K {
        format!("{:.1} KiB", n / K)
    } else if n < K * K * K {
        format!("{:.1} MiB", n / (K * K))
    } else {
        format!("{:.2} GiB", n / (K * K * K))
    }
}

pub fn mode_string(mode: u32) -> String {
    format!("{:04o}", mode & 0o7777)
}

fn is_utf8_clean(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok() && !bytes.iter().any(|b| *b < 0x20 || *b == 0x7f)
}

/// Path as JSON string, plus an optional exact-bytes field for non-UTF-8 or
/// control-byte paths.
pub fn path_json_field(out: &mut Vec<(String, String)>, key: &str, path: &[u8]) {
    if is_utf8_clean(path) {
        out.push((
            key.to_string(),
            format!("\"{}\"", json_escape(std::str::from_utf8(path).unwrap())),
        ));
    } else {
        out.push((
            key.to_string(),
            format!("\"{}\"", json_escape(&bytes_display(path))),
        ));
        out.push((format!("{}_hex", key), format!("\"{}\"", hex(path))));
    }
}

/// Glob matcher used by the exclusion list.
/// `*` matches any run without `/`, `**` matches anything including `/`,
/// `?` matches one non-`/` byte, `[abc]` / `[a-z]` and `[!...]` are supported.
pub fn glob_match(pat: &[u8], text: &[u8]) -> bool {
    fn inner(pat: &[u8], text: &[u8]) -> bool {
        if pat.is_empty() {
            return text.is_empty();
        }
        match pat[0] {
            b'*' => {
                if pat.len() > 1 && pat[1] == b'*' {
                    // `**` (optionally followed by `/`)
                    let mut p = &pat[2..];
                    if p.first() == Some(&b'/') {
                        p = &p[1..];
                        if inner(p, text) {
                            return true;
                        }
                    }
                    for i in 0..=text.len() {
                        if inner(p, &text[i..]) {
                            return true;
                        }
                    }
                    false
                } else {
                    let p = &pat[1..];
                    for i in 0..=text.len() {
                        if inner(p, &text[i..]) {
                            return true;
                        }
                        if i < text.len() && text[i] == b'/' {
                            break;
                        }
                    }
                    false
                }
            }
            b'?' => !text.is_empty() && text[0] != b'/' && inner(&pat[1..], &text[1..]),
            b'[' => {
                if text.is_empty() || text[0] == b'/' {
                    return false;
                }
                let mut i = 1;
                let negate = pat.get(i) == Some(&b'!') || pat.get(i) == Some(&b'^');
                if negate {
                    i += 1;
                }
                let mut matched = false;
                let start = i;
                while i < pat.len() && (pat[i] != b']' || i == start) {
                    if i + 2 < pat.len() && pat[i + 1] == b'-' && pat[i + 2] != b']' {
                        if text[0] >= pat[i] && text[0] <= pat[i + 2] {
                            matched = true;
                        }
                        i += 3;
                    } else {
                        if text[0] == pat[i] {
                            matched = true;
                        }
                        i += 1;
                    }
                }
                if i >= pat.len() {
                    return false; // unterminated class: literal
                }
                if matched != negate {
                    inner(&pat[i + 1..], &text[1..])
                } else {
                    false
                }
            }
            c => !text.is_empty() && text[0] == c && inner(&pat[1..], &text[1..]),
        }
    }
    inner(pat, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob_match(b"/var/log/**", b"/var/log/syslog"));
        // `/**` needs the separator; Exclusions strips it to a prefix rule so
        // the directory itself matches as well.
        assert!(!glob_match(b"/var/log/**", b"/var/log"));
        assert!(glob_match(b"/tmp/*", b"/tmp/x"));
        assert!(!glob_match(b"/tmp/*", b"/tmp/x/y"));
        assert!(glob_match(b"/home/*/.cache/**", b"/home/a/.cache/x"));
        assert!(glob_match(b"*.log", b"a.log"));
        assert!(!glob_match(b"*.log", b"a.log.1"));
    }

    #[test]
    fn display() {
        assert_eq!(bytes_display(b"a b\n"), "a b\\n");
        assert_eq!(bytes_display(&[b'a', 0xff, b'b']), "a\\xffb");
    }
}
