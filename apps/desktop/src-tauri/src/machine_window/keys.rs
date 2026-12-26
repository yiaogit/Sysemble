//! The keys of a machine's window: which key of the user's keyboard is which
//! key of the machine's, and which keys make a character.
//!
//! A position is what QEMU's remote display takes (`host::rfb`): the number
//! of the key on a PC keyboard, with the high bit set for the keys that came
//! with the longer keyboard.

/// The left and the right one.
pub const SHIFT: [u32; 2] = [0x2a, 0x36];
pub const CONTROL: [u32; 2] = [0x1d, 0x9d];
pub const ALT: [u32; 2] = [0x38, 0xb8];

pub const F: u32 = 0x21;
pub const V: u32 = 0x2f;

/// The position of a key by the number GTK has from the display: that of the
/// kernel and eight more, on X11 and on Wayland. `None`: not a key that is
/// sent; the command keys belong to this computer.
pub fn position(hardware: u16) -> Option<u32> {
    let kernel = u32::from(hardware.checked_sub(8)?);
    Some(match kernel {
        // Up to the number pad's point the kernel counts like the keyboard.
        1..=83 => kernel,
        86 => 0x56,
        87 => 0x57,
        88 => 0x58,
        96 => 0x9c,
        97 => 0x9d,
        98 => 0xb5,
        // Print: the kernel of the guest knows it by this number.
        99 => 0xb7,
        100 => 0xb8,
        102 => 0xc7,
        103 => 0xc8,
        104 => 0xc9,
        105 => 0xcb,
        106 => 0xcd,
        107 => 0xcf,
        108 => 0xd0,
        109 => 0xd1,
        110 => 0xd2,
        111 => 0xd3,
        119 => 0xc6,
        127 => 0xdd,
        // The keys that only Japanese and Brazilian keyboards have.
        89 => 0x73,
        92 => 0x79,
        93 => 0x70,
        94 => 0x7b,
        124 => 0x7d,
        _ => return None,
    })
}

/// The key that makes `character` on a US keyboard, and whether with shift.
pub fn of_character(character: char) -> Option<(u32, bool)> {
    /// Where a row begins, and what is on it without and with shift.
    const ROWS: [(u32, &str, &str); 6] = [
        (0x02, "1234567890-=", "!@#$%^&*()_+"),
        (0x10, "qwertyuiop[]", "QWERTYUIOP{}"),
        (0x1e, "asdfghjkl;'`", "ASDFGHJKL:\"~"),
        (0x2b, "\\zxcvbnm,./", "|ZXCVBNM<>?"),
        (0x39, " ", ""),
        (0x0f, "\t", ""),
    ];
    if character == '\n' {
        return Some((0x1c, false));
    }
    ROWS.iter().find_map(|(first, plain, shifted)| {
        let on = |row: &str| Some(*first + u32::try_from(row.find(character)?).ok()?);
        on(plain)
            .map(|key| (key, false))
            .or_else(|| on(shifted).map(|key| (key, true)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::rfb::key_position;

    /// The names a page has for the keys, by the kernel's numbers
    /// (linux/input-event-codes.h).
    const NAMES: [(u16, &str); 103] = [
        (1, "Escape"),
        (2, "Digit1"),
        (3, "Digit2"),
        (4, "Digit3"),
        (5, "Digit4"),
        (6, "Digit5"),
        (7, "Digit6"),
        (8, "Digit7"),
        (9, "Digit8"),
        (10, "Digit9"),
        (11, "Digit0"),
        (12, "Minus"),
        (13, "Equal"),
        (14, "Backspace"),
        (15, "Tab"),
        (16, "KeyQ"),
        (17, "KeyW"),
        (18, "KeyE"),
        (19, "KeyR"),
        (20, "KeyT"),
        (21, "KeyY"),
        (22, "KeyU"),
        (23, "KeyI"),
        (24, "KeyO"),
        (25, "KeyP"),
        (26, "BracketLeft"),
        (27, "BracketRight"),
        (28, "Enter"),
        (29, "ControlLeft"),
        (30, "KeyA"),
        (31, "KeyS"),
        (32, "KeyD"),
        (33, "KeyF"),
        (34, "KeyG"),
        (35, "KeyH"),
        (36, "KeyJ"),
        (37, "KeyK"),
        (38, "KeyL"),
        (39, "Semicolon"),
        (40, "Quote"),
        (41, "Backquote"),
        (42, "ShiftLeft"),
        (43, "Backslash"),
        (44, "KeyZ"),
        (45, "KeyX"),
        (46, "KeyC"),
        (47, "KeyV"),
        (48, "KeyB"),
        (49, "KeyN"),
        (50, "KeyM"),
        (51, "Comma"),
        (52, "Period"),
        (53, "Slash"),
        (54, "ShiftRight"),
        (55, "NumpadMultiply"),
        (56, "AltLeft"),
        (57, "Space"),
        (58, "CapsLock"),
        (59, "F1"),
        (60, "F2"),
        (61, "F3"),
        (62, "F4"),
        (63, "F5"),
        (64, "F6"),
        (65, "F7"),
        (66, "F8"),
        (67, "F9"),
        (68, "F10"),
        (69, "NumLock"),
        (70, "ScrollLock"),
        (71, "Numpad7"),
        (72, "Numpad8"),
        (73, "Numpad9"),
        (74, "NumpadSubtract"),
        (75, "Numpad4"),
        (76, "Numpad5"),
        (77, "Numpad6"),
        (78, "NumpadAdd"),
        (79, "Numpad1"),
        (80, "Numpad2"),
        (81, "Numpad3"),
        (82, "Numpad0"),
        (83, "NumpadDecimal"),
        (86, "IntlBackslash"),
        (87, "F11"),
        (88, "F12"),
        (96, "NumpadEnter"),
        (97, "ControlRight"),
        (98, "NumpadDivide"),
        (100, "AltRight"),
        (102, "Home"),
        (103, "ArrowUp"),
        (104, "PageUp"),
        (105, "ArrowLeft"),
        (106, "ArrowRight"),
        (107, "End"),
        (108, "ArrowDown"),
        (109, "PageDown"),
        (110, "Insert"),
        (111, "Delete"),
        (127, "ContextMenu"),
        (125, "MetaLeft"),
        (126, "MetaRight"),
    ];

    #[test]
    fn a_key_is_the_one_the_app_sends_for_its_name() {
        for (kernel, name) in NAMES {
            assert_eq!(position(kernel + 8), key_position(name), "{name}");
        }
        assert_eq!(position(0), None);
        assert_eq!(position(7), None);
        assert_eq!(position(u16::MAX), None);
    }

    /// The same characters, and shift for the same ones, as the runtime and the
    /// macOS helper type; and every key is the one with that sign on it.
    #[test]
    fn a_character_is_made_by_the_key_that_has_it() {
        let shared = sysemble_runtime::target::peer::keymap::us_ascii();
        assert_eq!(shared.len(), 97);
        for typed in shared {
            let (key, shift) = of_character(typed.char).expect("a key");
            assert_eq!(shift, typed.shift, "{:?}", typed.char);
            // The macOS number of a key names it, whoever typed it.
            let again = |other: char| of_character(other).expect("a key").0;
            for other in sysemble_runtime::target::peer::keymap::us_ascii() {
                assert_eq!(
                    again(other.char) == key,
                    other.mac_key_code == typed.mac_key_code,
                    "{:?} and {:?}",
                    typed.char,
                    other.char
                );
            }
        }
        for name in ["KeyA", "KeyZ", "KeyP", "Digit1", "Digit0", "Slash", "Minus"] {
            let character = match name {
                "Slash" => '/',
                "Minus" => '-',
                name => name.chars().last().expect("one").to_ascii_lowercase(),
            };
            let key = of_character(character).map(|(key, _)| key);
            assert_eq!(key, key_position(name), "{name}");
        }
        for (character, name) in [
            ('`', "Backquote"),
            ('\\', "Backslash"),
            (' ', "Space"),
            ('\t', "Tab"),
            ('\n', "Enter"),
            ('\'', "Quote"),
            (']', "BracketRight"),
            ('=', "Equal"),
        ] {
            assert_eq!(
                of_character(character).map(|(key, _)| key),
                key_position(name)
            );
        }
        for not in ['é', '你', '\u{7f}', '\r', '\0'] {
            assert_eq!(of_character(not), None);
        }
    }
}
