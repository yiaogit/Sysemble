//! rpm's database: which packages it has, and what each says of its files.
//!
//! Most of them are an SQLite file with one table that matters, `Packages`.
//! Each row is the head of one package: two lengths, a list of what is in it,
//! and the values. Others have the same heads in blocks of a file of rpm's own,
//! `Packages.db`. The form that all had before is only seen. An empty database
//! is no database: `rpm` makes one wherever it is started, also when it only
//! looks at somebody else's system.

use crate::text::shown;
use crate::tree::{join, Found, Reading, Tree};

/// Where rpm has kept it, newest first, where its settings say nothing.
const PLACES: &[&[u8]] = &[b"/usr/lib/sysimage/rpm", b"/usr/share/rpm", b"/var/lib/rpm"];

/// What the file with the blocks begins with.
const OF_BLOCKS: &[u8] = b"RpmP";

/// No head of a package is longer, and no system has more paths.
const HEAD_MAX: usize = 64 * 1024 * 1024;
const PATHS_MAX: usize = 256 * 1024 * 1024;

/// What a package says of itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Head {
    pub name: String,
    pub version: String,
    pub files: Vec<File>,
    /// What it runs where it is installed or taken away.
    pub scripts: Vec<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct File {
    pub path: Vec<u8>,
    /// Its permissions, and the names of its owner and of its group. `None`
    /// when the package only says that such a file will be its own.
    pub rights: Option<(u32, String, String)>,
    /// Whether the package gives it capabilities.
    pub is_capable: bool,
}

/// Where rpm's own settings say that it is: `%_dbpath %{_usr}/share/rpm`. The last
/// file that says so counts.
pub(crate) fn said(tree: &Tree) -> Option<Vec<u8>> {
    const NAMES: [(&str, &str); 5] = [
        ("%{_usr}", "/usr"),
        ("%{_prefix}", "/usr"),
        ("%{_var}", "/var"),
        ("%{_localstatedir}", "/var"),
        ("%{_sharedstatedir}", "/var/lib"),
    ];
    let mut files = vec![b"/usr/lib/rpm/macros".to_vec()];
    for more in [&b"/usr/lib/rpm/macros.d/macros.*"[..], b"/etc/rpm/macros.*"] {
        files.extend(tree.glob(more, &mut Vec::new()));
    }
    files.push(b"/etc/rpm/macros".to_vec());
    let mut found = None;
    for file in files {
        let text = tree
            .says(&file, 1 << 20, &mut Vec::new())
            .unwrap_or_default();
        for line in String::from_utf8_lossy(&text).lines() {
            let mut words = line.split_whitespace();
            if words.next() != Some("%_dbpath") {
                continue;
            }
            let place = words.next().unwrap_or_default().to_string();
            let place = NAMES
                .iter()
                .fold(place, |place, (name, is)| place.replace(name, is));
            let is_known = place.starts_with('/') && !place.contains('%');
            found = is_known.then(|| place.trim_end_matches('/').as_bytes().to_vec());
        }
    }
    found
}

/// The packages of the first database there is, or why nobody can say.
pub(crate) fn read(tree: &Tree) -> Found<Vec<Head>> {
    let said = said(tree);
    for place in said.iter().map(Vec::as_slice).chain(PLACES.iter().copied()) {
        let there = |name: &[u8]| {
            let (real, meta) = tree.stat(&join(place, name))?;
            (meta.is_file() && meta.size > 0).then_some((real, meta.size))
        };
        let unread = |why: &str| Found::Unread(format!("the files of rpm's packages: {why}"));
        if let Some((real, size)) = there(b"rpmdb.sqlite") {
            // What is not written back yet stands in a file beside it.
            if there(b"rpmdb.sqlite-wal").is_some() {
                return unread("its database was not closed, and the last changes are beside it");
            }
            let Ok(file) = tree.open(&real) else {
                return unread("its database cannot be opened");
            };
            match Database::of(&file, size).and_then(|mut database| database.heads()) {
                Some(heads) if heads.is_empty() => {}
                Some(heads) => return Found::There(heads),
                None => return unread("its database is damaged"),
            }
            continue;
        }
        for name in [&b"Packages.db"[..], b"Packages"] {
            let Some((real, size)) = there(name) else {
                continue;
            };
            let Ok(file) = tree.open(&real) else {
                return unread("its database cannot be opened");
            };
            let mut begin = [0; OF_BLOCKS.len()];
            if file.read_exact_at(&mut begin, 0).is_err() || begin != OF_BLOCKS {
                return unread(&format!(
                    "its database (`{}`) has a form that is not read here",
                    shown(&join(place, name))
                ));
            }
            match in_blocks(&file, size) {
                Some(heads) if heads.is_empty() => break,
                Some(heads) => return Found::There(heads),
                None => return unread("its database is damaged"),
            }
        }
    }
    Found::Absent
}

/// An SQLite file, as far as it takes to go through one table.
struct Database<'a> {
    file: &'a Reading<'a>,
    /// The length of a page, and how much of it is used.
    page: usize,
    used: usize,
    /// How many pages may still be read: each is there for one thing only.
    left: u64,
}

impl Database<'_> {
    fn of<'a>(file: &'a Reading<'a>, size: u64) -> Option<Database<'a>> {
        let mut head = [0; 100];
        file.read_exact_at(&mut head, 0).ok()?;
        let page = match short(&head, 16)? {
            1 => 65536,
            page @ 512.. if page.is_power_of_two() => page,
            _ => return None,
        };
        let used = page - usize::from(head[20]);
        // The next check keeps every sum about cells above zero.
        (head.starts_with(b"SQLite format 3\0") && used >= 480).then_some(Database {
            file,
            page,
            used,
            left: size / page as u64 + 1,
        })
    }

    fn page(&mut self, number: usize) -> Option<Vec<u8>> {
        self.left = self.left.checked_sub(1)?;
        let at = number.checked_sub(1)?.checked_mul(self.page)?;
        let mut bytes = vec![0; self.page];
        self.file.read_exact_at(&mut bytes, at as u64).ok()?;
        Some(bytes)
    }

    /// Every row of the table whose first page this is, without its number:
    /// `each` gets what the row says.
    fn rows(&mut self, first: usize, mut each: impl FnMut(&[u8]) -> Option<()>) -> Option<()> {
        let mut ahead = vec![first];
        while let Some(number) = ahead.pop() {
            let bytes = self.page(number)?;
            // The first page of the file begins with the file's own head.
            let head = if number == 1 { 100 } else { 0 };
            let cells = short(&bytes, head + 3)?;
            match bytes.get(head)? {
                0x05 => {
                    let mut below = Vec::new();
                    for cell in 0..cells {
                        let at = short(&bytes, head + 12 + 2 * cell)?;
                        below.push(long(&bytes, at)?);
                    }
                    below.push(long(&bytes, head + 8)?);
                    ahead.extend(below.into_iter().rev());
                }
                0x0d => {
                    for cell in 0..cells {
                        let at = short(&bytes, head + 8 + 2 * cell)?;
                        each(&self.row(&bytes, at)?)?;
                    }
                }
                _ => return None,
            }
        }
        Some(())
    }

    /// What a row says: the beginning stands in its page, and what does not fit
    /// there in a chain of others.
    fn row(&mut self, page: &[u8], at: usize) -> Option<Vec<u8>> {
        let mut at = at;
        let length = number(page, &mut at)?;
        number(page, &mut at)?;
        let most = self.used - 35;
        if length > HEAD_MAX {
            return None;
        }
        let here = if length <= most {
            length
        } else {
            let least = (self.used - 12) * 32 / 255 - 23;
            let fits = least + (length - least) % (self.used - 4);
            if fits <= most {
                fits
            } else {
                least
            }
        };
        let mut row = page.get(at..at.checked_add(here)?)?.to_vec();
        let mut next = match here < length {
            true => long(page, at + here)?,
            false => 0,
        };
        while row.len() < length {
            let more = self.page(next)?;
            next = long(&more, 0)?;
            let take = (length - row.len()).min(self.used - 4);
            row.extend_from_slice(more.get(4..4 + take)?);
        }
        Some(row)
    }

    /// The first page of a table, by the list of tables, which is one itself.
    fn table(&mut self, name: &[u8]) -> Option<Option<usize>> {
        let mut found = None;
        self.rows(1, |row| {
            let [kind, _, table, root, ..] = &values(row)?[..] else {
                return None;
            };
            if *kind == b"table" && *table == name {
                let root = root
                    .iter()
                    .fold(0, |sum, byte| sum << 8 | usize::from(*byte));
                found = Some(root);
            }
            Some(())
        })?;
        Some(found)
    }

    fn heads(&mut self) -> Option<Vec<Head>> {
        let (mut heads, mut room) = (Vec::new(), PATHS_MAX);
        let Some(first) = self.table(b"Packages")? else {
            return Some(heads);
        };
        self.rows(first, |row| {
            // The number of the row, and what it says.
            let head = head(values(row)?.last()?, &mut room)?;
            // rpm keeps the keys it checks packages with as if they were some.
            if head.name != "gpg-pubkey" {
                heads.push(head);
            }
            Some(())
        })?;
        Some(heads)
    }
}

/// The heads in a file of blocks. In front stand some pages with a line of
/// sixteen bytes for each package: a word, its number, its first block and how
/// many these are. Between two words of their own stand there the number once
/// more, how long the head is, and the head. The numbers of this file have
/// their lowest byte in front, those of a head the highest one.
fn in_blocks(file: &Reading, size: u64) -> Option<Vec<Head>> {
    const PAGE: usize = 4096;
    const LINE: usize = 16;
    // What the file says of itself takes the place of two lines.
    const OF_ITSELF: usize = 2;
    let number = |bytes: &[u8], at: usize| {
        let four = bytes.get(at..at + 4)?;
        Some(u32::from_le_bytes(four.try_into().ok()?) as usize)
    };
    let part = |from: u64, length: usize| {
        let end = from.checked_add(length as u64)?;
        let mut bytes = (length <= HEAD_MAX && end <= size).then(|| vec![0; length])?;
        file.read_exact_at(&mut bytes, from).ok()?;
        Some(bytes)
    };
    let head_of_all = part(0, OF_ITSELF * LINE)?;
    if number(&head_of_all, 4)? != 0 {
        return None;
    }
    let lines = part(0, number(&head_of_all, 12)?.checked_mul(PAGE)?)?;
    let (mut heads, mut room) = (Vec::new(), PATHS_MAX);
    // Each block is there for one package only.
    let mut left = size;
    for line in lines.as_chunks::<LINE>().0.iter().skip(OF_ITSELF) {
        if !line.starts_with(b"Slot") {
            return None;
        }
        let (own, first, count) = (number(line, 4)?, number(line, 8)?, number(line, 12)?);
        if first == 0 {
            continue;
        }
        let length = count.checked_mul(LINE)?;
        left = left.checked_sub(length as u64)?;
        let bytes = part(first as u64 * LINE as u64, length)?;
        let is_it =
            bytes.starts_with(b"BlbS") && bytes.ends_with(b"BlbE") && number(&bytes, 4)? == own;
        if !is_it {
            return None;
        }
        let end = LINE.checked_add(number(&bytes, 12)?)?;
        let head = head(bytes.get(LINE..end)?, &mut room)?;
        if head.name != "gpg-pubkey" {
            heads.push(head);
        }
    }
    Some(heads)
}

/// The values of a row. In front of them stands how long each is.
fn values(row: &[u8]) -> Option<Vec<&[u8]>> {
    let mut at = 0;
    let mut next = number(row, &mut at)?;
    let end = next;
    let mut values = Vec::new();
    while at < end {
        let length = match number(row, &mut at)? {
            0 | 8 | 9 => 0,
            one @ 1..=4 => one,
            5 => 6,
            6 | 7 => 8,
            10 | 11 => return None,
            length => (length - 12) / 2,
        };
        let after = next.checked_add(length)?;
        values.push(row.get(next..after)?);
        next = after;
    }
    Some(values)
}

/// Seven bits a byte, the last one without the mark.
fn number(bytes: &[u8], at: &mut usize) -> Option<usize> {
    let mut value: usize = 0;
    for _ in 0..9 {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value = value.checked_mul(128)? + usize::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn short(bytes: &[u8], at: usize) -> Option<usize> {
    let two = bytes.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_be_bytes(two.try_into().ok()?)))
}

fn long(bytes: &[u8], at: usize) -> Option<usize> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(four.try_into().ok()?) as usize)
}

/// The head of a package: how many values it has and how many bytes these take,
/// then for each its number, its kind, where it is and how many there are of it.
struct Values<'a> {
    list: &'a [u8],
    bytes: &'a [u8],
}

impl<'a> Values<'a> {
    fn of(&self, tag: usize, kind: usize) -> Option<(&'a [u8], usize)> {
        let list = self.list.as_chunks::<16>().0;
        let mut list = list.iter().map(|one| &one[..]);
        let one = list.find(|one| long(one, 0) == Some(tag) && long(one, 4) == Some(kind))?;
        Some((self.bytes.get(long(one, 8)?..)?, long(one, 12)?))
    }

    fn texts(&self, tag: usize, kind: usize) -> Vec<&'a [u8]> {
        let Some((bytes, count)) = self.of(tag, kind) else {
            return Vec::new();
        };
        let mut texts = bytes.split(|b| *b == 0);
        // Behind the last one there is no zero, so it is none.
        let most = bytes.iter().filter(|b| **b == 0).count();
        texts.by_ref().take(count.min(most)).collect()
    }

    fn text(&self, tag: usize) -> String {
        const TEXT: usize = 6;
        let text = self.texts(tag, TEXT);
        text.first()
            .map_or(String::new(), |text| crate::text::shown(text))
    }

    /// Numbers of `width` bytes each.
    fn numbers(&self, tag: usize, kind: usize, width: usize) -> Vec<usize> {
        let (bytes, count) = self.of(tag, kind).unwrap_or_default();
        let all = bytes.chunks_exact(width).take(count);
        all.map(|one| one.iter().fold(0, |sum, b| sum << 8 | usize::from(*b)))
            .collect()
    }
}

/// `room` is how many bytes the paths may still take: a few letters can stand
/// for very many paths.
fn head(bytes: &[u8], room: &mut usize) -> Option<Head> {
    const NAME: usize = 1000;
    const VERSION: usize = 1001;
    const RELEASE: usize = 1002;
    const EPOCH: usize = 1003;
    // Of each file: the permissions, marks, its owner and its group, the
    // number of its directory, and its name there.
    const MODES: usize = 1030;
    const FLAGS: usize = 1037;
    const USERS: usize = 1039;
    const GROUPS: usize = 1040;
    const DIRECTORY: usize = 1116;
    const NAMES: usize = 1117;
    const DIRECTORIES: usize = 1118;
    // As text; not there when no file of the package has any.
    const CAPABILITIES: usize = 5010;
    // Before and after it is installed, and before and after it is taken away;
    // and when something happens to other packages or to files.
    const SCRIPTS: [usize; 4] = [1023, 1024, 1025, 1026];
    const MORE_SCRIPTS: [usize; 3] = [1065, 5066, 5076];
    const NOT_BROUGHT: usize = 64;
    // The kinds of values.
    const TWO: usize = 3;
    const FOUR: usize = 4;
    const TEXT: usize = 6;
    const TEXTS: usize = 8;
    let behind = long(bytes, 0)?.checked_mul(16)?.checked_add(8)?;
    let end = behind.checked_add(long(bytes, 4)?)?;
    let values = Values {
        list: bytes.get(8..behind)?,
        bytes: bytes.get(behind..end)?,
    };
    let directories = values.texts(DIRECTORIES, TEXTS);
    let directory = values.numbers(DIRECTORY, FOUR, 4);
    let (users, groups) = (values.texts(USERS, TEXTS), values.texts(GROUPS, TEXTS));
    let capabilities = values.texts(CAPABILITIES, TEXTS);
    let modes = values.numbers(MODES, TWO, 2);
    let flags = values.numbers(FLAGS, FOUR, 4);
    let mut files = Vec::new();
    for (index, name) in values.texts(NAMES, TEXTS).into_iter().enumerate() {
        let path = [*directories.get(*directory.get(index)?)?, name].concat();
        *room = room.checked_sub(path.len())?;
        let brought = flags
            .get(index)
            .is_none_or(|flags| flags & NOT_BROUGHT == 0);
        let rights = brought.then(|| {
            let owner = |of: &[&[u8]]| of.get(index).map(|name| crate::text::shown(name));
            Some((modes.get(index)? & 0o7777, owner(&users)?, owner(&groups)?))
        });
        files.push(File {
            path,
            rights: rights
                .flatten()
                .map(|(mode, user, group)| (mode as u32, user, group)),
            is_capable: capabilities.get(index).is_some_and(|its| !its.is_empty()),
        });
    }
    let version = format!("{}-{}", values.text(VERSION), values.text(RELEASE));
    let scripts = SCRIPTS.map(|tag| values.texts(tag, TEXT));
    let more = MORE_SCRIPTS.map(|tag| values.texts(tag, TEXTS));
    let scripts = scripts.iter().chain(&more).flatten();
    Some(Head {
        name: values.text(NAME),
        version: match values.numbers(EPOCH, FOUR, 4).first() {
            Some(epoch) => format!("{epoch}:{version}"),
            None => version,
        },
        files,
        scripts: scripts.map(|text| text.to_vec()).collect(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::little::Little;

    /// A file, its permissions, its owner and its group. One that begins with
    /// `~` is not brought; one that is called `ping` gets a capability.
    type Brought<'a> = (&'a str, u16, &'a str, &'a str);

    /// The head of a package with these files.
    pub fn package(name: &str, files: &[Brought]) -> Vec<u8> {
        let (mut list, mut bytes) = (Vec::new(), Vec::new());
        let mut add = |tag: u32, kind: u32, count: usize, value: &[u8]| {
            for number in [tag, kind, bytes.len() as u32, count as u32] {
                list.extend(number.to_be_bytes());
            }
            bytes.extend_from_slice(value);
        };
        let text = |text: &str| [text.as_bytes(), b"\0"].concat();
        for (tag, value) in [(1000, name), (1001, "1.2"), (1002, "3")] {
            add(tag, 6, 1, &text(value));
        }
        let count = files.len();
        let of = |value: &dyn Fn(&Brought) -> Vec<u8>| -> Vec<u8> {
            files.iter().flat_map(value).collect()
        };
        let split = |path: &str| {
            let path = path.trim_start_matches('~');
            let at = path.rfind('/').unwrap() + 1;
            (path[..at].to_string(), path[at..].to_string())
        };
        add(
            1030,
            3,
            count,
            &of(&|file| (file.1 | 0o100_000).to_be_bytes().to_vec()),
        );
        let flags = |file: &Brought| u32::from(file.0.starts_with('~')) * 64;
        add(
            1037,
            4,
            count,
            &of(&|file| flags(file).to_be_bytes().to_vec()),
        );
        add(1039, 8, count, &of(&|file| text(file.2)));
        add(1040, 8, count, &of(&|file| text(file.3)));
        if files.iter().any(|file| file.0.ends_with("/ping")) {
            let its = |file: &Brought| match file.0.ends_with("/ping") {
                true => text("cap_net_raw=p"),
                false => text(""),
            };
            add(5010, 8, count, &of(&its));
        }
        let number = |file: &Brought| files.iter().position(|one| one == file).unwrap() as u32;
        add(
            1116,
            4,
            count,
            &of(&|file| number(file).to_be_bytes().to_vec()),
        );
        add(1117, 8, count, &of(&|file| text(&split(file.0).1)));
        add(1118, 8, count, &of(&|file| text(&split(file.0).0)));
        let count = (list.len() / 16) as u32;
        [
            &count.to_be_bytes()[..],
            &(bytes.len() as u32).to_be_bytes(),
            &list,
            &bytes,
        ]
        .concat()
    }

    /// A database with these rows in the table: small pages, a page of its own
    /// for every row, and one above them.
    pub fn database(rows: &[Vec<u8>]) -> Vec<u8> {
        const PAGE: usize = 512;
        fn varint(mut value: usize) -> Vec<u8> {
            let mut bytes = vec![(value & 0x7f) as u8];
            while value > 0x7f {
                value >>= 7;
                bytes.push((value & 0x7f) as u8 | 0x80);
            }
            bytes.reverse();
            bytes
        }
        // The page number `own`, with one row in it, and the pages behind it.
        fn leaf(row: &[u8], number: usize, own: usize, start: usize) -> Vec<u8> {
            let (most, least) = (PAGE - 35, (PAGE - 12) * 32 / 255 - 23);
            let fits = least + (row.len().max(least) - least) % (PAGE - 4);
            let here = match row.len() {
                all if all <= most => all,
                _ if fits <= most => fits,
                _ => least,
            };
            let mut cell = [varint(row.len()), varint(number)].concat();
            cell.extend_from_slice(&row[..here]);
            let rest: Vec<&[u8]> = row[here..].chunks(PAGE - 4).collect();
            if !rest.is_empty() {
                cell.extend((own as u32 + 1).to_be_bytes());
            }
            let mut page = vec![0; PAGE];
            let at = PAGE - cell.len();
            page[at..].copy_from_slice(&cell);
            page[start] = 0x0d;
            page[start + 4] = 1;
            page[start + 8..start + 10].copy_from_slice(&(at as u16).to_be_bytes());
            for (index, part) in rest.iter().enumerate() {
                let more = index + 1 < rest.len();
                let next = if more { own + index + 2 } else { 0 };
                page.extend((next as u32).to_be_bytes());
                page.extend_from_slice(part);
                page.resize((index + 2) * PAGE, 0);
            }
            page
        }
        let list = |values: &[&[u8]], kinds: &[usize]| {
            let kinds: Vec<u8> = kinds.iter().flat_map(|kind| varint(*kind)).collect();
            let head = varint(kinds.len() + if kinds.len() < 127 { 1 } else { 2 });
            [head, kinds, values.concat()].concat()
        };
        // The list of tables, and the page above the rows.
        let name = b"Packages";
        let text = |text: &[u8]| 13 + 2 * text.len();
        let kinds = [text(b"table"), text(name), text(name), 1, text(b"")];
        let table = list(&[b"table", name, name, &[2]], &kinds);
        let mut bytes = leaf(&table, 1, 1, 100);
        bytes[..16].copy_from_slice(b"SQLite format 3\0");
        bytes[16..18].copy_from_slice(&(PAGE as u16).to_be_bytes());
        bytes.resize(2 * PAGE, 0);
        let mut below = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let own = bytes.len() / PAGE + 1;
            below.push(own as u32);
            let row = list(&[row], &[0, 12 + 2 * row.len()]);
            bytes.extend(leaf(&row, index + 1, own, 0));
        }
        let above = &mut bytes[PAGE..2 * PAGE];
        let Some(last) = below.pop() else {
            above[0] = 0x0d;
            return bytes;
        };
        above[0] = 0x05;
        above[3..5].copy_from_slice(&(below.len() as u16).to_be_bytes());
        above[8..12].copy_from_slice(&last.to_be_bytes());
        for (index, page) in below.iter().enumerate() {
            let at = PAGE - 5 * (index + 1);
            above[12 + 2 * index..14 + 2 * index].copy_from_slice(&(at as u16).to_be_bytes());
            above[at..at + 4].copy_from_slice(&page.to_be_bytes());
            above[at + 4] = index as u8 + 1;
        }
        bytes
    }

    /// The same in blocks: a line that is free stands between the others, and
    /// behind the last one what was there of a package that is gone.
    pub fn blocks(rows: &[Vec<u8>]) -> Vec<u8> {
        const PAGE: usize = 4096;
        let words = |four: [u32; 4]| four.map(u32::to_le_bytes).concat();
        let word = |text: &[u8; 4]| u32::from_le_bytes(*text);
        let mut lines = words([word(b"RpmP"), 0, 7, 1]);
        lines.extend(words([rows.len() as u32 + 1, 0, 0, 0]));
        let mut behind = Vec::new();
        for (index, row) in rows.iter().enumerate() {
            let own = index as u32 + 1;
            let mut one = words([word(b"BlbS"), own, 7, row.len() as u32]);
            one.extend_from_slice(row);
            while !(one.len() + 12).is_multiple_of(16) {
                one.push(0);
            }
            one.extend([0; 4]);
            one.extend((row.len() as u32).to_le_bytes());
            one.extend(b"BlbE");
            let first = (PAGE + behind.len()) / 16;
            lines.extend(words([
                word(b"Slot"),
                own,
                first as u32,
                one.len() as u32 / 16,
            ]));
            lines.extend(words([word(b"Slot"), 0, 0, 0]));
            behind.extend(one);
        }
        while lines.len() < PAGE {
            lines.extend(words([word(b"Slot"), 0, 0, 0]));
        }
        [lines, behind, b"BlbSgone".to_vec()].concat()
    }

    const DATABASE: &str = "/usr/lib/sysimage/rpm/rpmdb.sqlite";

    fn read_of(bytes: &[u8]) -> Found<Vec<Head>> {
        let little = Little::new();
        little.file(DATABASE, 0o644, bytes);
        read(&little.tree)
    }

    #[test]
    fn packages_and_their_files_are_read() {
        let many: Vec<String> = (0..200).map(|n| format!("/usr/share/many/{n}")).collect();
        let many: Vec<_> = many
            .iter()
            .map(|path| (&path[..], 0o644, "root", "root"))
            .collect();
        let rows = [
            package("sudo", &[("/usr/bin/sudo", 0o4755, "root", "wheel")]),
            package("gpg-pubkey", &[]),
            package("many", &many),
            package("log", &[("~/var/log/x", 0o600, "root", "root")]),
        ];
        let Found::There(heads) = read_of(&database(&rows)) else {
            panic!("it was not read");
        };
        let names: Vec<&str> = heads.iter().map(|head| &head.name[..]).collect();
        assert_eq!(names, ["sudo", "many", "log"]);
        assert_eq!(heads[0].version, "1.2-3");
        let rights = Some((0o4755, "root".to_string(), "wheel".to_string()));
        let sudo = File {
            path: b"/usr/bin/sudo".to_vec(),
            rights,
            is_capable: false,
        };
        assert_eq!(heads[0].files, [sudo]);
        assert_eq!(heads[1].files.len(), 200);
        assert_eq!(heads[1].files[199].path, b"/usr/share/many/199");
        assert_eq!(heads[2].files[0].rights, None);
    }

    /// The same packages, whichever of the two forms they stand in.
    #[test]
    fn a_database_in_blocks_says_the_same() {
        const PLACE: &str = "/var/lib/rpm/Packages.db";
        let rows = [
            package("sudo", &[("/usr/bin/sudo", 0o4755, "root", "wheel")]),
            package("gpg-pubkey", &[]),
            package("iputils", &[("/usr/bin/ping", 0o755, "root", "root")]),
            package("none", &[]),
        ];
        let read_of_blocks = |bytes: &[u8]| {
            let little = Little::new();
            little.file(PLACE, 0o644, bytes);
            read(&little.tree)
        };
        let whole = blocks(&rows);
        let found = read_of_blocks(&whole);
        assert_eq!(found, read_of(&database(&rows)));
        assert!(matches!(&found, Found::There(heads) if heads.len() == 3));
        assert_eq!(read_of_blocks(&blocks(&[])), Found::Absent);
        // What is cut off is not taken for fewer packages.
        for end in (4..whole.len() - 8).step_by(37) {
            let found = read_of_blocks(&whole[..end]);
            assert!(matches!(found, Found::Unread(_)), "{end}: {found:?}");
        }
        for at in (0..200).chain(4096..whole.len()) {
            for byte in [0, 1, 0x7f, 0xff] {
                let mut other = whole.clone();
                other[at] = byte;
                let _ = read_of_blocks(&other);
            }
        }
        // Two lines for the same blocks many times over.
        let mut often = whole.clone();
        let line = often[32..48].to_vec();
        for at in (48..4096).step_by(16) {
            often[at..at + 16].copy_from_slice(&line);
        }
        assert!(matches!(read_of_blocks(&often), Found::Unread(_)));
        assert!(matches!(
            read_of_blocks(b"something else"),
            Found::Unread(why) if why.contains("a form that is not read here")
        ));
    }

    #[test]
    fn an_empty_database_is_none() {
        assert_eq!(read_of(&database(&[])), Found::Absent);
        let little = Little::new();
        assert_eq!(read(&little.tree), Found::Absent);
        little.file(DATABASE, 0o644, database(&[])).file(
            &format!("{DATABASE}-wal"),
            0o644,
            "not written back",
        );
        assert!(matches!(read(&little.tree), Found::Unread(why) if why.contains("beside")));
    }

    /// Somebody's claims, all of them: whatever they are, there is an end, and
    /// what cannot be read is not taken for an empty one.
    #[test]
    fn a_damaged_database_is_unread() {
        let rows = [
            package("a", &[("/a", 0o644, "root", "root")]),
            package("b", &[]),
        ];
        let whole = database(&rows);
        for end in (100..whole.len()).step_by(7) {
            assert!(matches!(read_of(&whole[..end]), Found::Unread(_)), "{end}");
        }
        for at in 0..whole.len() {
            for byte in [0, 1, 0x05, 0x0d, 0x7f, 0xff] {
                let mut other = whole.clone();
                other[at] = byte;
                let _ = read_of(&other);
            }
        }
        // A page that is its own next one.
        let mut round = whole.clone();
        round[512 + 8..512 + 12].copy_from_slice(&2u32.to_be_bytes());
        assert!(matches!(read_of(&round), Found::Unread(_)));
        let little = Little::new();
        little.file("/var/lib/rpm/Packages", 0o644, "something older");
        assert!(
            matches!(read(&little.tree), Found::Unread(why) if why.contains("a form that is not read here"))
        );
    }
}
