//! The package databases of distributions: which packages are installed, and
//! which files are theirs.
//!
//! All of them are plain text on the disk but rpm's, which has a file of its
//! own for it (`rpmdb.rs`). Where one is, its manager's settings say; without a
//! word there it is where it usually is.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use super::accounts::Accounts;
use super::kernel::unpacked;
use super::rpmdb;
use super::search::Word;
use crate::text::{listed, shown};
use crate::tree::{join, name, split, within, Found, Tree};

/// Room for the database of a system with some tens of thousands of packages.
const DATABASE_MAX: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Package {
    pub name: String,
    pub version: String,
}

/// What a package gave to one of its files; `None` where its database does not
/// say, or only by a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rights {
    pub mode: u32,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    /// Whether it gave it capabilities.
    pub is_capable: Option<bool>,
    /// The file by which somebody on this machine has it so, in the place of
    /// what the package brought.
    pub said_by: Option<&'static str>,
}

impl Rights {
    /// For a database that says nothing of capabilities.
    fn of(mode: u32, uid: Option<u32>, gid: Option<u32>) -> Rights {
        Rights {
            mode,
            uid,
            gid,
            is_capable: None,
            said_by: None,
        }
    }
}

/// The name of a package, and what one of its scripts says.
type OfAPackage = (String, Vec<u8>);

/// One database, its files as it writes them.
#[derive(Debug, Default)]
struct Database {
    packages: Vec<Package>,
    files: Vec<Vec<u8>>,
    rights: Vec<(Vec<u8>, Rights)>,
    scripts: Vec<OfAPackage>,
    /// Parts of it that could not be read, and why.
    unseen: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Packages {
    /// Those that were read, the one with the most packages first.
    pub read: Vec<(&'static str, Vec<Package>)>,
    /// Those that are there and could not be read, and why.
    pub unread: Vec<(&'static str, String)>,
    /// Where the files really are, not as the database writes them: `/bin/su`
    /// is `/usr/bin/su` where `/bin` is a link.
    owned: HashSet<Vec<u8>>,
    rights: HashMap<Vec<u8>, Rights>,
    /// Where those are that lie in another place than usual.
    elsewhere: Vec<Vec<u8>>,
    /// The scripts that rpm keeps among the rest.
    scripts: Vec<OfAPackage>,
    /// The files that a script of a package names, by their last two parts: read
    /// when somebody asks for the first time.
    named: OnceLock<HashSet<Vec<u8>>>,
    /// Package managers that are on the disk, for whoever finds none of their
    /// databases.
    managers: Vec<&'static str>,
}

/// The programs that install packages, by the databases that are read here.
const MANAGERS: &[&str] = &[
    "dpkg",
    "opkg",
    "apk",
    "pacman",
    "rpm",
    "emerge",
    "xbps-install",
];

/// Where the package managers usually keep what they know.
const DATABASES: &[&str] = &[
    "/var/lib/dpkg",
    "/usr/lib/opkg",
    "/var/lib/opkg",
    "/lib/apk/db",
    "/usr/lib/apk/db",
    "/var/lib/pacman",
    "/usr/lib/sysimage/rpm",
    "/usr/share/rpm",
    "/var/lib/rpm",
    "/var/db/pkg",
    "/var/db/xbps",
    // Nix has its own beside what it keeps the packages in.
    "/nix/var",
];

/// Where pacman has its database: as its settings say (`DBPath`, in
/// `pacman.conf(5)`), or where it is without a word there.
fn of_pacman(tree: &Tree) -> Vec<u8> {
    let text = tree.says(b"/etc/pacman.conf", 1 << 20, &mut Vec::new());
    let text = text.unwrap_or_default();
    let mut said = text.split(|b| *b == b'\n').filter_map(|line| {
        let sign = line.iter().position(|b| *b == b'=')?;
        let value = line[sign + 1..].trim_ascii();
        let is_it = line[..sign].trim_ascii() == b"DBPath" && value.starts_with(b"/");
        is_it.then(|| value.trim_ascii_end().to_vec())
    });
    let said = said.next().unwrap_or(b"/var/lib/pacman".to_vec());
    said.strip_suffix(b"/").map_or(said.clone(), <[u8]>::to_vec)
}

/// The databases of opkg, each with the directory that is the root of all that is
/// in it. A whole tree of its own can stand beside the system, with a database at
/// the same place in it: `/opt/lib/opkg`. Others are named in its settings, by
/// `dest usb /mnt/usb`.
fn of_opkg(tree: &Tree) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut roots = vec![b"/".to_vec(), b"/opt".to_vec()];
    let mut settings = vec![b"/etc/opkg.conf".to_vec()];
    settings.extend(tree.glob(b"/etc/opkg/*.conf", &mut Vec::new()));
    for file in settings {
        let text = tree.says(&file, 1 << 20, &mut Vec::new());
        for line in text.unwrap_or_default().split(|b| *b == b'\n') {
            let words = line.split(u8::is_ascii_whitespace);
            let words: Vec<&[u8]> = words.filter(|word| !word.is_empty()).collect();
            if let [b"dest", _, root, ..] = words[..] {
                roots.push(root.to_vec());
            }
        }
    }
    let below = [&b"usr/lib/opkg"[..], b"var/lib/opkg", b"lib/opkg"];
    let all = roots
        .iter()
        .flat_map(|root| below.map(|place| (join(root, place), root.clone())));
    let mut found: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for (place, root) in all {
        // `/lib` can be `/usr/lib`.
        let real = tree.directory(&place).unwrap_or_else(|| place.clone());
        if !found.iter().any(|(known, _)| *known == real) {
            found.push((real, root));
        }
    }
    found
}

impl Packages {
    pub fn read(tree: &Tree, accounts: &Accounts) -> Packages {
        let mut packages = Packages::default();
        let of_pacman = of_pacman(tree);
        let mut databases = vec![("dpkg", deb(tree, b"/var/lib/dpkg", b"/"))];
        for (place, root) in of_opkg(tree) {
            databases.push(("opkg", deb(tree, &place, &root)));
            packages.elsewhere.push(place);
        }
        databases.extend([
            ("apk", apk(tree)),
            ("pacman", pacman(tree, &of_pacman)),
            ("rpm", rpmdb::read(tree).map(|heads| rpm(heads, accounts))),
            ("portage", portage(tree)),
            ("xbps", xbps(tree)),
        ]);
        packages.elsewhere.push(of_pacman);
        packages.elsewhere.extend(rpmdb::said(tree));
        let usual = |place: &Vec<u8>| DATABASES.iter().any(|one| one.as_bytes() == &place[..]);
        packages.elsewhere.retain(|place| !usual(place));
        for place in &mut packages.elsewhere {
            *place = tree
                .directory(place)
                .unwrap_or_else(|| std::mem::take(place));
        }
        let managers = MANAGERS.iter().copied();
        let is_there = |manager: &&str| super::loader::command(tree, manager.as_bytes()).is_some();
        packages.managers = managers.filter(is_there).collect();
        for (manager, found) in databases {
            match found {
                Found::There(database) if !database.packages.is_empty() => {
                    for file in database.files {
                        if let Some(place) = tree.placed(&file) {
                            packages.owned.insert(place);
                        }
                    }
                    for (file, rights) in database.rights {
                        if let Some(place) = tree.placed(&file) {
                            packages.rights.insert(place, rights);
                        }
                    }
                    packages.read.push((manager, database.packages));
                    packages.scripts.extend(database.scripts);
                    let unseen = database.unseen.into_iter();
                    packages.unread.extend(unseen.map(|why| (manager, why)));
                }
                Found::Unread(why) => packages.unread.push((manager, why)),
                _ => {}
            }
        }
        packages
            .read
            .sort_by_key(|(_, installed)| std::cmp::Reverse(installed.len()));
        packages
    }

    /// Whether a database says with names whom its files belong to: then it is
    /// the accounts that decide which number that is.
    pub fn names_owners(&self) -> bool {
        self.read.iter().any(|(manager, _)| *manager == "rpm")
    }

    pub fn owns(&self, path: &[u8]) -> bool {
        self.owned.contains(path)
    }

    /// Whether a file is in the database of a package manager. That is written by
    /// the package manager itself, and no package has it.
    pub fn keeps(&self, tree: &Tree, path: &[u8]) -> bool {
        tree.is_in(path, DATABASES) || self.elsewhere.iter().any(|place| within(path, place))
    }

    /// Whether a script that a package runs where it is installed or taken away
    /// names this file: what it makes there is in no list, and it takes that away
    /// again. By the directory and the name: what stands in front may be put
    /// together there.
    pub fn have_a_script_for(&self, tree: &Tree, path: &[u8]) -> bool {
        self.named_by_scripts(tree).contains(last_two(path))
    }

    /// Reads those scripts, once. Whoever hands this on to a copy of the disk does
    /// it before.
    pub fn named_by_scripts(&self, tree: &Tree) -> &HashSet<Vec<u8>> {
        self.named.get_or_init(|| {
            let mut named = HashSet::new();
            for (_, text) in self.scripts.iter().chain(&self.scripts_on(tree)) {
                files_named_in(text, &mut named);
            }
            named
        })
    }

    /// Where the scripts of packages work.
    pub fn places_in_scripts(&self, tree: &Tree) -> InScripts {
        let mut found = InScripts::default();
        for (package, text) in self.scripts.iter().chain(&self.scripts_on(tree)) {
            if !package.is_empty() {
                found.add(package, text);
            }
        }
        found
    }

    /// The scripts that the other package managers keep as files.
    fn scripts_on(&self, tree: &Tree) -> Vec<OfAPackage> {
        const MOST: u64 = 16 * 1024 * 1024;
        /// `bash-5.2.037-1`
        fn with_its_version(path: &[u8]) -> &[u8] {
            let called = name(split(path).0);
            let mut dashes = (0..called.len()).rev().filter(|at| called[*at] == b'-');
            dashes.nth(1).map_or(called, |at| &called[..at])
        }
        let mut files: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        let and_its_package = |path: Vec<u8>| (with_its_version(&path).to_vec(), path);
        let of_dpkg = [&b"/var/lib/dpkg"[..], b"/usr/lib/opkg", b"/var/lib/opkg"];
        let elsewhere = self.elsewhere.iter().map(Vec::as_slice);
        for place in of_dpkg.into_iter().chain(elsewhere) {
            let info = join(place, b"info");
            for end in [&b".postinst"[..], b".preinst", b".postrm", b".prerm"] {
                let names = tree.ending(&info, end).into_iter();
                files.extend(names.map(|called| {
                    // `libc6:arm64.postinst`
                    let package = called.strip_suffix(end).unwrap_or(&called);
                    let package = package.split(|b| *b == b':').next();
                    (package.unwrap_or_default().to_vec(), join(&info, &called))
                }));
            }
            let all = tree.glob(&join(place, b"local/*/install"), &mut Vec::new());
            files.extend(all.into_iter().map(and_its_package));
        }
        let all = tree.glob(b"/var/lib/pacman/local/*/install", &mut Vec::new());
        files.extend(all.into_iter().map(and_its_package));
        // What runs for every package, and apk's own archive, say no name here.
        let all = tree.glob(b"/usr/share/libalpm/scripts/*", &mut Vec::new());
        files.extend(all.into_iter().map(|path| (Vec::new(), path)));
        let says = |file: &[u8]| tree.says(file, MOST, &mut Vec::new());
        let text = |(package, file): &(Vec<u8>, Vec<u8>)| Some((shown(package), says(file)?));
        let mut scripts: Vec<OfAPackage> = files.iter().filter_map(text).collect();
        for place in [&b"/lib/apk/db"[..], b"/usr/lib/apk/db"] {
            let packed = says(&join(place, b"scripts.tar.gz"));
            let packed = packed.and_then(|bytes| unpacked(&bytes));
            let plain = says(&join(place, b"scripts.tar"));
            let all = packed.into_iter().chain(plain);
            scripts.extend(all.map(|text| (String::new(), text)));
        }
        scripts
    }

    /// For whoever has to say that there is no database: another one can be there
    /// all the same, or one of these in a place that nobody told.
    pub fn not_found(&self) -> String {
        let there = match self.managers.len() {
            0 => String::new(),
            _ => format!(
                "; {} on the disk, and where what it installed is written down is not known",
                match &self.managers[..] {
                    [one] => format!("`{one}` is"),
                    more => {
                        let more: Vec<String> = more.iter().map(|one| one.to_string()).collect();
                        format!("{} are", listed(&more, more.len()))
                    }
                }
            ),
        };
        format!(
            "no package database was found where they usually are (dpkg, opkg, apk, pacman, rpm, \
             Portage, xbps){there}"
        )
    }

    /// What its package gave to a file, where the database says.
    pub fn rights(&self, path: &[u8]) -> Option<Rights> {
        self.rights.get(path).copied()
    }
}

/// What rpm says, with numbers for the names of owners it has.
fn rpm(heads: Vec<rpmdb::Head>, accounts: &Accounts) -> Database {
    let mut database = Database::default();
    for head in heads {
        for file in head.files {
            if let Some((mode, user, group)) = file.rights {
                let rights = Rights {
                    mode,
                    uid: accounts.number_of(true, &user),
                    gid: accounts.number_of(false, &group),
                    is_capable: Some(file.is_capable),
                    said_by: None,
                };
                database.rights.push((file.path.clone(), rights));
            }
            database.files.push(file.path);
        }
        let scripts = head.scripts.into_iter();
        let scripts = scripts.map(|text| (head.name.clone(), text));
        database.scripts.extend(scripts);
        database.packages.push(Package {
            name: head.name,
            version: head.version,
        });
    }
    database
}

/// `4755`, also as `0100755` with the kind of file in front.
fn octal(text: &[u8]) -> Option<u32> {
    let mode = u32::from_str_radix(std::str::from_utf8(text).ok()?, 8).ok()?;
    Some(mode & 0o7777)
}

/// `Name: value` of a paragraph; lines that go on begin with a space.
fn paragraphs(bytes: &[u8]) -> impl Iterator<Item = HashMap<&[u8], &[u8]>> {
    let mut lines = bytes.split(|b| *b == b'\n').peekable();
    std::iter::from_fn(move || {
        let mut fields = HashMap::new();
        for line in lines.by_ref() {
            if line.trim_ascii().is_empty() {
                if fields.is_empty() {
                    continue;
                }
                return Some(fields);
            }
            if !line[0].is_ascii_whitespace() {
                if let Some(colon) = line.iter().position(|b| *b == b':') {
                    fields.insert(&line[..colon], line[colon + 1..].trim_ascii());
                }
            }
        }
        (!fields.is_empty()).then_some(fields)
    })
}

/// A file by its name and that of the directory it is in.
fn last_two(path: &[u8]) -> &[u8] {
    let mut slashes = (0..path.len()).rev().filter(|at| path[*at] == b'/');
    let above = slashes.nth(1);
    above.map_or(path, |at| &path[at + 1..])
}

/// The paths that stand in a script, each as far as [`last_two`] goes: those that
/// have a directory, and nothing in their last two parts that only the shell
/// knows.
fn files_named_in(text: &[u8], named: &mut HashSet<Vec<u8>>) {
    for word in words_of_a_script(text) {
        let file = last_two(word);
        let is_plain = file.contains(&b'/') && !file.iter().any(|b| ONLY_THE_SHELL.contains(b));
        if is_plain && !file.starts_with(b"/") && !file.ends_with(b"/") {
            named.insert(file.to_vec());
        }
    }
}

/// What the shell makes something else of.
const ONLY_THE_SHELL: &[u8] = b"$*?[]{}";

/// The words of a script, and of `x=/a/b` what is behind the sign.
fn words_of_a_script(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    let between = |b: &u8| b.is_ascii_whitespace() || b"\"'`;|&()<>,".contains(b);
    let lines = text.split(|b| *b == b'\n');
    let lines = lines.filter(|line| !line.trim_ascii_start().starts_with(b"#"));
    let words = lines.flat_map(move |line| line.split(between));
    words.map(|word| {
        let sign = word.iter().position(|b| *b == b'=');
        let word = sign.map_or(word, |sign| &word[sign + 1..]);
        word.strip_suffix(b":").unwrap_or(word)
    })
}

/// The files and directories that scripts of packages name, and which package
/// each of these is from: what they make there is in no list.
#[derive(Debug, Default)]
pub(crate) struct InScripts(HashMap<Vec<u8>, Vec<String>>);

impl InScripts {
    fn add(&mut self, package: &str, text: &[u8]) {
        for word in words_of_a_script(text).filter(|word| word.starts_with(b"/")) {
            // `/usr/share/x/$file`: somewhere in there.
            let plain = word.iter().position(|b| ONLY_THE_SHELL.contains(b));
            let place = match plain {
                Some(end) => &word[..word[..end].iter().rposition(|b| *b == b'/').unwrap()],
                None => word.strip_suffix(b"/").unwrap_or(word),
            };
            let by = self.0.entry(place.to_vec()).or_default();
            if !by.iter().any(|one| one == package) {
                by.push(package.to_string());
            }
        }
    }

    /// The one package of which a script names this file, or a directory above it
    /// that is called like the package; and what it names. That a script makes a
    /// directory for all says nothing of what is in there.
    pub fn whose(&self, tree: &Tree, path: &[u8]) -> Option<(&str, Vec<u8>)> {
        let is_a_directory = path.ends_with(b"/");
        let called = tree.called(path.strip_suffix(b"/").unwrap_or(path));
        let only = |place: &[u8]| match self.0.get(place).map(Vec::as_slice) {
            Some([one]) => Some(&one[..]),
            _ => None,
        };
        // `/usr/src/linux-headers-6.12` of `linux-headers-rpi`.
        let is_like = |package: &str, place: &[u8]| {
            const SHORT: usize = 3;
            let first = name(place).split(|b| !b.is_ascii_alphabetic()).next();
            let first = first.unwrap_or_default().to_ascii_lowercase();
            first.len() >= SHORT && package.as_bytes().starts_with(&first)
        };
        if let Some(package) = only(&called).filter(|_| !is_a_directory) {
            return Some((package, called.to_vec()));
        }
        let mut place = &called[..];
        while place.len() > 1 {
            let package = only(place).filter(|package| is_like(package, place));
            if let Some(package) = package.filter(|_| is_a_directory || place != &called[..]) {
                return Some((package, place.to_vec()));
            }
            place = split(place).0;
        }
        None
    }
}

/// Files that a package moved aside to have its own there: where one was, where
/// it is, and which package did it. dpkg goes by that list when it installs: the
/// file of every other package goes to the new name. `:` stands for whoever did it
/// on this machine, and what he puts there is no package's.
struct Moved(HashMap<Vec<u8>, (Vec<u8>, Vec<u8>)>);

impl Moved {
    fn read(tree: &Tree, base: &[u8], unseen: &mut Vec<String>) -> Moved {
        let bytes = tree.says(&join(base, b"diversions"), DATABASE_MAX, unseen);
        let bytes = bytes.unwrap_or_default();
        let lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
        let all = lines.as_chunks::<3>().0.iter().filter_map(|three| {
            let place = tree.placed(three[0])?;
            Some((place, (three[1].to_vec(), three[2].to_vec())))
        });
        Moved(all.collect())
    }

    /// Where this file of a package is.
    fn of<'p>(&'p self, tree: &Tree, package: &[u8], path: &'p [u8]) -> &'p [u8] {
        let is_called_so = |place: &Vec<u8>| name(place) == name(path);
        if !self.0.keys().any(is_called_so) {
            return path;
        }
        let moved = tree.placed(path).and_then(|place| self.0.get(&place));
        match moved {
            Some((to, by)) if by != package => to,
            _ => path,
        }
    }
}

/// dpkg's database, and opkg's, which has the same form. What is in it lies below
/// `root`.
fn deb(tree: &Tree, base: &[u8], root: &[u8]) -> Found<Database> {
    let status = match tree.read(&join(base, b"status"), DATABASE_MAX) {
        Found::There(bytes) => bytes,
        other => return other.map(|_| Database::default()),
    };
    let mut database = Database::default();
    let mut known: HashSet<Vec<u8>> = HashSet::new();
    for fields in paragraphs(&status) {
        let Some(name) = fields.get(&b"Package"[..]) else {
            continue;
        };
        let state = fields
            .get(&b"Status"[..])
            .and_then(|status| status.split(|b| *b == b' ').next_back())
            .unwrap_or_default();
        if state == b"not-installed" {
            continue;
        }
        known.insert(name.to_vec());
        // Removed, and only its settings are left.
        if state != b"config-files" {
            database.packages.push(Package {
                name: shown(name),
                version: shown(fields.get(&b"Version"[..]).copied().unwrap_or_default()),
            });
        }
    }
    let moved = Moved::read(tree, base, &mut database.unseen);
    let info = join(base, b"info");
    for list in tree.ending(&info, b".list") {
        let Some(name) = list.strip_suffix(b".list") else {
            continue;
        };
        // `libc6:amd64.list`
        let name = name.split(|b| *b == b':').next().unwrap_or(name);
        if !known.contains(name) {
            continue;
        }
        if let Some(bytes) = tree.says(&join(&info, &list), DATABASE_MAX, &mut database.unseen) {
            for line in bytes.split(|b| *b == b'\n').filter(|l| l.starts_with(b"/")) {
                // opkg writes the permissions behind a tab.
                let mut parts = line.split(|b| *b == b'\t');
                let path = moved.of(tree, name, parts.next().unwrap_or(line));
                let path = match within(path, root) {
                    true => path.to_vec(),
                    false => [root, path].concat(),
                };
                if let Some(mode) = parts.next().and_then(octal) {
                    let rights = Rights::of(mode, None, None);
                    database.rights.push((path.clone(), rights));
                }
                database.files.push(path);
            }
        }
    }
    // dpkg writes them down only for files that get others than in the
    // package: owner, group, permissions, path.
    let others = join(base, b"statoverride");
    if let Some(bytes) = tree.says(&others, DATABASE_MAX, &mut database.unseen) {
        for line in bytes.split(|b| *b == b'\n') {
            let mut parts = line.splitn(4, |b| *b == b' ');
            let mut next = || parts.next().unwrap_or_default();
            let (owner, group, mode, path) = (next(), next(), octal(next()), next());
            // Only root's number is the same everywhere.
            let number = |name: &[u8]| match name {
                b"root" => Some(0),
                _ => std::str::from_utf8(name.strip_prefix(b"#")?)
                    .ok()?
                    .parse()
                    .ok(),
            };
            if let Some(mode) = mode {
                let rights = Rights {
                    said_by: Some("/var/lib/dpkg/statoverride"),
                    ..Rights::of(mode, number(owner), number(group))
                };
                database.rights.push((path.to_vec(), rights));
            }
        }
    }
    Found::There(database)
}

/// Alpine's: one letter, a colon, a value.
fn apk(tree: &Tree) -> Found<Database> {
    let mut found = tree.read(b"/lib/apk/db/installed", DATABASE_MAX);
    if found == Found::Absent {
        found = tree.read(b"/usr/lib/apk/db/installed", DATABASE_MAX);
    }
    found.map(|bytes| {
        let mut database = Database::default();
        let (mut directory, mut file) = (b"/".to_vec(), None);
        // `0:0:4755`: owner, group, permissions.
        let rights = |value: &[u8]| {
            let mut parts = value.split(|b| *b == b':');
            let mut number = || std::str::from_utf8(parts.next()?).ok()?.parse().ok();
            let (uid, gid) = (number(), number());
            let mode = parts.next().and_then(octal)?;
            Some(Rights::of(mode, uid, gid))
        };
        for line in bytes.split(|b| *b == b'\n') {
            let Some((letter, value)) = line
                .split_first_chunk::<2>()
                .filter(|(letter, _)| letter[1] == b':')
            else {
                continue;
            };
            match letter[0] {
                b'P' => database.packages.push(Package {
                    name: shown(value),
                    version: String::new(),
                }),
                b'V' => {
                    if let Some(package) = database.packages.last_mut() {
                        package.version = shown(value);
                    }
                }
                b'F' => {
                    directory = join(b"/", value);
                    file = None;
                }
                b'R' => {
                    let path = join(&directory, value);
                    database.files.push(path.clone());
                    // Unless a line of its own says otherwise.
                    let usual = Rights::of(0o644, Some(0), Some(0));
                    database.rights.push((path.clone(), usual));
                    file = Some(path);
                }
                b'a' => {
                    if let (Some(path), Some(rights)) = (file.take(), rights(value)) {
                        database.rights.push((path, rights));
                    }
                }
                _ => {}
            }
        }
        database
    })
}

/// Arch's: a directory for each package, with sections headed `%NAME%`.
fn pacman(tree: &Tree, place: &[u8]) -> Found<Database> {
    let base = join(place, b"local");
    let mut database = Database::default();
    for directory in tree.list(&base) {
        let directory = join(&base, &directory);
        let desc = match tree.read(&join(&directory, b"desc"), DATABASE_MAX) {
            Found::There(bytes) => bytes,
            Found::Absent => continue,
            Found::Unread(why) => return Found::Unread(why),
        };
        let first = |heading: &[u8]| section(&desc, heading).next().map(shown);
        database.packages.push(Package {
            name: first(b"%NAME%").unwrap_or_default(),
            version: first(b"%VERSION%").unwrap_or_default(),
        });
        let files = join(&directory, b"files");
        if let Some(bytes) = tree.says(&files, DATABASE_MAX, &mut database.unseen) {
            let files = section(&bytes, b"%FILES%").filter(|path| !path.ends_with(b"/"));
            database.files.extend(files.map(|path| join(b"/", path)));
        }
    }
    Found::There(database)
}

/// `openssl-3.5.4-r1`, `bash-5.2.21_1`: the version begins with a digit, and a
/// name can have such a part as well, which comes before.
fn name_and_version(called: &[u8]) -> Package {
    let begins = |at: &usize| {
        called[*at] == b'-' && called.get(at + 1).is_some_and(|next| next.is_ascii_digit())
    };
    let at = (0..called.len()).rev().find(begins);
    let (name, version) = called.split_at(at.unwrap_or(called.len()));
    Package {
        name: shown(name),
        version: shown(version.strip_prefix(b"-").unwrap_or(version)),
    }
}

/// Portage's, which other package managers for the same packages keep, too: a
/// directory for each package, below one for its kind. Its files are in
/// `CONTENTS`: `obj <path> <sum> <time>`, `sym <path> -> <to> <time>`.
fn portage(tree: &Tree) -> Found<Database> {
    let base = b"/var/db/pkg";
    let mut database = Database::default();
    for kind in tree.list(base) {
        let below = join(base, &kind);
        // One that begins like this was never put in whole.
        let whole = |called: &Vec<u8>| !called.starts_with(b"-MERGING-");
        for called in tree.list(&below).into_iter().filter(whole) {
            let directory = join(&below, &called);
            let of_a_package = |file: &[u8]| tree.stat(&join(&directory, file)).is_some();
            if !of_a_package(b"CONTENTS") && !of_a_package(b"SLOT") {
                continue;
            }
            let own = name_and_version(&called);
            database.packages.push(Package {
                name: format!("{}/{}", shown(&kind), own.name),
                ..own
            });
            let contents = join(&directory, b"CONTENTS");
            let bytes = tree.says(&contents, DATABASE_MAX, &mut database.unseen);
            let files = bytes.iter().flat_map(|bytes| bytes.split(|b| *b == b'\n'));
            database.files.extend(files.filter_map(installed_by));
        }
    }
    Found::There(database)
}

/// The path of one line of `CONTENTS`, unless that is a directory. A path can
/// have spaces in it.
fn installed_by(line: &[u8]) -> Option<Vec<u8>> {
    let space = line.iter().position(|b| *b == b' ')?;
    let (kind, rest) = (&line[..space], &line[space + 1..]);
    let path = match kind {
        b"obj" => {
            let mut parts = rest.rsplitn(3, |b| *b == b' ');
            parts.nth(2)?
        }
        b"sym" => {
            let arrow = rest.windows(4).position(|four| four == b" -> ")?;
            &rest[..arrow]
        }
        b"fif" | b"dev" => rest,
        _ => return None,
    };
    path.starts_with(b"/").then(|| path.to_vec())
}

/// xbps's: one property list with all packages, and one beside it for the files
/// of each. Written by what its library writes (`lib/pkgdb.c`).
fn xbps(tree: &Tree) -> Found<Database> {
    let base = b"/var/db/xbps";
    let is_it = |name: &&Vec<u8>| name.starts_with(b"pkgdb-") && name.ends_with(b".plist");
    let all = tree.list(base);
    // The last number is the one of the format in use.
    let Some(list) = all.iter().filter(is_it).max() else {
        return Found::Absent;
    };
    tree.read(&join(base, list), DATABASE_MAX).map(|bytes| {
        let mut database = Database::default();
        for called in strings(&bytes, &Word::new(b"<key>pkgver</key>")) {
            let package = name_and_version(&called);
            let files = format!(".{}-files.plist", package.name);
            let files = join(base, files.as_bytes());
            let bytes = tree.says(&files, DATABASE_MAX, &mut database.unseen);
            let file = Word::new(b"<key>file</key>");
            let files = bytes.iter().flat_map(|bytes| strings(bytes, &file));
            database.files.extend(files);
            database.packages.push(package);
        }
        database
    })
}

/// Every text that stands behind this word in a property list:
/// `<key>file</key> <string>/usr/bin/x</string>`.
fn strings(bytes: &[u8], key: &Word) -> Vec<Vec<u8>> {
    const BEGIN: Word = Word::new(b"<string>");
    const END: Word = Word::new(b"</string>");
    let (mut found, mut at) = (Vec::new(), 0);
    while let Some(next) = key.find(bytes, at) {
        at = next + key.len();
        let space = bytes[at..].iter().take_while(|b| b.is_ascii_whitespace());
        let value = at + space.count();
        if !bytes[value..].starts_with(b"<string>") {
            continue;
        }
        let value = value + BEGIN.len();
        let Some(close) = END.find(bytes, value) else {
            break;
        };
        found.push(plain(&bytes[value..close]));
        at = close;
    }
    found
}

/// Without the names that some signs have in such a list.
fn plain(text: &[u8]) -> Vec<u8> {
    const SIGNS: [(&[u8], u8); 5] = [
        (b"&amp;", b'&'),
        (b"&lt;", b'<'),
        (b"&gt;", b'>'),
        (b"&apos;", b'\''),
        (b"&quot;", b'"'),
    ];
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((first, behind)) = rest.split_first() {
        let sign = SIGNS.iter().find(|(name, _)| rest.starts_with(name));
        out.push(sign.map_or(*first, |(_, sign)| *sign));
        rest = sign.map_or(behind, |(name, _)| &rest[name.len()..]);
    }
    out
}

/// The lines below a heading, up to the empty one.
fn section<'a>(bytes: &'a [u8], heading: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
    bytes
        .split(|b| *b == b'\n')
        .skip_while(move |line| *line != heading)
        .skip(1)
        .take_while(|line| !line.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::little::Little;

    #[test]
    fn dpkg_names_files_by_where_they_are() {
        let little = Little::new();
        little
            .file(
                "/var/lib/dpkg/status",
                0o644,
                "Package: libc6\nStatus: install ok installed\nVersion: 2.39-0ubuntu8\n\
                 Conffiles:\n /etc/ld.so.conf 4317c6de8564b68d628c21efa96b37e4\n\n\
                 Package: gone\nStatus: deinstall ok config-files\nVersion: 1\n\n\
                 Package: never\nStatus: unknown ok not-installed\n",
            )
            .file(
                "/var/lib/dpkg/info/libc6:amd64.list",
                0o644,
                "/.\n/lib\n/lib/libc.so.6\n/usr/share/doc/libc6\n/usr/bin/man\n",
            )
            .file("/var/lib/dpkg/info/gone.list", 0o644, "/etc/gone\n")
            // No package of this name is there: nobody owns what it says.
            .file("/var/lib/dpkg/info/forged.list", 0o644, "/usr/lib/forged\n")
            .file(
                "/var/lib/dpkg/diversions",
                0o644,
                "/usr/bin/man\n/usr/bin/man.REAL\nexcludes\n",
            )
            .file(
                "/var/lib/dpkg/statoverride",
                0o644,
                "root #106 4754 /usr/lib/helper\nman root 2755 /usr/bin/man.REAL\n",
            )
            .file("/usr/lib/libc.so.6", 0o755, "")
            .file("/usr/bin/man.REAL", 0o755, "")
            .file("/etc/gone", 0o644, "")
            .link("/lib", "usr/lib");
        let packages = Packages::read(&little.tree, &Accounts::read(&little.tree));
        let (manager, installed) = &packages.read[0];
        assert_eq!((*manager, installed.len()), ("dpkg", 1));
        assert_eq!(installed[0].version, "2.39-0ubuntu8");
        for path in ["/usr/lib/libc.so.6", "/etc/gone", "/usr/bin/man.REAL"] {
            assert!(packages.owns(path.as_bytes()), "{path}");
        }
        assert!(!packages.owns(b"/lib/libc.so.6"));
        assert!(!packages.owns(b"/usr/lib/forged"));
        let of = |path: &[u8]| packages.rights(path).unwrap();
        let wanted = Rights {
            said_by: Some("/var/lib/dpkg/statoverride"),
            ..Rights::of(0o4754, Some(0), Some(106))
        };
        assert_eq!(of(b"/usr/lib/helper"), wanted);
        assert_eq!(
            (of(b"/usr/bin/man.REAL").uid, of(b"/usr/bin/man.REAL").gid),
            (None, Some(0))
        );
    }

    #[test]
    fn apk_says_which_permissions_it_gave() {
        let little = Little::new();
        little
            .file(
                "/lib/apk/db/installed",
                0o644,
                "C:Q1abc=\nP:busybox\nV:1.37.0-r18\nA:x86_64\nF:bin\nR:busybox\na:0:0:755\n\
                 Z:Q1def=\nF:etc\nR:securetty\n\nP:bbsuid\nV:0.7-r3\nF:bin\nM:0:0:755\n\
                 R:bbsuid\na:0:0:4111\n\n",
            )
            .dir("/bin", 0o755)
            .dir("/etc", 0o755);
        let packages = Packages::read(&little.tree, &Accounts::read(&little.tree));
        assert_eq!(packages.read[0].1.len(), 2);
        assert_eq!(packages.read[0].1[1].version, "0.7-r3");
        let mode = |path: &[u8]| packages.rights(path).map(|rights| rights.mode);
        assert_eq!(mode(b"/bin/busybox"), Some(0o755));
        assert_eq!(mode(b"/bin/bbsuid"), Some(0o4111));
        assert_eq!(mode(b"/etc/securetty"), Some(0o644));
        assert_eq!(mode(b"/bin/su"), None);
    }

    #[test]
    fn pacman_and_opkg_are_read_too() {
        let little = Little::new();
        little
            .file("/var/lib/pacman/local/ALPM_DB_VERSION", 0o644, "9\n")
            .file(
                "/var/lib/pacman/local/bash-5.2-1/desc",
                0o644,
                "%NAME%\nbash\n\n%VERSION%\n5.2-1\n\n",
            )
            .file(
                "/var/lib/pacman/local/bash-5.2-1/files",
                0o644,
                "%FILES%\nusr/\nusr/bin/\nusr/bin/bash\n\n%BACKUP%\netc/bash.bashrc\tabc\n",
            )
            .file(
                "/usr/lib/opkg/status",
                0o644,
                "Package: dropbear\nVersion: 2024.86\nStatus: install user installed\n",
            )
            .file(
                "/usr/lib/opkg/info/dropbear.list",
                0o644,
                "/usr/sbin/dropbear\t0100755\n",
            )
            .dir("/usr/bin", 0o755)
            .dir("/usr/sbin", 0o755);
        let packages = Packages::read(&little.tree, &Accounts::read(&little.tree));
        assert_eq!(packages.read.len(), 2);
        assert!(packages.owns(b"/usr/bin/bash"));
        assert!(packages.owns(b"/usr/sbin/dropbear"));
        assert_eq!(packages.rights(b"/usr/sbin/dropbear").unwrap().mode, 0o755);
        assert!(!packages.owns(b"/etc/bash.bashrc"));
    }

    /// Where a database is, the settings of its manager say.
    #[test]
    fn a_database_is_where_its_manager_has_it() {
        let read = |little: &Little| Packages::read(&little.tree, &Accounts::read(&little.tree));
        for (says, place, is_read) in [
            ("[options]\n#DBPath = /x\n", "/var/lib/pacman", true),
            ("[options]\nDBPath=/opt/own/db/\n", "/opt/own/db", true),
            (
                "[options]\n DBPath  =  /usr/lib/own \n",
                "/usr/lib/own",
                true,
            ),
            ("[options]\nDBPath = /x\n", "/var/lib/pacman", false),
        ] {
            let little = Little::new();
            let package = format!("{place}/local/a-1-1");
            little
                .file("/etc/pacman.conf", 0o644, says)
                .file(
                    &format!("{package}/desc"),
                    0o644,
                    "%NAME%\na\n\n%VERSION%\n1-1\n",
                )
                .file(&format!("{package}/files"), 0o644, "%FILES%\nusr/bin/a\n")
                .dir("/usr/bin", 0o755);
            let packages = read(&little);
            assert_eq!(packages.owns(b"/usr/bin/a"), is_read, "{says}");
            let desc = format!("{package}/desc");
            assert!(packages.keeps(&little.tree, desc.as_bytes()), "{desc}");
        }
        // opkg can have another root, for a tree of its own or another disk.
        let status = "Package: a\nStatus: install user installed\nVersion: 1\n";
        for (settings, place, list, file) in [
            ("", "/opt/lib/opkg", "/opt/bin/a\n", "/opt/bin/a"),
            ("", "/opt/usr/lib/opkg", "/usr/bin/a\n", "/opt/usr/bin/a"),
            (
                "dest root /\ndest usb /mnt/usb/\n",
                "/mnt/usb/usr/lib/opkg",
                "/bin/a\n",
                "/mnt/usb/bin/a",
            ),
        ] {
            let little = Little::new();
            little
                .file("/etc/opkg.conf", 0o644, settings)
                .file(&format!("{place}/status"), 0o644, status)
                .file(&format!("{place}/info/a.list"), 0o644, list)
                .file(file, 0o755, "x")
                .dir("/usr/bin", 0o755)
                .dir("/bin", 0o755);
            let packages = read(&little);
            assert!(packages.owns(file.as_bytes()), "{file}");
            // What another root has says nothing of this one.
            assert!(!packages.owns(b"/usr/bin/a") && !packages.owns(b"/bin/a"));
            assert!(packages.keeps(&little.tree, format!("{place}/status").as_bytes()));
        }
        // rpm goes by the last word on it.
        let little = Little::new();
        little
            .file(
                "/usr/lib/rpm/macros",
                0o644,
                "%_dbpath\t\t%{_var}/lib/rpm\n",
            )
            .file(
                "/usr/lib/rpm/macros.d/macros.own",
                0o644,
                "%_dbpath %{_usr}/share/own-rpm\n",
            );
        let said = rpmdb::said(&little.tree);
        assert_eq!(said.as_deref(), Some(&b"/usr/share/own-rpm"[..]));
        little.file("/etc/rpm/macros", 0o644, "%_dbpath %{getenv:HOME}/x\n");
        assert_eq!(rpmdb::said(&little.tree), None);
    }

    #[test]
    fn a_system_without_a_database_has_none() {
        let little = Little::new();
        little.dir("/var/lib", 0o755);
        let packages = Packages::read(&little.tree, &Accounts::read(&little.tree));
        assert!(packages.read.is_empty() && packages.unread.is_empty());
    }

    /// By the lines that Portage writes: a path can have spaces in it, and what
    /// was never put in whole is no package.
    #[test]
    fn portage_is_read_too() {
        let little = Little::new();
        const BASE: &str = "/var/db/pkg";
        let bash = format!("{BASE}/app-shells/bash-5.3_p9-r1");
        little
            .file(
                &format!("{bash}/CONTENTS"),
                0o644,
                "dir /usr/bin\nobj /usr/bin/bash 0123456789abcdef0123456789abcdef 1766000000\n\
                 sym /usr/bin/rbash -> bash 1766000000\n\
                 obj /usr/share/a file 0123456789abcdef0123456789abcdef 1766000000\n\
                 fif /usr/lib/bash/pipe\n",
            )
            .file(&format!("{BASE}/virtual/libc-1-r1/SLOT"), 0o644, "0\n")
            .file(
                &format!("{BASE}/app-shells/-MERGING-zsh-5.9/CONTENTS"),
                0o644,
                "obj /usr/bin/zsh a 1\n",
            )
            .dir("/usr/bin", 0o755)
            .dir("/usr/share", 0o755)
            .dir("/usr/lib/bash", 0o755)
            .link("/bin", "usr/bin");
        let packages = Packages::read(&little.tree, &Accounts::read(&little.tree));
        let (manager, installed) = &packages.read[0];
        assert_eq!((*manager, installed.len()), ("portage", 2));
        let mut called: Vec<String> = installed
            .iter()
            .map(|one| format!("{} {}", one.name, one.version))
            .collect();
        called.sort();
        assert_eq!(called, ["app-shells/bash 5.3_p9-r1", "virtual/libc 1-r1"]);
        for path in [
            "/usr/bin/bash",
            "/usr/bin/rbash",
            "/usr/share/a file",
            "/usr/lib/bash/pipe",
        ] {
            assert!(packages.owns(path.as_bytes()), "{path}");
        }
        assert!(!packages.owns(b"/usr/bin") && !packages.owns(b"/usr/bin/zsh"));
        assert!(packages.keeps(&little.tree, format!("{bash}/CONTENTS").as_bytes()));
    }

    #[test]
    fn xbps_is_read_too() {
        let little = Little::new();
        let list = |body: &str| {
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\
                 {body}</dict>\n</plist>\n"
            )
        };
        let all = list(
            "\t<key>font-util</key>\n\t<dict>\n\t\t<key>pkgver</key>\n\
             \t\t<string>font-util-1.4.1_1</string>\n\t\t<key>state</key>\n\
             \t\t<string>installed</string>\n\t</dict>\n",
        );
        let files = list(
            "\t<key>files</key>\n\t<array>\n\t\t<dict>\n\t\t\t<key>file</key>\n\
             \t\t\t<string>/usr/bin/a&amp;b</string>\n\t\t\t<key>sha256</key>\n\
             \t\t\t<string>00</string>\n\t\t</dict>\n\t</array>\n",
        );
        little
            .file("/var/db/xbps/pkgdb-0.38.plist", 0o644, all)
            .file("/var/db/xbps/.font-util-files.plist", 0o644, files)
            .dir("/usr/bin", 0o755);
        let packages = Packages::read(&little.tree, &Accounts::read(&little.tree));
        let (manager, installed) = &packages.read[0];
        assert_eq!((*manager, &installed[0].version[..]), ("xbps", "1.4.1_1"));
        assert!(packages.owns(b"/usr/bin/a&b"));
    }
}
