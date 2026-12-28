//! What the kernel is told when it starts: the line a boot loader hands to it,
//! and what is built into it.
//!
//! Every boot loader has a menu, and starts one line of it when nobody chooses
//! another one. Which one that is stands on the disk, or it does not: then
//! [`KernelLine::sure`] says so, and what depends on it has no answer. What
//! somebody may have told the firmware itself is on no disk.

mod built_in;
mod grub;
mod image;
mod loaders;
mod script;

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use crate::text::{fits, shown};
use crate::tree::{join, tell, Tree};

/// Where the partitions are that a boot loader reads. The last one is for a
/// boot partition that is looked at by itself.
const PLACES: &[&str] = &["/boot", "/efi", "/boot/efi", "/boot/firmware", ""];

const FILE_MAX: u64 = 16 * 1024 * 1024;
/// No menu is longer.
const ENTRIES_MAX: usize = 1000;

/// What a boot loader tells the kernel by one of its entries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KernelLine {
    /// Whose file that is: `grub`, `systemd-boot`, `extlinux` and so on.
    pub loader: String,
    /// The file that says so.
    pub by: String,
    /// How the entry is called; empty when it has no name.
    pub entry: String,
    /// The kernel it starts, as the file writes it; empty when it does not say.
    pub kernel: String,
    /// The words in their order, without quotes. What is built into the kernel
    /// is among them, where the kernel puts it. What a boot loader adds of its
    /// own is not: GRUB puts `BOOT_IMAGE=` in front.
    pub words: Vec<String>,
    /// `root=`: `UUID=…`, `PARTUUID=…`, `LABEL=…` or a device. The last one
    /// counts. Without it the one that `roothash=` is about.
    pub root: Option<String>,
    /// `rootflags=`: with which options it is mounted, `subvol=` among them.
    pub root_flags: Option<String>,
    /// Its boot loader starts this entry when nobody chooses another one, or it
    /// may be this one.
    pub default: bool,
    /// This is the one, and no other boot loader on the disk would start
    /// another one that is told something else.
    pub sure: bool,
}

/// A word, and the file it stands in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Told {
    text: String,
    by: String,
}

#[derive(Debug, Clone, Default)]
struct Line {
    loader: &'static str,
    by: String,
    entry: String,
    kernel: String,
    told: Vec<Told>,
    default: bool,
    sure: bool,
    /// It is not known whether it comes to this, or what else is told.
    doubt: bool,
    /// The device tree it hands over.
    tree: Option<String>,
    /// The files of the initial memory disk it hands over, and the file that
    /// says so where that is another one than its own.
    memory: Vec<String>,
    memory_by: Option<String>,
    /// The partitions its boot loader looks for before.
    searches: Vec<String>,
}

impl Line {
    fn new(
        loader: &'static str,
        by: &str,
        entry: &str,
        kernel: &str,
        words: Vec<String>,
        default: bool,
    ) -> Line {
        Line {
            loader,
            by: by.to_string(),
            entry: entry.to_string(),
            kernel: kernel.to_string(),
            told: told_by(by, words),
            default,
            ..Line::default()
        }
    }

    /// As others see it.
    fn told(&self) -> KernelLine {
        let words = self.told.iter().map(|told| told.text.clone());
        let words: Vec<String> = words.collect();
        let last = |key: &str| {
            let mut values = words.iter().rev().filter_map(|word| word.strip_prefix(key));
            values.next().map(str::to_string)
        };
        // One that is sure by its hash is known by that.
        let root = last("root=").filter(|root| root != "/dev/mapper/root");
        let kept = || {
            let hash = last("roothash=")?;
            last("systemd.verity_root_data=").or_else(|| partition_of(&hash))
        };
        KernelLine {
            loader: self.loader.to_string(),
            by: self.by.clone(),
            entry: self.entry.clone(),
            kernel: self.kernel.clone(),
            root: root.or_else(kept).or_else(|| last("root=")),
            root_flags: last("rootflags="),
            default: self.default,
            sure: self.sure,
            words,
        }
    }
}

/// How systemd reads the value of a word that can say yes or no.
pub(crate) fn is_no(value: &str) -> bool {
    const NO: &[&str] = &["0", "no", "n", "false", "f", "off"];
    NO.iter().any(|no| value.eq_ignore_ascii_case(no))
}

fn told_by(by: &str, words: Vec<String>) -> Vec<Told> {
    let one = |text| Told {
        text,
        by: by.to_string(),
    };
    words.into_iter().map(one).collect()
}

/// One word the kernel is told by the entry that is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Word {
    pub text: String,
    pub by: String,
    /// It is told so by every entry that may be the one.
    pub sure: bool,
    /// It stands behind `--`: the kernel only hands it on to the first program.
    pub handed_on: bool,
}

/// A setting of the running kernel that is given on its line.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct Sysctl {
    /// With dots: `net.ipv4.ip_forward`.
    pub name: String,
    pub value: String,
    pub by: String,
    pub sure: bool,
}

#[derive(Debug, Default)]
pub(crate) struct KernelLines {
    lines: Vec<Line>,
    /// The partitions a boot loader looks for whatever it starts, as an fstab
    /// writes them, each with the file that says so.
    searches: Vec<(String, String)>,
    /// What of all this was not read, and why: it may start anything.
    pub unseen: Vec<String>,
    /// What a report says besides, and what starts nothing that is not seen.
    said: Vec<String>,
}

/// The words of a line as the kernel takes it apart: at spaces outside of
/// double quotes.
fn words(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    let (mut word, mut quoted): (Option<String>, bool) = (None, false);
    for letter in line.chars() {
        match letter {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            letter if letter.is_whitespace() && !quoted => found.extend(word.take()),
            letter => word.get_or_insert_default().push(letter),
        }
    }
    found.extend(word);
    found
}

/// Which of two versions is the later one, as the Boot Loader Specification and
/// systemd sort them: `systemd-analyze(1)`, `compare-versions`. Numbers count as
/// numbers. What stands before a part decides first: `~` makes it older than
/// nothing at all, and then come `-`, `^`, `.` and a part with no sign.
pub(crate) fn versions(one: &str, other: &str) -> Ordering {
    let (mut one, mut other) = (one, other);
    let sign = |c: char| c.is_ascii_alphanumeric() || "~-^.".contains(c);
    // How many letters at the beginning are of one kind.
    let run = |text: &str, kind: fn(&char) -> bool| text.chars().take_while(kind).count();
    loop {
        one = one.trim_start_matches(|c| !sign(c));
        other = other.trim_start_matches(|c| !sign(c));
        for mark in ["~", "", "-", "^", "."] {
            if mark.is_empty() {
                if one.is_empty() || other.is_empty() {
                    return other.is_empty().cmp(&one.is_empty());
                }
                continue;
            }
            match (one.strip_prefix(mark), other.strip_prefix(mark)) {
                (Some(rest), Some(its)) => (one, other) = (rest, its),
                (Some(_), None) => return Ordering::Less,
                (None, Some(_)) => return Ordering::Greater,
                (None, None) => {}
            }
        }
        let digits = [one, other].map(|text| run(text, char::is_ascii_digit));
        let order = if digits == [0, 0] {
            let letters = [one, other].map(|text| run(text, char::is_ascii_alphabetic));
            let parts = (&one[..letters[0]], &other[..letters[1]]);
            (one, other) = (&one[letters[0]..], &other[letters[1]..]);
            parts.0.cmp(parts.1)
        } else {
            let parts = (&one[..digits[0]], &other[..digits[1]]);
            (one, other) = (&one[digits[0]..], &other[digits[1]..]);
            let there = (!parts.0.is_empty()).cmp(&!parts.1.is_empty());
            let (a, b) = (
                parts.0.trim_start_matches('0'),
                parts.1.trim_start_matches('0'),
            );
            there.then(a.len().cmp(&b.len())).then_with(|| a.cmp(b))
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

/// `PARTUUID=…` out of the first 128 bits of a hash:
/// `systemd-veritysetup-generator(8)`.
fn partition_of(hash: &str) -> Option<String> {
    let digits = hash.get(..32)?;
    if hash.len() < 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let part = |from: usize, to: usize| digits[from..to].to_ascii_lowercase();
    let parts = [
        part(0, 8),
        part(8, 12),
        part(12, 16),
        part(16, 20),
        part(20, 32),
    ];
    Some(format!("PARTUUID={}", parts.join("-")))
}

/// `key value`, `key: value` or `key=value`, the key in small letters.
fn pair(line: &str) -> Option<(String, &str)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line.find([' ', '\t', '=', ':']).unwrap_or(line.len());
    let value = line[end..].trim_start();
    let value = value.strip_prefix(['=', ':']).unwrap_or(value);
    Some((line[..end].to_ascii_lowercase(), value.trim()))
}

struct Reader<'a> {
    tree: &'a Tree,
    lines: Vec<Line>,
    searches: Vec<(String, String)>,
    unseen: Vec<String>,
    said: Vec<String>,
    /// Files that were read already: a partition can be seen in two places.
    seen: BTreeSet<Vec<u8>>,
}

impl KernelLines {
    pub fn read(tree: &Tree) -> KernelLines {
        let mut reader = Reader {
            tree,
            lines: Vec::new(),
            searches: Vec::new(),
            unseen: Vec::new(),
            said: Vec::new(),
            seen: BTreeSet::new(),
        };
        let mut specified = reader.specified();
        let menus = reader.grub(&mut specified);
        reader.of_the_specification(specified, &menus);
        reader.syslinux();
        reader.limine();
        reader.one_line_in_a_file();
        reader.u_boot();
        reader.older_ones();
        reader.not_read();
        reader.device_trees();
        if !reader.lines.iter().any(|line| line.default) {
            // What the next kernel that is put in place will be told.
            for path in ["/etc/kernel/cmdline", "/usr/lib/kernel/cmdline"] {
                if let Some(text) = reader.text(path.as_bytes()) {
                    let mut line = Line::new("kernel-install", path, "", "", words(&text), true);
                    line.doubt = true;
                    reader.lines.push(line);
                    break;
                }
            }
        }
        reader.built_in();
        KernelLines {
            searches: reader.searches,
            said: reader.said,
            ..KernelLines::settled(reader.lines, reader.unseen)
        }
    }

    /// Those on a partition beside the system, which its boot loader reads and
    /// the system never mounts. `named` stands in front of every file:
    /// `partition 1: `. Entries that start `another` system are left out.
    pub fn beside(tree: &Tree, named: &str, another: impl Fn(&KernelLine) -> bool) -> KernelLines {
        let mut found = KernelLines::read(tree);
        found.lines.retain(|line| !another(&line.told()));
        for line in &mut found.lines {
            line.by.insert_str(0, named);
            for told in &mut line.told {
                told.by.insert_str(0, named);
            }
        }
        for why in found.unseen.iter_mut().chain(&mut found.said) {
            why.insert_str(0, named);
        }
        for (_, by) in &mut found.searches {
            by.insert_str(0, named);
        }
        found
    }

    /// Of several places as if they were one.
    pub fn together<'a>(all: impl Iterator<Item = &'a KernelLines>) -> KernelLines {
        let (mut lines, mut unseen, mut searches) = (Vec::new(), Vec::new(), Vec::new());
        let mut said = Vec::new();
        for one in all {
            lines.extend(one.lines.iter().cloned());
            unseen.extend(one.unseen.iter().cloned());
            searches.extend(one.searches.iter().cloned());
            said.extend(one.said.iter().cloned());
        }
        KernelLines {
            searches,
            said,
            ..KernelLines::settled(lines, unseen)
        }
    }

    /// With which of the lines is certain, now that all are there.
    fn settled(mut lines: Vec<Line>, mut unseen: Vec<String>) -> KernelLines {
        /// A kernel takes some thousand letters, and leaves out the rest.
        const WORDS_MAX: usize = 4096;
        for line in lines.iter_mut().filter(|line| line.told.len() > WORDS_MAX) {
            line.told.truncate(WORDS_MAX);
            let says = "has more words for the kernel than any takes, and the rest was not read";
            tell(&mut unseen, format!("`{}` {says}", line.by));
        }
        // Entries that say the same are as good as one.
        let texts = |line: &Line| -> Vec<String> {
            let told = line.told.iter();
            told.map(|told| told.text.clone()).collect()
        };
        let defaults = lines.iter().filter(|line| line.default);
        let defaults: BTreeSet<Vec<String>> = defaults.map(texts).collect();
        for line in &mut lines {
            line.sure = line.default && defaults.len() == 1 && !line.doubt;
        }
        lines.sort_by_key(|line| !line.default);
        for line in lines.iter().filter(|line| line.default) {
            if line.told.iter().any(|told| told.text == "bootconfig") {
                let says = format!(
                    "`{}` makes the kernel take more settings from the end of the initial memory \
                     disk, and these were not read",
                    line.by
                );
                tell(&mut unseen, says);
            }
        }
        KernelLines {
            lines,
            unseen,
            searches: Vec::new(),
            said: Vec::new(),
        }
    }

    /// The partitions a boot loader looks for before the kernel is started, as an
    /// fstab writes them, each with the file that says so, and whether it does so
    /// whatever is started. What only some of the entries look for that may be
    /// started, or only one of two loaders, may never be looked for.
    pub fn searches(&self) -> BTreeMap<(String, String), bool> {
        let defaults = || self.lines.iter().filter(|line| line.default);
        let by_each = |wanted: &String| {
            let mut all = defaults();
            all.all(|line| !line.doubt && line.searches.contains(wanted))
        };
        let of_the_entries = defaults().flat_map(|line| {
            let searches = line.searches.iter();
            searches.map(|wanted| ((wanted.clone(), line.by.clone()), by_each(wanted)))
        });
        let before_any = self.searches.iter().map(|one| (one.clone(), true));
        of_the_entries.chain(before_any).collect()
    }

    /// The files the kernel gets as its initial memory disk, which has a first
    /// program of its own, each with the file that says so. `initrd=` is how a
    /// kernel that the firmware starts is told.
    pub fn memory_disks(&self) -> BTreeSet<(String, String)> {
        let mut found = BTreeSet::new();
        for line in self.lines.iter().filter(|line| line.default) {
            let by = line.memory_by.as_ref().unwrap_or(&line.by);
            let own = line.memory.iter().map(|file| (file.as_str(), by));
            let told = line.told.iter();
            let told = told.filter_map(|told| Some((told.text.strip_prefix("initrd=")?, &told.by)));
            for (files, by) in own.chain(told) {
                let files = files.split(',').filter(|file| !file.is_empty());
                found.extend(files.map(|file| (file.replace('\\', "/"), by.clone())));
            }
        }
        found
    }

    /// For whoever has to find the root the kernel will take: the entries that
    /// are started when nobody chooses, then the others.
    pub fn told(&self) -> Vec<KernelLine> {
        self.lines.iter().map(Line::told).collect()
    }

    /// The entries that may be started when nobody chooses another one, each
    /// with whether it is known what it tells the kernel.
    pub(crate) fn possible(&self) -> Vec<(KernelLine, bool)> {
        let defaults = self.lines.iter().filter(|line| line.default);
        defaults.map(|line| (line.told(), !line.doubt)).collect()
    }

    /// The kernels of the entries, where they are named by their place.
    pub fn kernels(&self) -> Vec<String> {
        let kernels = self.lines.iter().map(|line| line.kernel.clone());
        let plain = |path: &String| path.starts_with('/') && !path.contains(['*', '?', '[', '\\']);
        kernels.filter(plain).collect()
    }

    /// The words of the entry that is started when nobody chooses another one;
    /// of several that may be it all their words.
    pub fn words(&self) -> Vec<Word> {
        let defaults: Vec<&Line> = self.lines.iter().filter(|line| line.default).collect();
        fn texts<'l>(line: &&'l Line) -> BTreeSet<&'l str> {
            let sure = line.told.iter().filter(|_| !line.doubt);
            sure.map(|told| &told.text[..]).collect()
        }
        let each: Vec<BTreeSet<&str>> = defaults.iter().map(texts).collect();
        let (mut found, mut there): (Vec<Word>, BTreeSet<&str>) = Default::default();
        for line in &defaults {
            let mut handed_on = false;
            for told in &line.told {
                if told.text == "--" {
                    handed_on = true;
                } else if there.insert(&told.text) || line.sure {
                    found.push(Word {
                        text: told.text.clone(),
                        by: told.by.clone(),
                        sure: each.iter().all(|line| line.contains(&told.text[..])),
                        handed_on,
                    });
                }
            }
            if line.sure {
                break;
            }
        }
        found
    }

    /// The last value a key is given, which is the one that counts.
    pub fn last(&self, key: &str) -> Option<Word> {
        let words = self.words().into_iter().rev();
        let mut own = words.filter(|word| !word.handed_on).filter_map(|word| {
            let value = word.text.strip_prefix(key)?.strip_prefix('=')?.to_string();
            Some(Word {
                text: value,
                ..word
            })
        });
        own.next()
    }

    /// Whether a word that can say yes or no surely says no: `fstab=no`.
    pub fn says_no(&self, key: &str) -> bool {
        let word = self.last(key).filter(|word| word.sure);
        word.is_some_and(|word| is_no(&word.text))
    }

    /// The partition whose content is sure by a hash on this line: the one that
    /// is named, or that has the first half of the hash for its number.
    pub fn kept_by_its_hash(&self, hash: &str, data: &str) -> Option<Word> {
        let hash = self.last(hash)?;
        let named = self
            .last(data)
            .filter(|word| word.text.contains(['/', '=']));
        named.or_else(|| {
            Some(Word {
                text: partition_of(&hash.text)?,
                ..hash
            })
        })
    }

    /// Settings of the running kernel: `sysctl.kernel.panic=10`. A slash parts
    /// the names as well as a dot does.
    pub fn sysctl(&self) -> Vec<Sysctl> {
        let words = self.words().into_iter().filter(|word| !word.handed_on);
        let settings = words.filter_map(|word| {
            let setting = word.text.strip_prefix("sysctl")?.strip_prefix(['.', '/'])?;
            let (name, value) = setting.split_once('=')?;
            Some(Sysctl {
                name: name.replace('/', "."),
                value: value.to_string(),
                by: word.by.clone(),
                sure: word.sure,
            })
        });
        settings.collect()
    }

    /// The words that the kernel is told, when it is known which these are.
    pub fn words_for_sure(&self) -> Option<Vec<String>> {
        let words = self.words();
        let known = self.nothing_is_known().is_none() && words.iter().all(|word| word.sure);
        known.then(|| words.into_iter().map(|word| word.text).collect())
    }

    /// Why nobody can say what the kernel is told, when that is so.
    pub fn nothing_is_known(&self) -> Option<&'static str> {
        let known = self.lines.iter().any(|line| line.default);
        (!known).then_some(
            "what the kernel is told when it starts is not on the disk: no boot loader that is \
             known here has a line for it",
        )
    }

    /// What a report has to say about all this.
    pub fn limits(&self) -> Vec<String> {
        let nothing = self.nothing_is_known().map(str::to_string);
        nothing
            .into_iter()
            .chain(self.unseen.iter().chain(&self.said).cloned())
            .collect()
    }
}

/// The file a boot loader names: `($root)/vmlinuz`, `boot():/vmlinuz`,
/// `../vmlinuz`, and always from the root of the partition it reads.
fn named(tree: &Tree, file: &str) -> Option<Vec<u8>> {
    let path = file.rsplit([')', ':']).next().unwrap_or_default();
    let path = path.trim_start_matches("..").trim_start_matches('/');
    let there = |place: &&str| {
        let path = format!("{place}/{path}").into_bytes();
        let stat = tree.stat(&path);
        stat.is_some_and(|(_, meta)| meta.is_file()).then_some(path)
    };
    (!path.is_empty()).then(|| PLACES.iter().find_map(there))?
}

impl Reader<'_> {
    /// A file that was not read before, as text.
    fn text(&mut self, path: &[u8]) -> Option<String> {
        let real = self.tree.resolve(path).ok()?;
        if !self.tree.entry(&real).ok()?.is_file() || self.seen.contains(&real) {
            return None;
        }
        let bytes = self.tree.says(path, FILE_MAX, &mut self.unseen)?;
        self.seen.insert(real);
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The files that fit one of these patterns in one of the places. The
    /// partitions of the firmware make no difference between `EFI` and `efi`,
    /// and so nobody does who writes there.
    fn files(&mut self, patterns: &[&str]) -> Vec<Vec<u8>> {
        /// No boot partition has more, and none of these patterns needs more.
        const MOST: usize = 10_000;
        let mut found: Vec<Vec<u8>> = Vec::new();
        for place in PLACES {
            for pattern in patterns {
                let mut here = vec![place.as_bytes().to_vec()];
                for part in pattern.split('/') {
                    let part = part.to_ascii_lowercase();
                    let mut next = Vec::new();
                    for directory in &here {
                        for name in self.tree.list(&join(directory, b"")) {
                            if fits(part.as_bytes(), &name.to_ascii_lowercase()) {
                                next.push(join(directory, &name));
                            }
                        }
                    }
                    if next.len() > MOST {
                        let says = format!("`{place}/{pattern}`: more files than are read");
                        tell(&mut self.unseen, says);
                        next.truncate(MOST);
                    }
                    here = next;
                }
                here.retain(|path| {
                    let stat = self.tree.stat(path);
                    stat.is_some_and(|(_, meta)| meta.is_file()) && !found.contains(path)
                });
                found.append(&mut here);
            }
        }
        found
    }

    fn named(&self, file: &str) -> Option<Vec<u8>> {
        named(self.tree, file)
    }

    /// Boot loaders whose files are known and not read here.
    fn not_read(&mut self) {
        let mut found = self.files(&[
            "startup.nsh",
            "elilo.conf",
            "EFI/*/elilo.conf",
            "EFI/refind/refind.conf",
        ]);
        for path in ["/etc/lilo.conf", "/etc/zipl.conf", "/etc/yaboot.conf"] {
            let there = self.tree.stat(path.as_bytes());
            found.extend(there.map(|_| path.as_bytes().to_vec()));
        }
        for path in found {
            let path = shown(&path);
            let says = format!("the settings of a boot loader in `{path}` were not read");
            tell(&mut self.unseen, says);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
