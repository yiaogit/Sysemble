//! From key names and text to what is pressed (design 0009 §6.1).
//!
//! A *press* is a set of keys held down together, written in the emulator's
//! own key code names, modifiers first. Key names (`ctrl-alt-del`) and text
//! (`ls -l\n`) both become a list of presses here; nothing in this module
//! talks to a target.

use sysemble_api::{KEY_MODIFIERS, NAMED_KEYS};

/// Keys held down together, modifiers first.
pub type Press = Vec<String>;

/// The most characters one call may type.
pub const MAX_TEXT_CHARACTERS: usize = 4096;

/// The most key names one call may send.
pub const MAX_KEY_NAMES: usize = 256;

/// The emulator's name for a key that has a name of its own in the API.
fn code_of_named(name: &str) -> Option<&'static str> {
    Some(match name {
        "enter" => "ret",
        "esc" => "esc",
        "tab" => "tab",
        "space" => "spc",
        "backspace" => "backspace",
        "del" => "delete",
        "insert" => "insert",
        "home" => "home",
        "end" => "end",
        "pgup" => "pgup",
        "pgdn" => "pgdn",
        "up" => "up",
        "down" => "down",
        "left" => "left",
        "right" => "right",
        "f1" => "f1",
        "f2" => "f2",
        "f3" => "f3",
        "f4" => "f4",
        "f5" => "f5",
        "f6" => "f6",
        "f7" => "f7",
        "f8" => "f8",
        "f9" => "f9",
        "f10" => "f10",
        "f11" => "f11",
        "f12" => "f12",
        _ => return None,
    })
}

/// The press a key name stands for: modifiers in the order `ctrl-`, `alt-`,
/// `shift-`, each at most once, then a named key or one lower-case letter or
/// digit. `None` for anything else — the same names, exactly, that
/// `sysemble_api::is_key_name` accepts.
pub fn press_for_name(name: &str) -> Option<Press> {
    let mut press = Press::new();
    let mut rest = name;
    for modifier in KEY_MODIFIERS {
        if let Some(after) = rest
            .strip_prefix(modifier)
            .and_then(|after| after.strip_prefix('-'))
        {
            press.push((*modifier).to_string());
            rest = after;
        }
    }
    if NAMED_KEYS.contains(&rest) {
        press.push(code_of_named(rest)?.to_string());
        return Some(press);
    }
    let mut characters = rest.chars();
    match (characters.next(), characters.next()) {
        (Some(c), None) if c.is_ascii_lowercase() || c.is_ascii_digit() => {
            press.push(c.to_string());
            Some(press)
        }
        _ => None,
    }
}

/// On a US keyboard: the key a character is on, and whether shift is held.
fn key_of_character(character: char) -> Option<(&'static str, bool)> {
    const LETTERS: [&str; 26] = [
        "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r",
        "s", "t", "u", "v", "w", "x", "y", "z",
    ];
    const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
    Some(match character {
        'a'..='z' => (LETTERS[character as usize - 'a' as usize], false),
        'A'..='Z' => (LETTERS[character as usize - 'A' as usize], true),
        '0'..='9' => (DIGITS[character as usize - '0' as usize], false),
        ' ' => ("spc", false),
        '\n' | '\r' => ("ret", false),
        '\t' => ("tab", false),
        '`' => ("grave_accent", false),
        '-' => ("minus", false),
        '=' => ("equal", false),
        '[' => ("bracket_left", false),
        ']' => ("bracket_right", false),
        '\\' => ("backslash", false),
        ';' => ("semicolon", false),
        '\'' => ("apostrophe", false),
        ',' => ("comma", false),
        '.' => ("dot", false),
        '/' => ("slash", false),
        '~' => ("grave_accent", true),
        '!' => ("1", true),
        '@' => ("2", true),
        '#' => ("3", true),
        '$' => ("4", true),
        '%' => ("5", true),
        '^' => ("6", true),
        '&' => ("7", true),
        '*' => ("8", true),
        '(' => ("9", true),
        ')' => ("0", true),
        '_' => ("minus", true),
        '+' => ("equal", true),
        '{' => ("bracket_left", true),
        '}' => ("bracket_right", true),
        '|' => ("backslash", true),
        ':' => ("semicolon", true),
        '"' => ("apostrophe", true),
        '<' => ("comma", true),
        '>' => ("dot", true),
        '?' => ("slash", true),
        _ => return None,
    })
}

/// A character that cannot be typed on a US keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Untypable {
    /// Which character of the text it is, counting from 1.
    pub position: usize,
    pub character: char,
}

/// The presses that type `text` on a US keyboard, one per character. A line
/// end is one press of the enter key however it is written (`\n`, `\r` or
/// `\r\n`). Text with a character that is not on the keyboard types nothing:
/// the first such character is reported.
pub fn presses_for_text(text: &str) -> Result<Vec<Press>, Untypable> {
    let mut presses = Vec::new();
    let mut previous = None;
    for (index, character) in text.chars().enumerate() {
        let after_carriage_return = previous == Some('\r');
        previous = Some(character);
        if character == '\n' && after_carriage_return {
            continue;
        }
        let (key, shifted) = key_of_character(character).ok_or(Untypable {
            position: index + 1,
            character,
        })?;
        let mut press = Press::new();
        if shifted {
            press.push("shift".to_string());
        }
        press.push(key.to_string());
        presses.push(press);
    }
    Ok(presses)
}

/// Every key code this module can produce, each once. For checking them all
/// against a real emulator.
pub fn every_key_code() -> Vec<&'static str> {
    let mut codes: Vec<&'static str> = KEY_MODIFIERS.to_vec();
    codes.extend(NAMED_KEYS.iter().filter_map(|name| code_of_named(name)));
    for character in (0x20_u8..=0x7e).map(char::from).chain(['\n', '\t']) {
        if let Some((key, _)) = key_of_character(character) {
            codes.push(key);
        }
    }
    codes.sort_unstable();
    codes.dedup();
    codes
}

#[cfg(test)]
mod tests {
    use super::*;
    use sysemble_api::is_key_name;

    fn press(keys: &[&str]) -> Press {
        keys.iter().map(|key| (*key).to_string()).collect()
    }

    #[test]
    fn every_named_key_of_the_api_has_a_key_code() {
        for name in NAMED_KEYS {
            assert!(code_of_named(name).is_some(), "{name}");
            assert_eq!(press_for_name(name).map(|p| p.len()), Some(1), "{name}");
        }
        // The ones whose code is spelled differently.
        assert_eq!(press_for_name("enter"), Some(press(&["ret"])));
        assert_eq!(press_for_name("space"), Some(press(&["spc"])));
        assert_eq!(press_for_name("del"), Some(press(&["delete"])));
        assert_eq!(press_for_name("f12"), Some(press(&["f12"])));
    }

    #[test]
    fn modifiers_come_first_in_their_one_order() {
        assert_eq!(
            press_for_name("ctrl-alt-del"),
            Some(press(&["ctrl", "alt", "delete"]))
        );
        assert_eq!(press_for_name("ctrl-c"), Some(press(&["ctrl", "c"])));
        assert_eq!(press_for_name("shift-tab"), Some(press(&["shift", "tab"])));
        assert_eq!(
            press_for_name("ctrl-alt-shift-f1"),
            Some(press(&["ctrl", "alt", "shift", "f1"]))
        );
        assert_eq!(press_for_name("alt-7"), Some(press(&["alt", "7"])));
        assert_eq!(press_for_name("x"), Some(press(&["x"])));
    }

    #[test]
    fn exactly_the_names_the_api_accepts_are_keys() {
        let mut candidates: Vec<String> = Vec::new();
        let keys: Vec<String> = NAMED_KEYS
            .iter()
            .map(|name| (*name).to_string())
            .chain(('a'..='z').map(String::from))
            .chain(('0'..='9').map(String::from))
            .chain(
                [
                    "", "A", "aa", "f13", "return", "delete", "ret", "spc", "-", "é", " ", "ctrl",
                    "shift", "alt", ".", "/", "Enter",
                ]
                .map(String::from),
            )
            .collect();
        let prefixes = [
            "",
            "ctrl-",
            "alt-",
            "shift-",
            "ctrl-alt-",
            "ctrl-shift-",
            "alt-shift-",
            "ctrl-alt-shift-",
            // Wrong order, repeated, unknown, unfinished.
            "alt-ctrl-",
            "shift-ctrl-",
            "shift-alt-",
            "ctrl-ctrl-",
            "meta-",
            "Ctrl-",
            "ctrl--",
            "ctrl",
            "-",
        ];
        for prefix in prefixes {
            for key in &keys {
                candidates.push(format!("{prefix}{key}"));
            }
        }
        let mut accepted = 0;
        for candidate in &candidates {
            let here = press_for_name(candidate).is_some();
            assert_eq!(here, is_key_name(candidate), "`{candidate}`");
            accepted += usize::from(here);
        }
        // 8 ways to hold modifiers, 27 named keys and 36 letters and digits.
        assert_eq!(accepted, 8 * (27 + 36));
    }

    #[test]
    fn every_printable_ascii_character_can_be_typed() {
        for byte in 0x20_u8..=0x7e {
            let character = char::from(byte);
            let presses = presses_for_text(&character.to_string())
                .unwrap_or_else(|_| panic!("{character:?} cannot be typed"));
            assert_eq!(presses.len(), 1, "{character:?}");
        }
    }

    #[test]
    fn two_characters_are_never_the_same_press() {
        let mut seen = std::collections::BTreeMap::new();
        for byte in 0x20_u8..=0x7e {
            let character = char::from(byte);
            let pressed = presses_for_text(&character.to_string()).expect("typable");
            if let Some(other) = seen.insert(pressed[0].clone(), character) {
                panic!("{other:?} and {character:?} are both {:?}", pressed[0]);
            }
        }
        assert_eq!(seen.len(), 95);
    }

    #[test]
    fn text_is_typed_as_on_a_us_keyboard() {
        assert_eq!(
            presses_for_text("ls -l /Tmp\n").expect("typable"),
            vec![
                press(&["l"]),
                press(&["s"]),
                press(&["spc"]),
                press(&["minus"]),
                press(&["l"]),
                press(&["spc"]),
                press(&["slash"]),
                press(&["shift", "t"]),
                press(&["m"]),
                press(&["p"]),
                press(&["ret"]),
            ]
        );
        assert_eq!(
            presses_for_text("a>b|c\t\"~\"").expect("typable"),
            vec![
                press(&["a"]),
                press(&["shift", "dot"]),
                press(&["b"]),
                press(&["shift", "backslash"]),
                press(&["c"]),
                press(&["tab"]),
                press(&["shift", "apostrophe"]),
                press(&["shift", "grave_accent"]),
                press(&["shift", "apostrophe"]),
            ]
        );
        assert_eq!(presses_for_text("").expect("typable"), Vec::<Press>::new());
    }

    #[test]
    fn a_line_end_is_one_enter_however_it_is_written() {
        let enter = press(&["ret"]);
        assert_eq!(presses_for_text("\n").unwrap(), vec![enter.clone()]);
        assert_eq!(presses_for_text("\r").unwrap(), vec![enter.clone()]);
        assert_eq!(presses_for_text("\r\n").unwrap(), vec![enter.clone()]);
        // Two line ends are two, whichever way.
        for two in ["\n\n", "\r\r", "\r\n\r\n", "\n\r", "\r\n\n", "\n\r\n"] {
            assert_eq!(presses_for_text(two).unwrap().len(), 2, "{two:?}");
        }
        assert_eq!(presses_for_text("a\r\nb").unwrap().len(), 3);
    }

    #[test]
    fn text_with_a_character_that_is_not_on_the_keyboard_types_nothing() {
        for (text, position, character) in [
            ("é", 1, 'é'),
            ("abc\u{7}", 4, '\u{7}'),
            ("ok 好", 4, '好'),
            ("a\u{1b}[A", 2, '\u{1b}'),
            ("\u{0}", 1, '\u{0}'),
            ("x\u{7f}", 2, '\u{7f}'),
            ("tab\u{b}", 4, '\u{b}'),
            // Counted in characters, not bytes; and a line end written as
            // two characters still counts as two.
            ("é\r\né", 1, 'é'),
            ("a\r\né", 4, 'é'),
        ] {
            assert_eq!(
                presses_for_text(text),
                Err(Untypable {
                    position,
                    character
                }),
                "{text:?}"
            );
        }
    }

    #[test]
    fn the_list_of_every_key_code_is_complete_and_has_no_repeats() {
        let codes = every_key_code();
        // 3 modifiers, 27 named keys, 26 letters, 10 digits, 11 keys of
        // punctuation. (Space, enter and tab are among the named ones.)
        assert_eq!(codes.len(), 3 + 27 + 26 + 10 + 11, "{codes:?}");
        for expected in [
            "ctrl",
            "alt",
            "shift",
            "ret",
            "spc",
            "delete",
            "grave_accent",
            "bracket_right",
            "f12",
            "z",
            "0",
        ] {
            assert!(codes.contains(&expected), "{expected}");
        }
        // Everything a press can contain is in the list.
        for byte in 0x20_u8..=0x7e {
            for key in &presses_for_text(&char::from(byte).to_string()).unwrap()[0] {
                assert!(codes.contains(&key.as_str()), "{key}");
            }
        }
    }
}
