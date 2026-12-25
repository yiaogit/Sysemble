//! From the emulator's key names to the host's keyboard (MP contract item 4).
//!
//! A press reaches a peer target the way a key of the host's own keyboard
//! would reach a virtual machine shown in a window: as a key event with the
//! host's key code. The modifiers go separately, by name; the helper turns
//! each into the event a real keyboard sends for it (S33-K). This module
//! only maps names; nothing here talks to a target.

use serde::Serialize;
use serde_json::{json, Value};

use crate::target::keys::presses_for_text;

/// A modifier, as the helper names it.
pub fn modifier_of(code: &str) -> Option<&'static str> {
    Some(match code {
        "shift" => "shift",
        "ctrl" => "control",
        "alt" => "option",
        _ => return None,
    })
}

/// One key that is not a modifier: the host's key code, the character it
/// gives alone and with shift, and whether it is a function key (one that
/// gives no character but a private-use one).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostKey {
    pub code: u16,
    pub plain: char,
    pub shifted: char,
    pub function: bool,
}

const fn key(code: u16, plain: char, shifted: char) -> HostKey {
    HostKey {
        code,
        plain,
        shifted,
        function: false,
    }
}

const fn function(code: u16, character: u32) -> HostKey {
    // Every one of these is a valid character (the private-use block).
    let character = match char::from_u32(character) {
        Some(character) => character,
        None => ' ',
    };
    HostKey {
        code,
        plain: character,
        shifted: character,
        function: true,
    }
}

/// The host key for one of the emulator's key names (see
/// `keys::every_key_code`), on a US keyboard.
pub fn host_key(code: &str) -> Option<HostKey> {
    Some(match code {
        "a" => key(0, 'a', 'A'),
        "s" => key(1, 's', 'S'),
        "d" => key(2, 'd', 'D'),
        "f" => key(3, 'f', 'F'),
        "h" => key(4, 'h', 'H'),
        "g" => key(5, 'g', 'G'),
        "z" => key(6, 'z', 'Z'),
        "x" => key(7, 'x', 'X'),
        "c" => key(8, 'c', 'C'),
        "v" => key(9, 'v', 'V'),
        "b" => key(11, 'b', 'B'),
        "q" => key(12, 'q', 'Q'),
        "w" => key(13, 'w', 'W'),
        "e" => key(14, 'e', 'E'),
        "r" => key(15, 'r', 'R'),
        "y" => key(16, 'y', 'Y'),
        "t" => key(17, 't', 'T'),
        "1" => key(18, '1', '!'),
        "2" => key(19, '2', '@'),
        "3" => key(20, '3', '#'),
        "4" => key(21, '4', '$'),
        "6" => key(22, '6', '^'),
        "5" => key(23, '5', '%'),
        "equal" => key(24, '=', '+'),
        "9" => key(25, '9', '('),
        "7" => key(26, '7', '&'),
        "minus" => key(27, '-', '_'),
        "8" => key(28, '8', '*'),
        "0" => key(29, '0', ')'),
        "bracket_right" => key(30, ']', '}'),
        "o" => key(31, 'o', 'O'),
        "u" => key(32, 'u', 'U'),
        "bracket_left" => key(33, '[', '{'),
        "i" => key(34, 'i', 'I'),
        "p" => key(35, 'p', 'P'),
        "ret" => key(36, '\r', '\r'),
        "l" => key(37, 'l', 'L'),
        "j" => key(38, 'j', 'J'),
        "apostrophe" => key(39, '\'', '"'),
        "k" => key(40, 'k', 'K'),
        "semicolon" => key(41, ';', ':'),
        "backslash" => key(42, '\\', '|'),
        "comma" => key(43, ',', '<'),
        "slash" => key(44, '/', '?'),
        "n" => key(45, 'n', 'N'),
        "m" => key(46, 'm', 'M'),
        "dot" => key(47, '.', '>'),
        "tab" => key(48, '\t', '\t'),
        "spc" => key(49, ' ', ' '),
        "grave_accent" => key(50, '`', '~'),
        "backspace" => key(51, '\u{7f}', '\u{7f}'),
        "esc" => key(53, '\u{1b}', '\u{1b}'),
        "f1" => function(122, 0xF704),
        "f2" => function(120, 0xF705),
        "f3" => function(99, 0xF706),
        "f4" => function(118, 0xF707),
        "f5" => function(96, 0xF708),
        "f6" => function(97, 0xF709),
        "f7" => function(98, 0xF70A),
        "f8" => function(100, 0xF70B),
        "f9" => function(101, 0xF70C),
        "f10" => function(109, 0xF70D),
        "f11" => function(103, 0xF70E),
        "f12" => function(111, 0xF70F),
        // The host keyboard's "help" key sits where insert does.
        "insert" => function(114, 0xF727),
        "home" => function(115, 0xF729),
        "pgup" => function(116, 0xF72C),
        "delete" => function(117, 0xF728),
        "end" => function(119, 0xF72B),
        "pgdn" => function(121, 0xF72D),
        "left" => function(123, 0xF702),
        "right" => function(124, 0xF703),
        "down" => function(125, 0xF701),
        "up" => function(126, 0xF700),
        _ => return None,
    })
}

/// A key name a peer target has no key for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoKey(pub String);

/// One press as the helper takes it: the modifiers held, by name, and the
/// keys pressed while they are, each with its code and characters.
pub fn press_on_the_wire(press: &[String]) -> Result<Value, NoKey> {
    let mut modifiers = Vec::new();
    let mut keys = Vec::new();
    for code in press {
        if let Some(modifier) = modifier_of(code) {
            modifiers.push(modifier);
            continue;
        }
        let host = host_key(code).ok_or_else(|| NoKey(code.clone()))?;
        keys.push(host);
    }
    let shifted = modifiers.contains(&"shift");
    let keys: Vec<Value> = keys
        .iter()
        .map(|host| {
            json!({
                "code": host.code,
                "chars": (if shifted { host.shifted } else { host.plain }).to_string(),
                "plain": host.plain.to_string(),
                "fn": host.function,
            })
        })
        .collect();
    Ok(json!({"mods": modifiers, "keys": keys}))
}

/// How one character is typed on a US keyboard, as `spec/keymap/us-ascii.json`
/// has it. The order of the fields here is their order in the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TypedCharacter {
    pub char: char,
    pub mac_key_code: u16,
    pub shift: bool,
}

/// Every character that can be typed into a guest's window: the 95 printable
/// ASCII characters in the order of their codes, then tab and newline. Taken
/// from the table that `target.input` types text with.
pub fn us_ascii() -> Vec<TypedCharacter> {
    (0x20_u8..=0x7e)
        .map(char::from)
        .chain(['\t', '\n'])
        .map(|character| {
            let presses = presses_for_text(&character.to_string())
                .expect("every one of these is on a US keyboard");
            // One press: the key, with shift before it or not.
            let (key, modifiers) = presses[0].split_last().expect("a press has a key");
            TypedCharacter {
                char: character,
                mac_key_code: host_key(key).expect("every key has a host key").code,
                shift: modifiers.iter().any(|modifier| modifier == "shift"),
            }
        })
        .collect()
}

/// The text of `spec/keymap/us-ascii.json`; its format is described at the
/// program that writes it, `src/bin/export-keymap.rs`.
pub fn render_us_ascii() -> String {
    #[derive(Serialize)]
    struct Document {
        layout: &'static str,
        entries: Vec<TypedCharacter>,
    }
    let document = Document {
        layout: "us",
        entries: us_ascii(),
    };
    let mut text = serde_json::to_string_pretty(&document).expect("the table serializes");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::target::keys::every_key_code;

    #[test]
    fn every_key_the_tool_can_press_has_a_host_key_and_no_two_share_one() {
        let mut seen = std::collections::BTreeMap::new();
        for code in every_key_code() {
            if modifier_of(code).is_some() {
                continue;
            }
            let host = host_key(code).unwrap_or_else(|| panic!("no host key for `{code}`"));
            if let Some(other) = seen.insert(host.code, code) {
                panic!("`{code}` and `{other}` are both host key {}", host.code);
            }
        }
    }

    #[test]
    fn text_comes_out_as_the_characters_it_was() {
        // Every printable character of a US keyboard: what each press says
        // it types is the character it came from.
        let text: String = (0x20_u8..=0x7e).map(char::from).collect();
        let presses = presses_for_text(&text).unwrap();
        assert_eq!(presses.len(), text.chars().count());
        for (press, character) in presses.iter().zip(text.chars()) {
            let wire = press_on_the_wire(press).unwrap();
            assert_eq!(wire["keys"].as_array().unwrap().len(), 1, "{character}");
            assert_eq!(
                wire["keys"][0]["chars"],
                json!(character.to_string()),
                "{press:?}"
            );
            let shifted = wire["mods"] == json!(["shift"]);
            assert_eq!(
                shifted,
                press.first().map(String::as_str) == Some("shift"),
                "{press:?}"
            );
        }
    }

    #[test]
    fn modifiers_go_by_name_and_function_keys_say_so() {
        let press: Vec<String> = ["ctrl", "alt", "delete"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            press_on_the_wire(&press).unwrap(),
            json!({"mods": ["control", "option"], "keys": [
                {"code": 117, "chars": "\u{f728}", "plain": "\u{f728}", "fn": true}
            ]})
        );
        let enter = press_on_the_wire(&["ret".to_string()]).unwrap();
        assert_eq!(enter["keys"][0]["code"], json!(36));
        assert_eq!(enter["keys"][0]["fn"], json!(false));
    }

    #[test]
    fn a_name_without_a_host_key_is_named() {
        assert_eq!(
            press_on_the_wire(&["sysrq".to_string()]),
            Err(NoKey("sysrq".to_string()))
        );
    }
}
