//! What is started for a device: rules of udev, and lines for BusyBox's mdev.

use super::hooks::{plain_lines, without_line_ends};
use super::shell::Variables;
use super::systemd::words;
use super::{How, Reader};
use crate::tree::{join, Tree};

/// The programs that go by these rules.
pub(crate) const CALLED: &[&str] = &["systemd-udevd", "udevd", "eudev"];

const RULES: &[&str] = &[
    "/etc/udev/rules.d",
    "/usr/local/lib/udev/rules.d",
    "/usr/lib/udev/rules.d",
    "/lib/udev/rules.d",
];

/// `KEY=="x", KEY{of}+="y"`: each key without its sign, and its value.
fn parts(line: &[u8]) -> Vec<(&[u8], Vec<u8>)> {
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.iter().position(|b| *b == b'"') {
        let key = rest[..open].trim_ascii();
        // `e"…"` is a value in which `\` means something.
        let key = key
            .strip_suffix(b"e")
            .filter(|k| k.ends_with(b"="))
            .unwrap_or(key);
        let start = key
            .iter()
            .take_while(|b| b.is_ascii_whitespace() || **b == b',')
            .count();
        let end = key
            .iter()
            .rposition(|b| !b"=+-:! \t".contains(b))
            .map_or(start, |at| at + 1);
        let key = &key[start.min(end)..end];
        let (mut value, mut at) = (Vec::new(), open + 1);
        while let Some(byte) = rest.get(at) {
            at += 1;
            match byte {
                b'"' => break,
                b'\\' if rest.get(at) == Some(&b'"') => {
                    value.push(b'"');
                    at += 1;
                }
                other => value.push(*other),
            }
        }
        found.push((key, value));
        rest = &rest[at.min(rest.len())..];
    }
    found
}

/// The files with rules, and what is in them.
pub(crate) fn rules(tree: &Tree, unseen: &mut Vec<String>) -> Vec<(Vec<u8>, Vec<u8>)> {
    const MOST: u64 = 16 * 1024 * 1024;
    let places: Vec<&[u8]> = RULES.iter().map(|place| place.as_bytes()).collect();
    let files = tree.first_of_each_name(&places, b".rules").into_iter();
    files
        .filter_map(|path| {
            let bytes = tree.says(&path, MOST, unseen)?;
            Some((path, bytes))
        })
        .collect()
}

/// What rules tell the kernel: `SYSCTL{net/core/x}="1"`.
pub(crate) fn for_the_kernel(rules: &[u8]) -> Vec<(String, String)> {
    let text = without_line_ends(rules);
    let settings = plain_lines(&text).flat_map(parts);
    let settings = settings.filter_map(|(key, value)| {
        let key = key.strip_prefix(b"SYSCTL{")?.strip_suffix(b"}")?;
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        Some((text(key), text(&value)))
    });
    settings.collect()
}

/// `$$` and `%%` stand for one of them.
fn unfolded(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len());
    let mut bytes = value.iter().peekable();
    while let Some(byte) = bytes.next() {
        out.push(*byte);
        if matches!(byte, b'$' | b'%') && bytes.peek() == Some(&byte) {
            bytes.next();
        }
    }
    out
}

impl Reader<'_> {
    pub(super) fn udev(&mut self, how: How) {
        for (path, bytes) in self.first_texts(RULES, ".rules") {
            self.rules_of_udev(&path, &bytes, how);
        }
    }

    pub(super) fn rules_of_udev(&mut self, path: &[u8], bytes: &[u8], how: How) {
        let text = without_line_ends(bytes);
        let mut commands = 0;
        for (key, value) in plain_lines(&text).flat_map(parts) {
            match key {
                b"RUN" | b"RUN{program}" | b"PROGRAM" | b"PROGRAM{program}"
                | b"IMPORT{program}" | b"ENV{REMOVE_CMD}" => {
                    let mut words = words(&unfolded(&value));
                    if let Some(first) = words.first_mut() {
                        // By its name alone it is one of udev's own.
                        let own = [&b"/usr/lib/udev"[..], b"/lib/udev"]
                            .iter()
                            .map(|place| join(place, first))
                            .find(|path| self.tree.stat(path).is_some());
                        if let Some(own) = own.filter(|_| !first.contains(&b'/')) {
                            *first = own;
                        }
                        self.words(path, words, commands, how);
                        commands += 1;
                    }
                }
                b"ENV{SYSTEMD_WANTS}" => {
                    for unit in words(&value) {
                        self.ask(unit, how);
                    }
                }
                _ => {}
            }
        }
    }

    /// `sd[a-z]* root:disk 660 */etc/mdev/usb.sh`: what stands behind `@`, `$`
    /// or `*` is for a shell.
    pub(super) fn mdev(&mut self, how: How) {
        for (path, bytes) in self.texts(&["/etc/mdev.conf"]) {
            for line in plain_lines(&bytes) {
                let mut at = 0;
                for (index, word) in line.split(u8::is_ascii_whitespace).enumerate() {
                    if index > 1 && matches!(word.first(), Some(b'@' | b'$' | b'*')) {
                        self.line(
                            &path,
                            &line[at + 1..],
                            how,
                            &mut Variables::at_the_root(),
                            0,
                        );
                        break;
                    }
                    at += word.len() + 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::shown;

    #[test]
    fn a_rule_falls_into_keys_and_values() {
        let all = |line: &str| -> Vec<String> {
            let parts = parts(line.as_bytes()).into_iter();
            parts
                .map(|(key, value)| format!("{} {}", shown(key), shown(&value)))
                .collect()
        };
        assert_eq!(
            all(r#"ACTION=="add", SUBSYSTEM!="net",RUN{program}+="/bin/a \"b\" c" , ENV{X}:=e"y""#),
            [
                "ACTION add",
                "SUBSYSTEM net",
                "RUN{program} /bin/a \"b\" c",
                "ENV{X} y"
            ]
        );
        assert_eq!(all("LABEL=\"open"), ["LABEL open"]);
        assert_eq!(all("no value"), [""; 0]);
        assert_eq!(unfolded(b"$$1 %%k %k $$"), b"$1 %k %k $");
    }
}
