//! Small platform-independent helpers: path escaping, glob matching, sizes.

/// Escape arbitrary path bytes for a single line of text.
///
/// The rules (also documented in the report):
///
/// * valid UTF-8 that contains no control bytes is copied through unchanged;
/// * `\n`, `\r`, `\t`, `"` and `\` become `\\n`, `\\r`, `\\t`, `\\"`, `\\\\`;
/// * any other byte below `0x20` or the byte `0x7f` becomes `\xNN`;
/// * bytes that are not valid UTF-8 become `\xNN` one by one.
///
/// JSON output additionally carries `path_hex` (the exact bytes, lowercase
/// hex) for every path that is not "clean", so the escape is reversible there.
pub fn escape_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() + 8);
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(text) => {
                for c in text.chars() {
                    push_escaped_char(&mut out, c);
                }
                break;
            }
            Err(err) => {
                let valid = err.valid_up_to();
                // `valid_up_to` is a valid UTF-8 prefix.
                if let Ok(text) = std::str::from_utf8(&rest[..valid]) {
                    for c in text.chars() {
                        push_escaped_char(&mut out, c);
                    }
                }
                let bad_len = err.error_len().unwrap_or(rest.len() - valid);
                for b in &rest[valid..valid + bad_len] {
                    push_hex_byte(&mut out, *b);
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

fn push_escaped_char(out: &mut String, c: char) {
    match c {
        '\n' => out.push_str("\\n"),
        '\r' => out.push_str("\\r"),
        '\t' => out.push_str("\\t"),
        '"' => out.push_str("\\\""),
        '\\' => out.push_str("\\\\"),
        c if (c as u32) < 0x20 || c == '\u{7f}' => push_hex_byte(out, c as u8),
        c => out.push(c),
    }
}

fn push_hex_byte(out: &mut String, b: u8) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push('\\');
    out.push('x');
    out.push(HEX[(b >> 4) as usize] as char);
    out.push(HEX[(b & 0x0f) as usize] as char);
}

/// True when a path needs the extra `path_hex` field in JSON: not valid UTF-8,
/// or it contains a control byte that the text form escapes.
pub fn needs_hex(bytes: &[u8]) -> bool {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.chars().any(|c| (c as u32) < 0x20 || c == '\u{7f}'),
        Err(_) => true,
    }
}

/// Lowercase hex of arbitrary bytes.
pub fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Human-readable size, used only in the text report.
pub fn human_size(n: u64) -> String {
    const K: f64 = 1024.0;
    if n < 1024 {
        return format!("{n} B");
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

/// Permission bits as an octal string, e.g. `0644`.
pub fn mode_string(mode: u32) -> String {
    format!("{:04o}", mode & 0o7777)
}

/// Cut a string to at most `max` characters, appending `...` when cut.
pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(3)).collect();
    out.push_str("...");
    out
}

/// Glob matcher used by the exclusion list.
///
/// `*` matches any run without `/`, `**` matches anything including `/`,
/// `?` matches one non-`/` byte, `[abc]`, `[a-z]` and `[!...]` are supported.
pub fn glob_match(pattern: &[u8], text: &[u8]) -> bool {
    fn inner(pattern: &[u8], text: &[u8]) -> bool {
        if pattern.is_empty() {
            return text.is_empty();
        }
        match pattern[0] {
            b'*' => {
                if pattern.len() > 1 && pattern[1] == b'*' {
                    let mut p = &pattern[2..];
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
                    let p = &pattern[1..];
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
            b'?' => !text.is_empty() && text[0] != b'/' && inner(&pattern[1..], &text[1..]),
            b'[' => {
                if text.is_empty() || text[0] == b'/' {
                    return false;
                }
                let mut i = 1;
                let negate = pattern.get(i) == Some(&b'!') || pattern.get(i) == Some(&b'^');
                if negate {
                    i += 1;
                }
                let mut matched = false;
                let start = i;
                while i < pattern.len() && (pattern[i] != b']' || i == start) {
                    if i + 2 < pattern.len() && pattern[i + 1] == b'-' && pattern[i + 2] != b']' {
                        if text[0] >= pattern[i] && text[0] <= pattern[i + 2] {
                            matched = true;
                        }
                        i += 3;
                    } else {
                        if text[0] == pattern[i] {
                            matched = true;
                        }
                        i += 1;
                    }
                }
                if i >= pattern.len() {
                    return false;
                }
                if matched != negate {
                    inner(&pattern[i + 1..], &text[1..])
                } else {
                    false
                }
            }
            c => !text.is_empty() && text[0] == c && inner(&pattern[1..], &text[1..]),
        }
    }
    inner(pattern, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_is_readable_and_lossless_for_hex() {
        assert_eq!(escape_bytes(b"/space name.txt"), "/space name.txt");
        assert_eq!(escape_bytes(b"/newline\nname.txt"), "/newline\\nname.txt");
        assert_eq!(escape_bytes(b"/tab\tname"), "/tab\\tname");
        assert_eq!(escape_bytes(b"/quote\"name"), "/quote\\\"name");
        assert_eq!(escape_bytes(b"/back\\slash"), "/back\\\\slash");
        assert_eq!(escape_bytes(&[b'/', b'n', 0xff, b'.']), "/n\\xff.");
        assert_eq!(escape_bytes(b"/del\x7f"), "/del\\x7f");
        // Reversible through the hex form.
        let raw = &[b'/', 0x00, 0x0a, 0xff, b'x'][..];
        assert_eq!(hex(raw), "2f000aff78");
        assert!(needs_hex(raw));
        assert!(!needs_hex(b"/plain/utf8/\xc3\xa9"));
        assert!(needs_hex(b"/newline\nname"));
    }

    #[test]
    fn globs() {
        assert!(glob_match(b"/var/log/**", b"/var/log/syslog"));
        assert!(glob_match(b"/var/log/**", b"/var/log/a/b"));
        assert!(!glob_match(b"/var/log/**", b"/var/log"));
        assert!(glob_match(b"/tmp/*", b"/tmp/x"));
        assert!(!glob_match(b"/tmp/*", b"/tmp/x/y"));
        assert!(glob_match(b"/home/*/.cache/**", b"/home/a/.cache/x"));
        assert!(glob_match(b"*.log", b"a.log"));
        assert!(!glob_match(b"*.log", b"a.log.1"));
        assert!(glob_match(b"/dev/tty[0-9]", b"/dev/tty3"));
        assert!(!glob_match(b"/dev/tty[!0-9]", b"/dev/tty3"));
    }

    #[test]
    fn sizes_and_modes() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1024), "1.0 KiB");
        assert_eq!(mode_string(0o100644), "0644");
        assert_eq!(truncate_chars("abcdef", 5), "ab...");
        assert_eq!(truncate_chars("abc", 5), "abc");
    }
}
