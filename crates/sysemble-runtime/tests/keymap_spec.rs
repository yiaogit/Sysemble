//! The keyboard table checked into the repository is the runtime's own (MV
//! contract item 35, acceptance 12).

use std::path::PathBuf;

use serde_json::{json, Value};
use sysemble_runtime::target::peer::keymap::render_us_ascii;

fn checked_in() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/keymap/us-ascii.json");
    std::fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "cannot read {}: {error}; run `cargo run -p sysemble-runtime --bin export-keymap`",
            path.display()
        )
    })
}

#[test]
fn the_keymap_file_is_exactly_what_the_runtimes_table_gives() {
    assert_eq!(render_us_ascii(), render_us_ascii());
    assert_eq!(
        checked_in(),
        render_us_ascii(),
        "spec/keymap/us-ascii.json is stale; run `cargo run -p sysemble-runtime --bin export-keymap`"
    );
}

#[test]
fn the_keymap_file_has_every_character_once_and_in_order() {
    let file: Value = serde_json::from_str(&checked_in()).unwrap();
    assert_eq!(file["layout"], "us");
    let characters: String = file["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["char"].as_str().unwrap())
        .collect();
    let expected: String = (0x20_u8..=0x7e)
        .map(char::from)
        .chain(['\t', '\n'])
        .collect();
    assert_eq!(characters.len(), 97);
    assert_eq!(characters, expected);
}

#[test]
fn some_characters_have_the_keys_a_us_keyboard_has_them_on() {
    let file: Value = serde_json::from_str(&checked_in()).unwrap();
    let entries = file["entries"].as_array().unwrap();
    for (character, code, shift) in [
        ("a", 0, false),
        ("A", 0, true),
        ("1", 18, false),
        ("!", 18, true),
        (" ", 49, false),
        ("\t", 48, false),
        ("\n", 36, false),
        ("~", 50, true),
    ] {
        let entry = json!({"char": character, "mac_key_code": code, "shift": shift});
        assert!(entries.contains(&entry), "{entry}");
    }
}
