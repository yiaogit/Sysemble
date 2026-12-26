//! The smaller boot loaders, and those of small boards.

use std::collections::BTreeSet;

use super::script::{Script, Start};
use super::{image, pair, told_by, words, Line, Reader, ENTRIES_MAX, FILE_MAX};
use crate::text::shown;
use crate::tree::{join, name, split, tell};

/// Files with values for variables of U-Boot.
const VARIABLES: &[&str] = &["uEnv.txt", "armbianEnv.txt", "orangepiEnv.txt"];
/// Those among the variables that are, or go into, what the kernel is told.
const TOLD: &[&str] = &[
    "bootargs",
    "cmdline",
    "optargs",
    "extraargs",
    "extraboardargs",
];

/// One label of a menu.
#[derive(Default)]
struct Label {
    name: String,
    title: String,
    kernel: String,
    words: Option<String>,
    tree: Option<String>,
    memory: Vec<String>,
    default: bool,
}

impl Label {
    /// Another program, or the start from another disk, is no kernel.
    fn is_linux(&self) -> bool {
        !self.kernel.is_empty() && !self.kernel.to_ascii_lowercase().ends_with(".c32")
    }
}

#[derive(Default)]
struct Labels {
    all: Vec<Label>,
    /// What stands before the first label is for those without their own.
    words: String,
    default: Option<String>,
    timeout: Option<String>,
}

impl Reader<'_> {
    /// SYSLINUX with its relatives, and U-Boot, which reads the same files.
    pub(super) fn syslinux(&mut self) {
        let files = self.files(&[
            "extlinux/extlinux.conf",
            "extlinux.conf",
            "syslinux/extlinux.conf",
            "syslinux/syslinux.cfg",
            "syslinux.cfg",
            "isolinux/isolinux.cfg",
            "isolinux.cfg",
            "EFI/syslinux/syslinux.cfg",
        ]);
        for path in files {
            let Some(text) = self.text(&path) else {
                continue;
            };
            let mut labels = Labels::default();
            self.labels(&path, &text, &mut labels, 0);
            let by = shown(&path);
            let Labels {
                all,
                words: common,
                default,
                timeout,
            } = labels;
            // What is started when the time is up, else the one marked as such,
            // else the one that is named, else the first.
            let named = |wanted: &str| {
                let label = wanted.split_whitespace().next().unwrap_or_default();
                let mut own = all.iter();
                own.position(|one| !label.is_empty() && one.name.eq_ignore_ascii_case(label))
            };
            let chosen = timeout
                .as_deref()
                .and_then(named)
                .or_else(|| all.iter().position(|one| one.default))
                .or_else(|| default.as_deref().and_then(named));
            let direct = default.filter(|_| chosen.is_none());
            if let Some((kernel, told)) = direct.as_deref().and_then(|line| line.split_once(' ')) {
                // A kernel with its words instead of a label.
                if !kernel.to_ascii_lowercase().ends_with(".c32") && all.is_empty() {
                    self.lines
                        .push(Line::new("extlinux", &by, "", kernel, words(told), true));
                }
            }
            let first = all.iter().position(Label::is_linux);
            for (index, one) in all.iter().enumerate().take(ENTRIES_MAX) {
                if !one.is_linux() {
                    continue;
                }
                let title = if one.title.is_empty() {
                    &one.name
                } else {
                    &one.title
                };
                let told = match one.words.as_deref() {
                    Some("-") => "",
                    Some(own) => own,
                    None => &common,
                };
                let default = chosen.or(first) == Some(index);
                let mut line = Line::new("extlinux", &by, title, &one.kernel, words(told), default);
                line.tree.clone_from(&one.tree);
                line.memory.clone_from(&one.memory);
                self.lines.push(line);
            }
        }
    }

    fn labels(&mut self, path: &[u8], text: &str, labels: &mut Labels, deep: usize) {
        for line in text.lines() {
            let Some((mut key, mut value)) = pair(line) else {
                continue;
            };
            if key == "menu" {
                let (own, rest) = value.split_once(char::is_whitespace).unwrap_or((value, ""));
                key = format!("menu {}", own.to_ascii_lowercase());
                value = rest.trim();
            }
            if key.ends_with("include") {
                let (directory, _) = split(path);
                let file = value.split_whitespace().next().unwrap_or_default();
                let file = match file.strip_prefix('/') {
                    Some(_) => file.as_bytes().to_vec(),
                    None => join(directory, file.as_bytes()),
                };
                if deep > 8 {
                    let path = shown(path);
                    tell(
                        &mut self.unseen,
                        format!("`{path}` has more in it than is read"),
                    );
                } else if let Some(text) = self.text(&file) {
                    self.labels(&file, &text, labels, deep + 1);
                }
                continue;
            }
            match (key.as_str(), labels.all.last_mut()) {
                ("default", _) => labels.default = Some(value.to_string()),
                ("ontimeout", _) => labels.timeout = Some(value.to_string()),
                ("label", _) => labels.all.push(Label {
                    name: value.to_string(),
                    ..Label::default()
                }),
                ("append", None) => labels.words = value.to_string(),
                (_, None) => {}
                ("append", Some(label)) => label.words = Some(value.to_string()),
                ("kernel" | "linux", Some(label)) => {
                    // Words may stand behind it.
                    let (kernel, own) =
                        value.split_once(char::is_whitespace).unwrap_or((value, ""));
                    label.kernel = kernel.to_string();
                    if !own.trim().is_empty() {
                        label.words = Some(own.trim().to_string());
                    }
                }
                ("fdt" | "devicetree", Some(label)) => label.tree = Some(value.to_string()),
                ("initrd", Some(label)) => label.memory.push(value.to_string()),
                ("menu label", Some(label)) => label.title = value.replace('^', ""),
                ("menu default", Some(label)) => label.default = true,
                _ => {}
            }
        }
    }

    pub(super) fn limine(&mut self) {
        let files = self.files(&[
            "limine.conf",
            "limine/limine.conf",
            "EFI/limine/limine.conf",
            "EFI/BOOT/limine.conf",
            "limine.cfg",
            "limine/limine.cfg",
            "EFI/BOOT/limine.cfg",
        ]);
        for path in files {
            let Some(text) = self.text(&path) else {
                continue;
            };
            // The older form of the file has another sign for an entry.
            let old = path.to_ascii_lowercase().ends_with(b".cfg");
            let sign = if old { ':' } else { '/' };
            let (mut wanted, mut deepest) = (None, 0);
            let mut all: Vec<(String, Line)> = Vec::new();
            for line in text.lines().map(str::trim) {
                if line.starts_with(sign) {
                    let title = line.trim_start_matches(sign);
                    deepest = deepest.max(line.len() - title.len());
                    let title = title.trim_start_matches('+').trim();
                    if all.len() < ENTRIES_MAX {
                        let line = Line::new("limine", &shown(&path), title, "", Vec::new(), false);
                        all.push((String::new(), line));
                    }
                    continue;
                }
                let Some((key, value)) = pair(line) else {
                    continue;
                };
                match (key.as_str(), all.last_mut()) {
                    ("default_entry", None) => wanted = value.parse::<usize>().ok(),
                    ("protocol", Some((protocol, _))) => *protocol = value.to_ascii_lowercase(),
                    ("path" | "kernel_path" | "image_path", Some((_, one))) => {
                        one.kernel = value.to_string()
                    }
                    ("cmdline" | "kernel_cmdline", Some((_, one))) => {
                        one.told = told_by(&one.by, words(value));
                    }
                    ("dtb_path", Some((_, one))) => one.tree = Some(value.to_string()),
                    ("module_path", Some((_, one))) => one.memory.push(value.to_string()),
                    _ => {}
                }
            }
            // They count from one. In a menu with others below it only those
            // that can be seen are counted: which these are is not looked at.
            let wanted = wanted.unwrap_or(1);
            for (index, (protocol, mut line)) in all.into_iter().enumerate() {
                line.default = index + 1 == wanted || deepest > 1;
                // The kernel can also be a program for the firmware, with the
                // words given here or in it.
                if protocol != "linux" && line.told.is_empty() {
                    let kernel = self
                        .named(&line.kernel)
                        .filter(|_| protocol.starts_with("efi"));
                    let told = kernel.and_then(|kernel| self.section(&kernel, ".cmdline"));
                    line.told = told_by(&line.kernel, words(&told.unwrap_or_default()));
                }
                if protocol == "linux" || !line.told.is_empty() {
                    self.lines.push(line);
                }
            }
        }
    }

    /// Files with nothing in them but what a kernel is told: `cmdline.txt` for
    /// the firmware of a small board, and `refind_linux.conf`.
    pub(super) fn one_line_in_a_file(&mut self) {
        let files = self.files(&["config.txt", "cmdline.txt"]);
        let directories: BTreeSet<&[u8]> = files.iter().map(|path| split(path).0).collect();
        for directory in directories {
            let settings = self
                .text(&join(directory, b"config.txt"))
                .unwrap_or_default();
            // What stands under a heading counts for some boards only.
            let (mut for_all, mut files) = (true, vec!["cmdline.txt".to_string()]);
            let (mut prefixes, mut memory) = (vec![String::new()], Vec::new());
            for line in settings.lines().map(str::trim) {
                if line.starts_with('[') {
                    for_all = line.eq_ignore_ascii_case("[all]");
                }
                let (key, value) = pair(line).unwrap_or_default();
                let all = match key.as_str() {
                    "cmdline" => &mut files,
                    "os_prefix" => &mut prefixes,
                    "initramfs" | "ramfsfile" => {
                        memory.extend(value.split_whitespace().next().map(str::to_string));
                        continue;
                    }
                    // The one that lies beside the kernel.
                    "auto_initramfs" if value == "1" => {
                        let names = self.tree.list(directory).into_iter();
                        let names = names.map(|name| shown(&name));
                        memory.extend(names.filter(|name| name.starts_with("initramfs")));
                        continue;
                    }
                    _ => continue,
                };
                if for_all {
                    all.clear();
                }
                all.push(value.to_string());
            }
            for file in &files {
                // Without a system in the directory the prefix does not count.
                let there = |prefix: &&String| {
                    let path = join(directory, format!("{prefix}{file}").as_bytes());
                    self.tree.stat(&path).is_some()
                };
                let mut own: Vec<&String> = prefixes.iter().filter(there).collect();
                let none = String::new();
                if own.is_empty() {
                    own.push(&none);
                }
                for prefix in own {
                    let path = join(directory, format!("{prefix}{file}").as_bytes());
                    let Some(text) = self.text(&path) else {
                        continue;
                    };
                    let told = words(text.lines().next().unwrap_or_default());
                    let mut line = Line::new("firmware", &shown(&path), "", "", told, true);
                    line.memory.clone_from(&memory);
                    self.lines.push(line);
                }
            }
        }
        for path in self.files(&["refind_linux.conf"]) {
            let text = self.text(&path).unwrap_or_default();
            let mut first = true;
            for line in text
                .lines()
                .filter(|line| !line.trim_start().starts_with('#'))
            {
                let mut parts = line.split('"').skip(1).step_by(2);
                if let (Some(title), Some(told)) = (parts.next(), parts.next()) {
                    let by = shown(&path);
                    self.lines
                        .push(Line::new("refind", &by, title, "", words(told), first));
                    first = false;
                }
            }
        }
    }

    pub(super) fn u_boot(&mut self) {
        let scripts = self.files(&["boot.scr", "boot.scr.uimg"]);
        for path in &scripts {
            let by = shown(path);
            let Some(bytes) = self.tree.says(path, FILE_MAX, &mut self.unseen) else {
                continue;
            };
            let Some(text) = image::wrapped_script(&bytes) else {
                tell(
                    &mut self.unseen,
                    format!("`{by}` is not a script as it is read here"),
                );
                continue;
            };
            if let Some(start) = self.last_start(path, &text) {
                let mut line = Line::new("u-boot", &by, "", &start.kernel, start.words, true);
                line.doubt = start.perhaps;
                line.memory = start.memory;
                self.lines.push(line);
            }
        }
        if !scripts.is_empty() {
            return;
        }
        // The text the script is made of: nothing starts it as it is.
        for path in self.files(&["boot.cmd"]) {
            let text = self.text(&path).unwrap_or_default();
            if let Some(start) = self.last_start(&path, &text) {
                let mut line = Line::new(
                    "u-boot",
                    &shown(&path),
                    "",
                    &start.kernel,
                    start.words,
                    true,
                );
                line.doubt = true;
                line.memory = start.memory;
                self.lines.push(line);
            }
        }
        // Without a script it is the board that puts the line together out of
        // these and what it has of its own.
        for path in self.files(VARIABLES) {
            let text = self.text(&path).unwrap_or_default();
            let pairs = text.lines().filter_map(|line| line.trim().split_once('='));
            let own = pairs.filter(|(key, _)| TOLD.contains(key));
            let told: Vec<String> = own.flat_map(|(_, value)| words(value)).collect();
            if !told.is_empty() {
                let mut line = Line::new("u-boot", &shown(&path), "", "", told, true);
                line.doubt = true;
                self.lines.push(line);
            }
        }
    }

    /// The kernel a script of U-Boot comes to in the end.
    fn last_start(&mut self, path: &[u8], text: &str) -> Option<Start> {
        let tree = self.tree;
        let beside = |file: &str| -> Option<String> {
            let path = join(split(path).0, name(file.as_bytes()));
            let bytes = tree.says(&path, FILE_MAX, &mut Vec::new())?;
            Some(String::from_utf8_lossy(&bytes).into_owned())
        };
        let mut script = Script::new(Some(&beside));
        script.run(text);
        if !script.whole {
            let by = shown(path);
            tell(
                &mut self.unseen,
                format!("`{by}` has more in it than is read"),
            );
        }
        script.starts.pop()
    }

    /// The first GRUB, whose menu has another form.
    pub(super) fn older_ones(&mut self) {
        for path in self.files(&["grub/menu.lst", "grub/grub.conf"]) {
            let text = self.text(&path).unwrap_or_default();
            let by = shown(&path);
            let (mut wanted, mut all) = (Some(0), Vec::new());
            for (key, value) in text.lines().filter_map(pair) {
                match key.as_str() {
                    // `saved`: the number is in a file only it writes.
                    "default" if all.is_empty() => wanted = value.parse::<usize>().ok(),
                    "title" => all.push(Line::new("grub", &by, value, "", Vec::new(), false)),
                    "initrd" => {
                        if let Some(line) = all.last_mut() {
                            line.memory.push(value.to_string());
                        }
                    }
                    "kernel" => {
                        if let Some(line) = all.last_mut() {
                            let mut told = words(value).into_iter();
                            line.kernel = told.next().unwrap_or_default();
                            line.told = told_by(&by, told.collect());
                        }
                    }
                    _ => {}
                }
            }
            for (index, mut line) in all.into_iter().enumerate().take(ENTRIES_MAX) {
                line.default = wanted.is_none_or(|wanted| wanted == index);
                if !line.kernel.is_empty() {
                    self.lines.push(line);
                }
            }
        }
    }

    /// Where the boot loader says nothing, the device tree may.
    pub(super) fn device_trees(&mut self) {
        let told = |path: &[u8]| -> Option<Vec<String>> {
            let bytes = self.tree.says(path, FILE_MAX, &mut Vec::new())?;
            Some(words(&image::of_a_device_tree(&bytes)?))
        };
        let mut changed = Vec::new();
        for (index, line) in self.lines.iter().enumerate() {
            let Some(tree) = line.tree.as_deref().filter(|_| line.told.is_empty()) else {
                continue;
            };
            if let Some(path) = self.named(tree) {
                if let Some(told) = told(&path) {
                    changed.push((index, told_by(&shown(&path), told)));
                }
            }
        }
        for (index, told) in changed {
            self.lines[index].told = told;
        }
        if self.lines.iter().any(|line| line.default) {
            return;
        }
        for path in self.files(&["*.dtb"]) {
            let bytes = self.tree.says(&path, FILE_MAX, &mut Vec::new());
            let told = bytes.and_then(|bytes| image::of_a_device_tree(&bytes));
            if let Some(told) = told.filter(|told| !told.trim().is_empty()) {
                let mut line = Line::new("device tree", &shown(&path), "", "", words(&told), true);
                line.doubt = true;
                self.lines.push(line);
            }
        }
    }
}
