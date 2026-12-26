//! What a kernel is told out of files that are no text: a program for the
//! firmware with a section for it, a device tree, and a script wrapped up for
//! U-Boot.

use super::super::kernel::sections;
use crate::tree::Reading;

/// No command line is longer, and nothing else that is read here.
const TEXT_MAX: usize = 64 * 1024;
const TREE_MAX: usize = 4 * 1024 * 1024;

/// The text of a section of a program for the firmware.
pub(super) fn section(file: &Reading, wanted: &str) -> Option<String> {
    let mut head = vec![0; TEXT_MAX];
    let read = file.read_at(&mut head, 0).ok()?;
    let head = &head[..read];
    if !head.starts_with(b"MZ") {
        return None;
    }
    let mut wanted_name = wanted.as_bytes().to_vec();
    wanted_name.resize(8, 0);
    let (_, at, length) = sections(head)
        .into_iter()
        .find(|(name, ..)| *name == wanted_name)?;
    let mut text = vec![0; length.min(TEXT_MAX)];
    let read = file.read_at(&mut text, at).ok()?;
    let end = text[..read].iter().position(|b| *b == 0).unwrap_or(read);
    Some(String::from_utf8_lossy(&text[..end]).into_owned())
}

fn number(bytes: &[u8], at: usize) -> Option<usize> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes([four[0], four[1], four[2], four[3]]) as usize)
}

/// `/chosen/bootargs` of a device tree.
pub(super) fn of_a_device_tree(bytes: &[u8]) -> Option<String> {
    if bytes.len() > TREE_MAX || number(bytes, 0)? != 0xd00d_feed {
        return None;
    }
    let names = number(bytes, 12)?;
    let mut at = number(bytes, 8)?;
    let mut deep = 0usize;
    let mut chosen = false;
    loop {
        let token = number(bytes, at)?;
        at += 4;
        match token {
            // A node: its name, and then what is in it.
            1 => {
                let name = bytes.get(at..)?;
                let length = name.iter().position(|b| *b == 0)?;
                deep += 1;
                chosen = deep == 2 && &name[..length] == b"chosen";
                at += (length + 4) & !3;
            }
            2 => {
                deep = deep.checked_sub(1)?;
                if chosen {
                    return None;
                }
            }
            3 => {
                let (length, name) = (number(bytes, at)?, number(bytes, at + 4)?);
                let value = bytes.get(at + 8..(at + 8).checked_add(length)?)?;
                at += 8 + ((length + 3) & !3);
                let name = bytes.get(names.checked_add(name)?..)?;
                if chosen && name.starts_with(b"bootargs\0") {
                    let end = value.iter().position(|b| *b == 0).unwrap_or(value.len());
                    return Some(String::from_utf8_lossy(&value[..end]).into_owned());
                }
            }
            4 => {}
            _ => return None,
        }
    }
}

/// The text of a script with the head U-Boot wants in front of it.
pub(super) fn wrapped_script(bytes: &[u8]) -> Option<String> {
    const SCRIPT: u8 = 6;
    if number(bytes, 0)? != 0x2705_1956 || *bytes.get(30)? != SCRIPT || *bytes.get(31)? != 0 {
        return None;
    }
    // The lengths of the texts, and a zero behind them.
    let length = number(bytes, 64)?;
    let mut at = 68;
    while number(bytes, at)? != 0 {
        at += 4;
    }
    let text = bytes.get(at + 4..)?;
    Some(String::from_utf8_lossy(&text[..length.min(text.len())]).into_owned())
}

#[cfg(test)]
pub(super) mod make {
    /// A program for the firmware with these sections.
    pub fn program(all: &[(&str, &str)]) -> Vec<u8> {
        let mut bytes = vec![0u8; 0x400];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c] = 0x80;
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x86] = all.len() as u8;
        for (index, (name, text)) in all.iter().enumerate() {
            let entry = 0x98 + 40 * index;
            let at = bytes.len() as u32;
            bytes[entry..entry + name.len()].copy_from_slice(name.as_bytes());
            bytes[entry + 8..entry + 12].copy_from_slice(&(text.len() as u32).to_le_bytes());
            let whole = text.len().next_multiple_of(512) as u32;
            bytes[entry + 16..entry + 20].copy_from_slice(&whole.to_le_bytes());
            bytes[entry + 20..entry + 24].copy_from_slice(&at.to_le_bytes());
            bytes.extend(text.bytes());
            bytes.resize(at as usize + whole as usize, 0);
        }
        // As long as a kernel is at least.
        bytes.resize(bytes.len().max(70 * 1024), 0);
        bytes
    }

    /// A device tree with a `chosen` in it.
    pub fn device_tree(told: &str) -> Vec<u8> {
        let mut tree: Vec<u8> = Vec::new();
        let put = |tree: &mut Vec<u8>, number: usize| tree.extend((number as u32).to_be_bytes());
        for (name, inside) in [("", false), ("memory", false), ("chosen", true)] {
            put(&mut tree, 1);
            tree.extend(name.bytes());
            tree.push(0);
            tree.resize(tree.len().next_multiple_of(4), 0);
            if inside {
                put(&mut tree, 3);
                put(&mut tree, told.len() + 1);
                put(&mut tree, 0);
                tree.extend(told.bytes());
                tree.push(0);
                tree.resize(tree.len().next_multiple_of(4), 0);
            }
            if !name.is_empty() {
                put(&mut tree, 2);
            }
        }
        put(&mut tree, 2);
        put(&mut tree, 9);
        let mut bytes = Vec::new();
        for number in [
            0xd00d_feed,
            40 + tree.len() + 9,
            40,
            40 + tree.len(),
            0,
            17,
            16,
            0,
            9,
            tree.len(),
        ] {
            put(&mut bytes, number);
        }
        bytes.extend(tree);
        bytes.extend(b"bootargs\0");
        bytes
    }

    pub fn wrapped(script: &str) -> Vec<u8> {
        let mut bytes = vec![0u8; 64];
        bytes[..4].copy_from_slice(&0x2705_1956u32.to_be_bytes());
        bytes[30] = 6;
        bytes.extend((script.len() as u32).to_be_bytes());
        bytes.extend(0u32.to_be_bytes());
        bytes.extend(script.bytes());
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_tree_and_a_wrapped_script_say_what_is_in_them() {
        let tree = make::device_tree("root=/dev/a quiet");
        assert_eq!(
            of_a_device_tree(&tree).as_deref(),
            Some("root=/dev/a quiet")
        );
        let script = make::wrapped("setenv a b\n");
        assert_eq!(wrapped_script(&script).as_deref(), Some("setenv a b\n"));
        // Cut off or changed anywhere, they are read to an end.
        for bytes in [&tree, &script] {
            for at in 0..bytes.len() {
                let _ = (of_a_device_tree(&bytes[..at]), wrapped_script(&bytes[..at]));
                let mut other = bytes.to_vec();
                other[at] ^= 0xff;
                let _ = (of_a_device_tree(&other), wrapped_script(&other));
            }
        }
    }
}
