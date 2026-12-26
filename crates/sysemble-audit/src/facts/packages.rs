//! The package databases of distributions: which packages are installed, and
//! which files are theirs.
//!
//! All of them are plain text on the disk but rpm's, which has a file of its
//! own for it (`rpmdb.rs`).

use std::collections::{HashMap, HashSet};

use super::accounts::Accounts;
use super::rpmdb;
use super::search::Word;
use crate::text::shown;
use crate::tree::{join, within, Found, Tree};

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

/// One database, its files as it writes them.
#[derive(Debug, Default)]
struct Database {
    packages: Vec<Package>,
    files: Vec<Vec<u8>>,
    rights: Vec<(Vec<u8>, Rights)>,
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
}

/// The databases that are read here, for whoever says that there is none:
/// others are not known, and one of those can be there.
pub(crate) const LOOKED_IN: &str = "none of the package databases that are read here is on the \
                                    disk (dpkg, opkg, apk, pacman, rpm, Portage, xbps)";

/// Where the package managers keep what they know.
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
];

/// Whether a file is in the database of a package manager. That is written by
/// the package manager itself, and no package has it.
pub(crate) fn is_of_a_database(path: &[u8]) -> bool {
    DATABASES.iter().any(|place| within(path, place.as_bytes()))
}

impl Packages {
    pub fn read(tree: &Tree, accounts: &Accounts) -> Packages {
        let mut packages = Packages::default();
        let databases = [
            ("dpkg", deb(tree, b"/var/lib/dpkg")),
            ("opkg", deb(tree, b"/usr/lib/opkg")),
            ("opkg", deb(tree, b"/var/lib/opkg")),
            ("apk", apk(tree)),
            ("pacman", pacman(tree)),
            ("rpm", rpmdb::read(tree).map(|heads| rpm(heads, accounts))),
            ("portage", portage(tree)),
            ("xbps", xbps(tree)),
        ];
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

/// dpkg's database, and opkg's, which has the same form.
fn deb(tree: &Tree, base: &[u8]) -> Found<Database> {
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
                let path = parts.next().unwrap_or(line).to_vec();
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
    // A file one package moved aside to put its own there: name, new name,
    // who did it.
    let diversions = join(base, b"diversions");
    if let Some(bytes) = tree.says(&diversions, DATABASE_MAX, &mut database.unseen) {
        let lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
        let moved = lines.chunks(3).filter_map(|three| three.get(1));
        database.files.extend(moved.map(|path| path.to_vec()));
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
fn pacman(tree: &Tree) -> Found<Database> {
    let base = b"/var/lib/pacman/local";
    let mut database = Database::default();
    for directory in tree.list(base) {
        let directory = join(base, &directory);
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
                "/.\n/lib\n/lib/libc.so.6\n/usr/share/doc/libc6\n",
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
        assert!(is_of_a_database(format!("{bash}/CONTENTS").as_bytes()));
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
