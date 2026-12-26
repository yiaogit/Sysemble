//! The settings of OpenWrt, `/etc/config/*`: sections of a kind, each with its
//! options.
//!
//! ```text
//! config mount
//!     option target '/home'
//!     option enabled '1'
//! ```

use std::collections::BTreeMap;

use super::startup::systemd::words;

pub(crate) struct Section {
    pub kind: Vec<u8>,
    options: BTreeMap<Vec<u8>, Vec<u8>>,
}

impl Section {
    pub fn says(&self, option: &str) -> Option<&[u8]> {
        self.options.get(option.as_bytes()).map(|value| &value[..])
    }

    /// Whether it is there and switched off, in one of the ways its scripts
    /// take for that.
    pub fn is_off(&self, option: &str) -> bool {
        let off = [&b"0"[..], b"off", b"no", b"false", b"disabled"];
        self.says(option).is_some_and(|value| off.contains(&value))
    }
}

/// The sections of one file, in their order. The last word about an option
/// counts.
pub(crate) fn sections(text: &[u8]) -> Vec<Section> {
    let mut found: Vec<Section> = Vec::new();
    for line in text.split(|b| *b == b'\n') {
        let words = words(line);
        match &words[..] {
            [first, kind, ..] if first == b"config" => found.push(Section {
                kind: kind.clone(),
                options: BTreeMap::new(),
            }),
            [first, name, value, ..] if first == b"option" => {
                if let Some(section) = found.last_mut() {
                    section.options.insert(name.clone(), value.clone());
                }
            }
            _ => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_has_sections_with_options() {
        let text = b"# config no\noption lost 1\nconfig mount 'one'\n\toption target '/my data'\n\
            \toption enabled 'off'\n\toption enabled \"0\"\n\tlist more x\nconfig swap\n\
            \toption device /dev/sda2\n";
        let found = sections(text);
        let kinds: Vec<&[u8]> = found.iter().map(|one| &one.kind[..]).collect();
        assert_eq!(kinds, [&b"mount"[..], b"swap"]);
        assert_eq!(found[0].says("target"), Some(&b"/my data"[..]));
        assert!(found[0].is_off("enabled") && !found[1].is_off("enabled"));
        assert_eq!(found[1].says("device"), Some(&b"/dev/sda2"[..]));
        assert_eq!(found[1].says("target"), None);
    }
}
