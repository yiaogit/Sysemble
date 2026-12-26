//! ELF files that say what they are told to say.
//!
//! They have no code. The exam puts them into a copy of a system to see
//! whether the rules notice them, and tests read them back.

use super::{Class, MAGIC};

#[derive(Debug, Clone)]
pub(crate) struct Make {
    pub machine: u16,
    pub wide: bool,
    pub big_endian: bool,
    pub class: Class,
    pub interpreter: Option<String>,
    pub needed: Vec<String>,
    pub soname: Option<String>,
    /// It is a library although it does not say what it is called, as something
    /// that a program loads by its path.
    pub plugin: bool,
    pub rpath: Option<String>,
    pub runpath: Option<String>,
    /// The permissions it asks for its stack; `None`: it does not say.
    pub stack: Option<u32>,
    pub relro: bool,
    pub bind_now: bool,
    /// Library and version.
    pub wanted: Vec<(String, String)>,
    pub offers: Vec<String>,
}

/// The same file with a table of two sections behind it: none, and one with code.
/// Of what a debugger wants there is only the name of that, and `is_there` is
/// false.
#[cfg(test)]
pub(crate) fn with_sections(mut bytes: Vec<u8>, is_there: bool) -> Vec<u8> {
    let at = bytes.len() as u64;
    let is_wide = bytes[4] == 2;
    let (size, places) = match is_wide {
        true => (64, (40, 58, 60)),
        false => (40, (32, 46, 48)),
    };
    let mut table = vec![0; 2 * size];
    table[size + 4] = if is_there { 1 } else { 8 };
    table[size + 8] = 2 | 4;
    bytes.extend(table);
    let width = if is_wide { 8 } else { 4 };
    bytes[places.0..places.0 + width].copy_from_slice(&at.to_le_bytes()[..width]);
    bytes[places.1] = size as u8;
    bytes[places.2] = 2;
    bytes
}

impl Make {
    /// A static program built with all protections.
    pub fn program(machine: u16) -> Make {
        Make {
            machine,
            wide: !matches!(machine, super::X86 | super::ARM),
            big_endian: false,
            class: Class::Anywhere,
            interpreter: None,
            needed: Vec::new(),
            soname: None,
            plugin: false,
            rpath: None,
            runpath: None,
            stack: Some(6),
            relro: true,
            bind_now: true,
            wanted: Vec::new(),
            offers: Vec::new(),
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        // Address and place in the file are the same, but for a fixed one.
        let base: u64 = if self.class == Class::Fixed {
            0x40_0000
        } else {
            0
        };
        let mut strings = vec![0u8];
        let mut say = |text: &str| {
            let at = strings.len() as u64;
            strings.extend_from_slice(text.as_bytes());
            strings.push(0);
            at
        };
        let mut entries: Vec<(u64, u64)> = Vec::new();
        entries.extend(self.needed.iter().map(|name| (1, say(name))));
        for (tag, text) in [(14, &self.soname), (15, &self.rpath), (29, &self.runpath)] {
            entries.extend(text.iter().map(|text| (tag, say(text))));
        }
        let program = self.soname.is_none() && !self.plugin;
        let flags = u64::from(self.bind_now) | if program { 0x0800_0000 } else { 0 };
        entries.push((0x6fff_fffb, flags));
        let wanted: Vec<(u64, u64)> = self
            .wanted
            .iter()
            .map(|(library, version)| (say(library), say(version)))
            .collect();
        let offers: Vec<u64> = self.offers.iter().map(|version| say(version)).collect();

        // Fixed ones without libraries are the only ones without this table.
        let dynamic = self.class == Class::Anywhere || self.interpreter.is_some();
        let (head, one, word) = if self.wide { (64, 56, 8) } else { (52, 32, 4) };
        let count = 1
            + usize::from(self.interpreter.is_some())
            + usize::from(dynamic)
            + usize::from(self.stack.is_some())
            + usize::from(self.relro);
        let interpreter = self.interpreter.as_ref().map(|path| {
            let mut path = path.clone().into_bytes();
            path.push(0);
            path
        });
        let interpreter_at = head + one * count;
        let strings_at = interpreter_at + interpreter.as_ref().map_or(0, Vec::len);
        let versions_at = (strings_at + strings.len()).next_multiple_of(8);
        let mut versions = Vec::new();
        for (index, (library, version)) in wanted.iter().enumerate() {
            let last = index + 1 == wanted.len();
            self.put(&mut versions, 1, 2);
            self.put(&mut versions, 1, 2);
            self.put(&mut versions, *library, 4);
            self.put(&mut versions, 16, 4);
            self.put(&mut versions, if last { 0 } else { 32 }, 4);
            for (value, width) in [(0, 4), (0, 2), (2, 2), (*version, 4), (0, 4)] {
                self.put(&mut versions, value, width);
            }
        }
        let offers_at = versions_at + versions.len();
        for (index, version) in offers.iter().enumerate() {
            let last = index + 1 == offers.len();
            for (value, width) in [(1, 2), (0, 2), (index as u64 + 1, 2), (1, 2), (0, 4)] {
                self.put(&mut versions, value, width);
            }
            self.put(&mut versions, 20, 4);
            self.put(&mut versions, if last { 0 } else { 28 }, 4);
            self.put(&mut versions, *version, 4);
            self.put(&mut versions, 0, 4);
        }
        let table_at = (versions_at + versions.len()).next_multiple_of(8);
        entries.push((5, base + strings_at as u64));
        entries.push((10, strings.len() as u64));
        if !wanted.is_empty() {
            entries.push((0x6fff_fffe, base + versions_at as u64));
            entries.push((0x6fff_ffff, wanted.len() as u64));
        }
        if !offers.is_empty() {
            entries.push((0x6fff_fffc, base + offers_at as u64));
            entries.push((0x6fff_fffd, offers.len() as u64));
        }
        entries.push((0, 0));
        let table_length = entries.len() * 2 * word;
        let length = table_at + if dynamic { table_length } else { 0 };

        let mut out = MAGIC.to_vec();
        out.extend([1 + u8::from(self.wide), 1 + u8::from(self.big_endian), 1]);
        out.resize(16, 0);
        let class = match self.class {
            Class::Part => 1,
            Class::Fixed => 2,
            Class::Anywhere => 3,
            Class::Other => 4,
        };
        for (value, width) in [
            (class, 2),
            (u64::from(self.machine), 2),
            (1, 4),
            (base + interpreter_at as u64, word),
            (head as u64, word),
            (0, word),
            (0, 4),
            (head as u64, 2),
            (one as u64, 2),
            (count as u64, 2),
            (0, 2),
            (0, 2),
            (0, 2),
        ] {
            self.put(&mut out, value, width);
        }
        let mut segment = |kind: u64, flags: u64, at: usize, length: usize| {
            let (at, length) = (at as u64, length as u64);
            let fields = if self.wide {
                [kind, flags, at, base + at, base + at, length, length, 8]
            } else {
                [kind, at, base + at, base + at, length, length, flags, 8]
            };
            for (index, value) in fields.into_iter().enumerate() {
                let half = self.wide && index < 2;
                self.put(&mut out, value, if half { 4 } else { word });
            }
        };
        if let Some(path) = &interpreter {
            segment(3, 4, interpreter_at, path.len());
        }
        segment(1, 5, 0, length);
        if dynamic {
            segment(2, 6, table_at, table_length);
        }
        if let Some(flags) = self.stack {
            segment(0x6474_e551, u64::from(flags), 0, 0);
        }
        if self.relro {
            segment(0x6474_e552, 4, table_at.min(length), 0);
        }
        out.extend(interpreter.unwrap_or_default());
        out.extend(&strings);
        out.resize(versions_at, 0);
        out.extend(&versions);
        out.resize(table_at, 0);
        if dynamic {
            for (tag, value) in entries {
                self.put(&mut out, tag, word);
                self.put(&mut out, value, word);
            }
        }
        out
    }

    fn put(&self, out: &mut Vec<u8>, value: u64, width: usize) {
        let bytes = value.to_be_bytes();
        let bytes = &bytes[8 - width..];
        if self.big_endian {
            out.extend(bytes);
        } else {
            out.extend(bytes.iter().rev());
        }
    }
}
