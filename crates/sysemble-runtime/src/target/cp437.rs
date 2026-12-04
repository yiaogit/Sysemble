//! The text screen of a PC, read as text (design 0009 §3).
//!
//! In text mode the screen is 25 rows of 80 cells, two bytes a cell: the
//! character, then its colours. The characters are in code page 437. This
//! module turns the 4000 bytes into 25 lines; it knows nothing about where
//! the bytes came from.

/// Cells in a row.
pub const COLUMNS: usize = 80;
/// Rows on the screen.
pub const ROWS: usize = 25;
/// The size of a text buffer: a character and an attribute for every cell.
pub const BUFFER_BYTES: usize = COLUMNS * ROWS * 2;

/// 0x00–0x1f. On this screen they are pictures, not control characters.
/// 0x00 shows as a blank.
const LOW: &str = " ☺☻♥♦♣♠•◘○◙♂♀♪♫☼►◄↕‼¶§▬↨↑↓→←∟↔▲▼";

/// 0x80–0xff. 0xff shows as a blank.
const HIGH: &str = concat!(
    "ÇüéâäàåçêëèïîìÄÅ",
    "ÉæÆôöòûùÿÖÜ¢£¥₧ƒ",
    "áíóúñÑªº¿⌐¬½¼¡«»",
    "░▒▓│┤╡╢╖╕╣║╗╝╜╛┐",
    "└┴┬├─┼╞╟╚╔╩╦╠═╬╧",
    "╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀",
    "αßΓπΣσµτΦΘΩδ∞φε∩",
    "≡±≥≤⌠⌡÷≈°∙·√ⁿ²■ ",
);

/// The character a byte shows as.
pub fn character(byte: u8) -> char {
    let from = |table: &str, index: usize| table.chars().nth(index).unwrap_or(' ');
    match byte {
        0x00..=0x1f => from(LOW, usize::from(byte)),
        0x20..=0x7e => char::from(byte),
        0x7f => '⌂',
        0x80..=0xff => from(HIGH, usize::from(byte) - 0x80),
    }
}

/// The 25 lines of a text buffer, top to bottom. Blanks at the end of a line
/// are dropped, blanks inside it are kept, and an empty row is an empty
/// string. `None` when `buffer` is not exactly one screen.
pub fn lines(buffer: &[u8]) -> Option<Vec<String>> {
    if buffer.len() != BUFFER_BYTES {
        return None;
    }
    Some(
        buffer
            .as_chunks::<{ COLUMNS * 2 }>()
            .0
            .iter()
            .map(|row| {
                let text: String = row.iter().step_by(2).map(|&byte| character(byte)).collect();
                text.trim_end_matches(' ').to_string()
            })
            .collect(),
    )
}

/// Whether anything is written on the screen.
pub fn has_content(lines: &[String]) -> bool {
    lines.iter().any(|line| !line.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn the_tables_have_one_character_for_every_byte() {
        assert_eq!(LOW.chars().count(), 0x20);
        assert_eq!(HIGH.chars().count(), 0x80);
    }

    #[test]
    fn printable_ascii_is_itself() {
        for byte in 0x20..=0x7e_u8 {
            assert_eq!(character(byte), char::from(byte));
        }
    }

    #[test]
    fn the_three_blanks_and_nothing_else_share_a_character() {
        let mut seen: BTreeMap<char, Vec<u8>> = BTreeMap::new();
        for byte in 0..=255_u8 {
            seen.entry(character(byte)).or_default().push(byte);
        }
        let shared: Vec<_> = seen.iter().filter(|(_, bytes)| bytes.len() > 1).collect();
        assert_eq!(shared.len(), 1, "{shared:?}");
        assert_eq!(seen[&' '], [0x00, 0x20, 0xff]);
        // 256 bytes, three of them the blank.
        assert_eq!(seen.len(), 254);
    }

    #[test]
    fn known_cells_of_the_code_page() {
        for (byte, expected) in [
            (0x01, '☺'),
            (0x04, '♦'),
            (0x10, '►'),
            (0x18, '↑'),
            (0x1b, '←'),
            (0x1f, '▼'),
            (0x7f, '⌂'),
            (0x80, 'Ç'),
            (0x9b, '¢'),
            (0x9e, '₧'),
            (0xa5, 'Ñ'),
            (0xb0, '░'),
            (0xb3, '│'),
            (0xba, '║'),
            (0xbf, '┐'),
            (0xc0, '└'),
            (0xc4, '─'),
            (0xc9, '╔'),
            (0xcd, '═'),
            (0xd9, '┘'),
            (0xda, '┌'),
            (0xdb, '█'),
            (0xdf, '▀'),
            (0xe1, 'ß'),
            (0xe3, 'π'),
            (0xf1, '±'),
            (0xf8, '°'),
            (0xfb, '√'),
            (0xfe, '■'),
        ] {
            assert_eq!(character(byte), expected, "{byte:#04x}");
        }
    }

    /// A blank screen with `text` written from the start of `row`.
    fn screen(blank: u8, written: &[(usize, &[u8])]) -> Vec<u8> {
        let mut buffer = Vec::with_capacity(BUFFER_BYTES);
        for _ in 0..COLUMNS * ROWS {
            buffer.extend_from_slice(&[blank, 0x07]);
        }
        for (row, text) in written {
            for (column, byte) in text.iter().enumerate() {
                buffer[(row * COLUMNS + column) * 2] = *byte;
            }
        }
        buffer
    }

    #[test]
    fn a_screen_is_twenty_five_lines_without_trailing_blanks() {
        let buffer = screen(
            b' ',
            &[
                (0, b"Debian GNU/Linux 12 host tty1"),
                (2, b"host login:  a  b"),
                (24, b"\xc9\xcd\xbb"),
            ],
        );
        let lines = lines(&buffer).expect("one screen");
        assert_eq!(lines.len(), ROWS);
        assert_eq!(lines[0], "Debian GNU/Linux 12 host tty1");
        assert_eq!(lines[1], "");
        // Blanks inside a line stay.
        assert_eq!(lines[2], "host login:  a  b");
        assert_eq!(lines[24], "╔═╗");
        assert!(has_content(&lines));
    }

    #[test]
    fn the_attribute_bytes_are_not_read_as_characters() {
        // Every attribute is a printable letter; no row may show it.
        let mut buffer = screen(b' ', &[(3, b"x")]);
        for cell in buffer.as_chunks_mut::<2>().0 {
            cell[1] = b'A';
        }
        let lines = lines(&buffer).expect("one screen");
        assert_eq!(lines[3], "x");
        assert!(lines.iter().all(|line| !line.contains('A')));
    }

    #[test]
    fn a_full_row_keeps_all_eighty_characters() {
        let row = [b'#'; COLUMNS];
        let lines = lines(&screen(b' ', &[(5, &row)])).expect("one screen");
        assert_eq!(lines[5].chars().count(), COLUMNS);
        assert_eq!(lines[4], "");
        assert_eq!(lines[6], "");
    }

    #[test]
    fn a_buffer_of_blanks_of_any_kind_has_no_content() {
        // 0xff everywhere is what a machine started with UEFI answers.
        for blank in [0x00, 0x20, 0xff] {
            let lines = lines(&screen(blank, &[])).expect("one screen");
            assert_eq!(lines, vec![String::new(); ROWS]);
            assert!(!has_content(&lines));
        }
        // … also when the attribute bytes are 0xff too.
        let lines = lines(&[0xff; BUFFER_BYTES]).expect("one screen");
        assert!(!has_content(&lines));
    }

    #[test]
    fn anything_that_is_not_exactly_one_screen_is_refused() {
        assert!(lines(&[]).is_none());
        assert!(lines(&[b' '; BUFFER_BYTES - 1]).is_none());
        assert!(lines(&[b' '; BUFFER_BYTES + 1]).is_none());
        assert!(lines(&[b' '; BUFFER_BYTES * 2]).is_none());
    }
}
