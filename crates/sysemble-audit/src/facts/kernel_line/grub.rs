//! The menu of GRUB, and the entries of the Boot Loader Specification, which
//! GRUB and systemd's boot loader both start.

use std::cell::RefCell;

use super::script::{Entry, Inside, Script, Start};
use super::{
    image, pair, told_by, versions, words, Line, Reader, Told, ENTRIES_MAX, FILE_MAX, PLACES,
};
use crate::text::{cut_name, fits, shown};
use crate::tree::{join, name, split, tell};

/// An entry of the specification, or a program for the firmware that is a whole
/// kernel with its line.
#[derive(Debug, Clone, Default)]
pub(super) struct Specified {
    id: String,
    title: String,
    sort_key: String,
    machine: String,
    version: String,
    options: String,
    line: Line,
    /// It was tried as often as it may be, and never came up.
    bad: bool,
}

#[derive(Default)]
pub(super) struct Menus {
    count: usize,
    /// One of them has the entries of the specification in it.
    entries: bool,
}

enum What {
    /// A kernel, by its number among those of the menu.
    Line(usize, Line),
    Menu(Vec<Item>),
    /// Another system.
    Else,
}

struct Item {
    title: String,
    id: String,
    what: What,
}

/// The menu of one script, with the entries of others in it.
struct Menu<'m> {
    script: &'m Script<'m>,
    by: String,
    specified: &'m [Specified],
    count: usize,
    /// The entries of the specification are among them.
    entries: bool,
}

fn started(by: &str, entry: &str, start: &Start, default: bool) -> Line {
    let mut line = Line::new(
        "grub",
        by,
        entry,
        &start.kernel,
        start.words.clone(),
        default,
    );
    line.tree.clone_from(&start.device_tree);
    line.memory.clone_from(&start.memory);
    line.searches.clone_from(&start.searches);
    line
}

impl Menu<'_> {
    fn next(&mut self) -> usize {
        self.count += 1;
        self.count - 1
    }

    fn items(&mut self, menu: &[Entry]) -> Vec<Item> {
        let mut items = Vec::new();
        for entry in menu {
            if self.count >= ENTRIES_MAX {
                break;
            }
            let what = match &entry.inside {
                Inside::Body(body) => match self.script.chosen(body) {
                    Some(start) => {
                        let line = started(&self.by, &entry.title, &start, false);
                        What::Line(self.next(), line)
                    }
                    None => What::Else,
                },
                Inside::Menu(inner) => What::Menu(self.items(inner)),
                Inside::Others => {
                    self.of_the_specification(&mut items);
                    continue;
                }
            };
            items.push(Item {
                title: entry.title.clone(),
                id: entry.id.clone(),
                what,
            });
        }
        items
    }

    fn of_the_specification(&mut self, items: &mut Vec<Item>) {
        self.entries = true;
        // GRUB goes by the names of the files alone.
        let mut all: Vec<&Specified> = self.specified.iter().collect();
        all.sort_by(|a, b| versions(&b.id, &a.id));
        for one in all {
            let mut line = one.line.clone();
            line.loader = "grub";
            let title = if one.title.is_empty() {
                &one.id
            } else {
                &one.title
            };
            line.entry.clone_from(title);
            // `$kernelopts` is a variable of GRUB's.
            let mut own = Script::new(None);
            own.variables.clone_from(&self.script.variables);
            own.run(&format!("linux /x {}", one.options));
            if let Some(start) = own.starts.pop().filter(|_| !one.options.is_empty()) {
                line.told = told_by(&line.by, start.words);
            }
            items.push(Item {
                title: one.title.clone(),
                id: one.id.clone(),
                what: What::Line(self.next(), line),
            });
        }
    }
}

/// The entry that is meant: by its number, its name or its title, or `1>0` for
/// one in a menu below another.
fn find<'i>(items: &'i [Item], wanted: &str) -> Option<&'i Item> {
    let one = |wanted: &str| {
        let number = wanted.trim().parse::<usize>().ok();
        number.and_then(|number| items.get(number)).or_else(|| {
            let mut all = items.iter();
            all.find(|item| !wanted.is_empty() && (item.id == wanted || item.title == wanted))
        })
    };
    if let Some(found) = one(wanted) {
        return Some(found);
    }
    let (first, rest) = wanted.split_once('>')?;
    match &one(first)?.what {
        What::Menu(inner) => find(inner, rest),
        _ => None,
    }
}

fn numbers(items: &[Item]) -> Vec<usize> {
    let each = |item: &Item| match &item.what {
        What::Line(index, _) => vec![*index],
        What::Menu(inner) => numbers(inner),
        What::Else => Vec::new(),
    };
    items.iter().flat_map(each).collect()
}

/// All kernels of a menu; those with these numbers are the ones that may be
/// started when nobody chooses.
fn lines(items: Vec<Item>, defaults: &[usize]) -> Vec<Line> {
    let mut found = Vec::new();
    for item in items {
        match item.what {
            What::Line(index, line) => found.push(Line {
                default: defaults.contains(&index),
                ..line
            }),
            What::Menu(inner) => found.extend(lines(inner, defaults)),
            What::Else => {}
        }
    }
    found
}

impl Reader<'_> {
    pub(super) fn grub(&mut self, specified: &mut [Specified]) -> Menus {
        let mut menus = Menus::default();
        for path in self.files(&["grub/grub.cfg", "grub2/grub.cfg", "EFI/*/grub.cfg"]) {
            let Some(text) = self.text(&path) else {
                continue;
            };
            let tree = self.tree;
            // Another entry may be named in what is there and cannot be read.
            let unread = RefCell::new(Vec::new());
            // What it reads lies beside it, whatever variable stands in front,
            // or where it says.
            let named = |file: &str| -> Vec<Vec<u8>> {
                let beside = Some(join(split(&path).0, name(file.as_bytes())));
                let is_there = |path: &Vec<u8>| tree.stat(path).is_some();
                let mut all: Vec<Vec<u8>> = beside.filter(is_there).into_iter().collect();
                all.extend(super::named(tree, file));
                all
            };
            let there = |file: &str| !named(file).is_empty();
            let beside = |file: &str| -> Option<String> {
                let mut places = named(file);
                if file.ends_with("grubenv") {
                    places.push(b"/boot/grub/grubenv".to_vec());
                    places.push(b"/boot/grub2/grubenv".to_vec());
                }
                let says = |path: &Vec<u8>| tree.says(path, FILE_MAX, &mut unread.borrow_mut());
                let bytes = places
                    .iter()
                    .find_map(says)
                    .filter(|bytes| !bytes.is_empty())?;
                Some(String::from_utf8_lossy(&bytes).into_owned())
            };
            let mut script = Script::new(Some(&beside));
            script.there = Some(&there);
            script.run(&text);
            let by = shown(&path);
            let searches = script.searches.iter();
            self.searches
                .extend(searches.map(|wanted| (wanted.clone(), by.clone())));
            if !script.whole {
                tell(
                    &mut self.unseen,
                    format!("`{by}` has more in it than is read"),
                );
            }
            for file in &script.missing {
                let file = cut_name(file.clone());
                let says = format!("`{by}` goes by `{file}`, and that is not seen on this disk");
                tell(&mut self.unseen, says);
            }
            let mut menu = Menu {
                script: &script,
                by: by.clone(),
                specified,
                count: 0,
                entries: false,
            };
            let items = menu.items(&script.menu);
            menus.entries |= menu.entries;
            if items.is_empty() {
                // One without a menu, or one that only leads to the real one.
                if let Some(start) = script.starts.last() {
                    self.lines.push(started(&by, "", start, true));
                    menus.count += 1;
                }
                continue;
            }
            menus.count += 1;
            let chosen: Vec<String> = match script.several.get("default") {
                Some(all) => all.iter().cloned().collect(),
                None => vec![script.variables.get("default").cloned().unwrap_or_default()],
            };
            let mut defaults = Vec::new();
            let unread = unread.borrow();
            for why in unread.iter() {
                tell(&mut self.unseen, why.clone());
            }
            for blocks in &script.blocks {
                let says = format!(
                    "`{by}` lets GRUB remember which entry it starts in blocks of the disk that \
                     belong to no file (`{blocks}`), and what is there was not read"
                );
                tell(&mut self.said, says);
            }
            if !unread.is_empty() || !script.blocks.is_empty() {
                defaults = numbers(&items);
            }
            for wanted in &chosen {
                let wanted = match wanted.as_str() {
                    "saved" => script
                        .variables
                        .get("saved_entry")
                        .map_or("", String::as_str),
                    wanted => wanted,
                };
                // What fits no entry is the first one.
                match find(&items, wanted)
                    .or(items.first())
                    .map(|item| &item.what)
                {
                    Some(What::Line(index, _)) => defaults.push(*index),
                    Some(What::Menu(inner)) => defaults.extend(numbers(inner)),
                    _ => {}
                }
            }
            self.lines.extend(lines(items, &defaults));
        }
        menus
    }

    pub(super) fn specified(&mut self) -> Vec<Specified> {
        let mut found = Vec::new();
        for path in self.files(&["loader/entries/*.conf"]) {
            if let Some(text) = self.text(&path) {
                found.extend(self.entry(&path, &text));
            }
        }
        let addons = self.files(&["loader/addons/*.addon.efi"]);
        let more: Vec<Told> = addons
            .iter()
            .flat_map(|path| self.additions(path))
            .collect();
        let programs = [
            "EFI/Linux/*.efi",
            "EFI/BOOT/*.EFI",
            "EFI/BOOT/*.efi",
            "EFI/*/*.efi",
        ];
        for path in self.files(&programs) {
            let Some(told) = self.section(&path, ".cmdline") else {
                continue;
            };
            let real = self.tree.resolve(&path).unwrap_or_else(|_| path.clone());
            if name(&path).ends_with(b".addon.efi") || !self.seen.insert(real) {
                continue;
            }
            let system = self.section(&path, ".osrel").unwrap_or_default();
            let of = |wanted: &[&str]| {
                let value = |key: &&str| {
                    let mut lines = system.lines().filter_map(|line| line.split_once('='));
                    lines.find(|(own, _)| own == key).map(|(_, value)| value)
                };
                let value = wanted.iter().find_map(value).unwrap_or_default();
                value.trim_matches(['"', '\'']).to_string()
            };
            let by = shown(&path);
            let mut line = Line::new("systemd-boot", &by, "", &by, words(&told), false);
            // The memory disk is a section like the line.
            let has_one = self.section(&path, ".initrd").is_some();
            line.memory.extend(has_one.then(|| by.clone()));
            line.told.extend(more.iter().cloned());
            line.told
                .extend(self.additions(&[&path[..], b".extra.d/*.addon.efi"].concat()));
            found.push(Specified {
                id: shown(name(&path)),
                title: of(&["PRETTY_NAME"]),
                sort_key: of(&["IMAGE_ID", "ID"]),
                version: of(&["IMAGE_VERSION", "VERSION", "VERSION_ID", "BUILD_ID"]),
                line,
                ..Specified::default()
            });
        }
        // The one that is taken first stands first.
        found.sort_by(|a, b| {
            a.bad
                .cmp(&b.bad)
                .then_with(|| a.sort_key.is_empty().cmp(&b.sort_key.is_empty()))
                .then_with(|| a.sort_key.cmp(&b.sort_key))
                .then_with(|| a.machine.cmp(&b.machine))
                .then_with(|| versions(&b.version, &a.version))
                .then_with(|| versions(&b.id, &a.id))
        });
        found
    }

    fn entry(&mut self, path: &[u8], text: &str) -> Option<Specified> {
        let file = shown(name(path));
        let id = file.strip_suffix(".conf").unwrap_or(&file);
        // `x+0-3`: no more tries are left.
        let (id, bad) = match id.rsplit_once('+') {
            Some((id, tries)) if tries.starts_with(|c: char| c.is_ascii_digit()) => {
                (id, tries.split('-').next() == Some("0"))
            }
            _ => (id, false),
        };
        let mut one = Specified {
            id: id.to_string(),
            bad,
            ..Specified::default()
        };
        one.line.by = shown(path);
        one.line.loader = "systemd-boot";
        let mut program = None;
        for (key, value) in text.lines().filter_map(pair) {
            match key.as_str() {
                "title" => one.title = value.to_string(),
                "version" => one.version = value.to_string(),
                "machine-id" => one.machine = value.to_string(),
                "sort-key" => one.sort_key = value.to_string(),
                "linux" => one.line.kernel = value.to_string(),
                "efi" | "uki" => program = Some(value.to_string()),
                "devicetree" => one.line.tree = Some(value.to_string()),
                // A variable is for GRUB, which alone knows what is in it.
                "initrd" => {
                    let files = value
                        .split_whitespace()
                        .filter(|file| !file.starts_with('$'));
                    one.line.memory.extend(files.map(str::to_string));
                }
                "options" => {
                    one.options.push(' ');
                    one.options.push_str(value);
                }
                _ => {}
            }
        }
        if let Some(program) = program {
            // Another program for the firmware, with what is in that when
            // nothing is said here. One that is no kernel is left out.
            let own =
                |place: &&str| self.section(format!("{place}{program}").as_bytes(), ".cmdline");
            if one.options.is_empty() {
                one.options = PLACES.iter().find_map(own)?;
            }
            one.line.kernel = program;
        }
        Some(one)
    }

    pub(super) fn section(&self, path: &[u8], section: &str) -> Option<String> {
        let (real, _) = self.tree.stat(path).filter(|(_, meta)| meta.is_file())?;
        image::section(&self.tree.open(&real).ok()?, section)
    }

    /// Words that lie beside a kernel for the firmware, in files of their own.
    fn additions(&mut self, pattern: &[u8]) -> Vec<Told> {
        let mut found = Vec::new();
        for path in self.tree.glob(pattern, &mut self.unseen) {
            let told = self.section(&path, ".cmdline").unwrap_or_default();
            found.extend(told_by(&shown(&path), words(&told)));
        }
        found
    }

    /// The entries as systemd's boot loader starts them, unless they are only
    /// there for GRUB.
    pub(super) fn of_the_specification(&mut self, specified: Vec<Specified>, menus: &Menus) {
        let there = !self.files(&["EFI/systemd/systemd-boot*.efi"]).is_empty();
        let read = there || menus.count == 0;
        if specified.is_empty() || (menus.entries && !read) {
            return;
        }
        let mut wanted: Option<String> = None;
        for path in self.files(&["loader/loader.conf"]) {
            let text = self.text(&path).unwrap_or_default();
            for (key, value) in text.lines().filter_map(pair) {
                if key == "default" {
                    wanted = Some(value.to_string());
                }
            }
        }
        let is = |one: &Specified, pattern: &str| {
            let names = [one.id.clone(), format!("{}.conf", one.id)];
            names
                .iter()
                .any(|name| fits(pattern.as_bytes(), name.as_bytes()))
        };
        // Which one was started last is only known to the firmware.
        let unknown = wanted
            .as_deref()
            .is_some_and(|wanted| wanted.starts_with('@'));
        let chosen = wanted.and_then(|wanted| specified.iter().position(|one| is(one, &wanted)));
        for (index, one) in specified.into_iter().take(ENTRIES_MAX).enumerate() {
            let mut line = one.line;
            if !one.options.is_empty() {
                line.told = told_by(&line.by, words(&one.options));
            }
            line.entry = if one.title.is_empty() {
                one.id
            } else {
                one.title
            };
            line.default = read && (unknown || index == chosen.unwrap_or(0));
            self.lines.push(line);
        }
    }
}
