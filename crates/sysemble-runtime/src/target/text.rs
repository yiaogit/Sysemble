//! Serial output as text (contract L6): terminal control sequences removed.
//!
//! The raw bytes are kept as they came; this is only what is returned and
//! compared. Removed: escape sequences (colours, cursor movement, window
//! titles), and control characters other than the line feed and the tab. A
//! carriage return ends a line like a line feed does — a console writes
//! `\r\n`, and a progress line that rewrites itself with `\r` alone becomes
//! one line per rewrite rather than one line of everything run together.

/// The text of `bytes` without terminal control sequences. Bytes that are
/// not UTF-8 become the replacement character.
pub fn serial_text(bytes: &[u8]) -> String {
    let mut plain = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            0x1b => index = after_escape(bytes, index),
            b'\r' => {
                // `\r\n` is one line end, not two.
                if bytes.get(index + 1) != Some(&b'\n') {
                    plain.push(b'\n');
                }
                index += 1;
            }
            b'\n' | b'\t' => {
                plain.push(byte);
                index += 1;
            }
            // The rest of C0, and DEL.
            0x00..=0x1f | 0x7f => index += 1,
            _ => {
                plain.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&plain).into_owned()
}

/// The index just past the escape sequence that starts at `start`.
fn after_escape(bytes: &[u8], start: usize) -> usize {
    match bytes.get(start + 1) {
        // CSI: parameters and intermediates, then one final byte.
        Some(b'[') => {
            let mut index = start + 2;
            while let Some(byte) = bytes.get(index) {
                index += 1;
                if (0x40..=0x7e).contains(byte) {
                    break;
                }
                if !(0x20..=0x3f).contains(byte) {
                    // Not a sequence after all; leave what follows alone.
                    index -= 1;
                    break;
                }
            }
            index
        }
        // OSC and the other string sequences: up to BEL or ESC \.
        Some(b']' | b'P' | b'X' | b'^' | b'_') => {
            let mut index = start + 2;
            while let Some(byte) = bytes.get(index) {
                if *byte == 0x07 {
                    return index + 1;
                }
                if *byte == 0x1b && bytes.get(index + 1) == Some(&b'\\') {
                    return index + 2;
                }
                // A string sequence does not run over a line end; a stray
                // introducer must not swallow the rest of the log.
                if *byte == b'\n' {
                    return index;
                }
                index += 1;
            }
            index
        }
        // Two-byte sequences with an intermediate, such as `ESC ( B`.
        Some(0x20..=0x2f) => {
            let mut index = start + 2;
            while bytes
                .get(index)
                .is_some_and(|byte| (0x20..=0x2f).contains(byte))
            {
                index += 1;
            }
            (index + 1).min(bytes.len())
        }
        // Any other single character after ESC.
        Some(_) => start + 2,
        None => start + 1,
    }
}

/// The last `count` lines of `text`. A final line end does not count as an
/// empty line after it.
pub fn last_lines(text: &str, count: usize) -> &str {
    let body = text.strip_suffix('\n').unwrap_or(text);
    let mut start = body.len();
    for _ in 0..count {
        match body[..start].rfind('\n') {
            Some(at) => start = at,
            None => return text,
        }
    }
    &text[start + 1..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_passes_through() {
        assert_eq!(serial_text(b"login: \n"), "login: \n");
        assert_eq!(
            serial_text("caf\u{e9} \u{4e2d}\n".as_bytes()),
            "caf\u{e9} \u{4e2d}\n"
        );
        assert_eq!(serial_text(b"a\tb"), "a\tb");
        assert_eq!(serial_text(b""), "");
    }

    #[test]
    fn colours_cursor_moves_and_titles_are_removed() {
        assert_eq!(
            serial_text(b"\x1b[0;32m  OK  \x1b[0m Started\n"),
            "  OK   Started\n"
        );
        assert_eq!(serial_text(b"\x1b[2J\x1b[H\x1b[?25lmenu"), "menu");
        assert_eq!(serial_text(b"\x1b]0;window title\x07prompt$ "), "prompt$ ");
        assert_eq!(serial_text(b"\x1b]0;title\x1b\\prompt$ "), "prompt$ ");
        assert_eq!(serial_text(b"\x1b(Bplain\x1b=x\x1b>y"), "plainxy");
        assert_eq!(serial_text(b"\x1bPsome device string\x1b\\after"), "after");
    }

    #[test]
    fn carriage_returns_end_lines_and_other_controls_vanish() {
        assert_eq!(serial_text(b"one\r\ntwo\r\n"), "one\ntwo\n");
        assert_eq!(serial_text(b"10%\r50%\r100%\r\n"), "10%\n50%\n100%\n");
        assert_eq!(serial_text(b"a\x08b\x00c\x7fd\x07e"), "abcde");
    }

    #[test]
    fn broken_sequences_do_not_swallow_the_log() {
        // An unterminated title stops at the end of its line.
        assert_eq!(
            serial_text(b"\x1b]0;never closed\nnext line\n"),
            "\nnext line\n"
        );
        // An escape at the very end, and a CSI cut short.
        assert_eq!(serial_text(b"text\x1b"), "text");
        assert_eq!(serial_text(b"text\x1b["), "text");
        assert_eq!(serial_text(b"text\x1b[31"), "text");
        // A CSI interrupted by a line end keeps the line end.
        assert_eq!(serial_text(b"a\x1b[31\nb"), "a\nb");
        // Bytes that are not UTF-8 are replaced, not dropped silently.
        assert_eq!(serial_text(b"a\xffb"), "a\u{fffd}b");
    }

    #[test]
    fn the_last_lines_of_a_text() {
        let text = "one\ntwo\nthree\n";
        assert_eq!(last_lines(text, 1), "three\n");
        assert_eq!(last_lines(text, 2), "two\nthree\n");
        assert_eq!(last_lines(text, 3), text);
        assert_eq!(last_lines(text, 10), text);
        assert_eq!(last_lines("no line end", 1), "no line end");
        assert_eq!(last_lines("a\nb", 1), "b");
        assert_eq!(last_lines("", 5), "");
        assert_eq!(last_lines("a\n\n", 1), "\n");
    }
}
