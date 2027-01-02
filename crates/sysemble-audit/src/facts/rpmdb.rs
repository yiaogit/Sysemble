//! rpm's database: which packages it has, and what each says of its files.
//!
//! Most of them are an SQLite file with one table that matters, `Packages`.
//! Each row is the head of one package: two lengths, a list of what is in it,
//! and the values. Others have the same heads in blocks of a file of rpm's own,
//! `Packages.db`. Before that all had a hash table of Berkeley DB, `Packages`, and
//! the systems that are kept up for ten years still have. An empty database is
//! no database: `rpm` makes one wherever it is started, also when it only looks
//! at somebody else's system.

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
            let is_in_blocks = file.read_exact_at(&mut begin, 0).is_ok() && begin == OF_BLOCKS;
            let found = match HashTable::of(&file, size) {
                _ if is_in_blocks => in_blocks(&file, size),
                Some(mut table) => table.heads(),
                None => {
                    return unread(&format!(
                        "its database (`{}`) has a form that is not read here",
                        shown(&join(place, name))
                    ));
                }
            };
            match found {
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

/// A hash table of Berkeley DB, as far as it takes to go through all that is in
/// it (`dbinc/db_page.h` of its sources says where what stands). The file is
/// made of pages. The first one says how many buckets there are and where their
/// first pages lie, and a bucket goes on in the page that its last one names. In
/// a page stand a key and what belongs to it in turns; what has no room there
/// lies in a chain of other pages. All numbers have the lowest byte in front, or
/// all the highest: as the machine had it that made the file.
struct HashTable<'a> {
    file: &'a Reading<'a>,
    big: bool,
    page: usize,
    /// How many pages may still be read: each is there for one thing only.
    left: u64,
    /// The last bucket, where each group of them begins, and how many keys there
    /// are in all.
    last: usize,
    groups: Vec<usize>,
    keys: usize,
}

impl HashTable<'_> {
    const MAGIC: usize = 0x06_1561;
    /// The versions of the form that have all this at the same places. 9 is what
    /// was tried with files that others made.
    const VERSIONS: std::ops::RangeInclusive<usize> = 7..=10;
    /// What a page is, and what stands in one.
    const NOTHING: u8 = 0;
    const UNSORTED: u8 = 2;
    const OVERFLOW: u8 = 7;
    const FIRST: u8 = 8;
    const SORTED: u8 = 13;
    const HERE: u8 = 1;
    const ELSEWHERE: u8 = 3;
    /// Before the first thing that stands in a page.
    const HEAD: usize = 26;

    /// `None` when it is no such table, or one with parts that are not read
    /// here: checksums of the pages, or pages that are encrypted.
    fn of<'a>(file: &'a Reading<'a>, size: u64) -> Option<HashTable<'a>> {
        let mut head = [0; 224];
        file.read_exact_at(&mut head, 0).ok()?;
        let big = long(&head, 12)? == Self::MAGIC;
        let mut table = HashTable {
            file,
            big,
            page: 0,
            left: 0,
            last: 0,
            groups: Vec::new(),
            keys: 0,
        };
        let number = |at| table.long(&head, at);
        let is_known = number(12)? == Self::MAGIC
            && Self::VERSIONS.contains(&number(16)?)
            && [head[24], head[25], head[26] & 1] == [0, Self::FIRST, 0];
        let page = number(20)?;
        if !is_known || !(512..=65536).contains(&page) || !page.is_power_of_two() {
            return None;
        }
        let (last, keys) = (number(72)?, number(88)?);
        let groups = (0..32).map(|group| number(96 + 4 * group));
        let groups = groups.collect::<Option<Vec<usize>>>()?;
        table.page = page;
        table.left = size / page as u64;
        (table.last, table.groups, table.keys) = (last, groups, keys);
        Some(table)
    }

    fn short(&self, bytes: &[u8], at: usize) -> Option<usize> {
        let two = bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(usize::from(match self.big {
            true => u16::from_be_bytes(two),
            false => u16::from_le_bytes(two),
        }))
    }

    fn long(&self, bytes: &[u8], at: usize) -> Option<usize> {
        let four = bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(match self.big {
            true => u32::from_be_bytes(four) as usize,
            false => u32::from_le_bytes(four) as usize,
        })
    }

    /// A page, which has its own number in it.
    fn page(&mut self, number: usize) -> Option<Vec<u8>> {
        self.left = self.left.checked_sub(1)?;
        let mut bytes = vec![0; self.page];
        let at = (number as u64).checked_mul(self.page as u64)?;
        self.file.read_exact_at(&mut bytes, at).ok()?;
        let is_it = self.long(&bytes, 8)? == number;
        // One that was made with others and is not in use yet is empty.
        (is_it || bytes.iter().all(|byte| *byte == 0)).then_some(bytes)
    }

    /// What lies in the chain of pages that begins with this one.
    fn chain(&mut self, first: usize, length: usize) -> Option<Vec<u8>> {
        if length > HEAD_MAX {
            return None;
        }
        let (mut all, mut next) = (Vec::new(), first);
        while next != 0 {
            let page = self.page(next)?;
            let here = self.short(&page, 22)?;
            if page[25] != Self::OVERFLOW || here > length - all.len() {
                return None;
            }
            all.extend_from_slice(page.get(Self::HEAD..Self::HEAD + here)?);
            next = self.long(&page, 16)?;
        }
        (all.len() == length).then_some(all)
    }

    /// Everything in a page of a bucket: keys, and behind each what belongs to
    /// it. The first one stands at the end of the page, and each of the others in
    /// front of the one before.
    fn things(&mut self, page: &[u8]) -> Option<Vec<Vec<u8>>> {
        let (mut things, mut end) = (Vec::new(), page.len());
        for index in 0..self.short(page, 20)? {
            let at = self.short(page, Self::HEAD + 2 * index)?;
            let thing = page.get(at..end)?;
            end = at;
            things.push(match *thing.first()? {
                Self::HERE => thing[1..].to_vec(),
                Self::ELSEWHERE => {
                    let (first, length) = (self.long(thing, 4)?, self.long(thing, 8)?);
                    self.chain(first, length)?
                }
                // Several for one key, which rpm never has here.
                _ => return None,
            });
        }
        things.len().is_multiple_of(2).then_some(things)
    }

    fn heads(&mut self) -> Option<Vec<Head>> {
        let (mut heads, mut room, mut keys) = (Vec::new(), PATHS_MAX, 0);
        for bucket in 0..=self.last {
            // Groups of buckets were added when there were too few: one, one
            // more, two more, four more.
            let group = (bucket + 1).next_power_of_two().trailing_zeros();
            let mut next = bucket.checked_add(*self.groups.get(group as usize)?)?;
            while next != 0 {
                let page = self.page(next)?;
                if ![Self::NOTHING, Self::UNSORTED, Self::SORTED].contains(&page[25]) {
                    return None;
                }
                for [key, value] in self.things(&page)?.as_chunks().0 {
                    keys += 1;
                    // Under the number 0 stands which one was given last.
                    if key.iter().all(|byte| *byte == 0) {
                        continue;
                    }
                    let head = head(value, &mut room)?;
                    if head.name != "gpg-pubkey" {
                        heads.push(head);
                    }
                }
                next = self.long(&page, 16)?;
            }
        }
        // A page that was wiped looks like one that is not in use yet.
        (keys >= self.keys).then_some(heads)
    }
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

    /// The same in a hash table with three buckets, in pages of `page` bytes. The
    /// second bucket has two pages, and the third one, which would have a page of
    /// its own behind a fourth, is not in use yet. A page that was given back
    /// lies between the others.
    pub fn hash_table(rows: &[Vec<u8>], page: usize, big: bool) -> Vec<u8> {
        let short = |value: usize| match big {
            true => (value as u16).to_be_bytes(),
            false => (value as u16).to_le_bytes(),
        };
        let long = |value: usize| match big {
            true => (value as u32).to_be_bytes(),
            false => (value as u32).to_le_bytes(),
        };
        let blank = |number: usize, kind: u8| {
            let mut bytes = vec![0; page];
            bytes[8..12].copy_from_slice(&long(number));
            bytes[25] = kind;
            bytes
        };
        // The first one, buckets 1 and 2, buckets 3 and 4, and one that is free.
        let mut pages = vec![blank(0, 8), blank(1, 13), blank(2, 2)];
        pages.extend([vec![0; page], vec![0; page], blank(5, 0)]);
        // The second page of the second bucket.
        pages.push(blank(6, 2));
        pages[2][16..20].copy_from_slice(&long(6));
        let last_given = (vec![0; 4], long(rows.len()).to_vec());
        let numbered = rows.iter().zip(1..);
        let pairs = numbered.map(|(row, number)| (long(number).to_vec(), row.clone()));
        for (index, (key, value)) in [last_given].into_iter().chain(pairs).enumerate() {
            let on = [1, 2, 6][index % 3];
            for thing in [key, value] {
                let thing = if thing.len() < page / 8 {
                    [&[1][..], &thing].concat()
                } else {
                    let (first, room) = (pages.len(), page - 26);
                    let parts = thing.chunks(room);
                    let count = parts.len();
                    for (index, part) in parts.enumerate() {
                        let mut more = blank(first + index, 7);
                        if index + 1 < count {
                            more[16..20].copy_from_slice(&long(first + index + 1));
                        }
                        more[20..22].copy_from_slice(&short(1));
                        more[22..24].copy_from_slice(&short(part.len()));
                        more[26..26 + part.len()].copy_from_slice(part);
                        pages.push(more);
                    }
                    [&[3, 0, 0, 0][..], &long(first), &long(thing.len())].concat()
                };
                let bytes = &mut pages[on];
                let number = |bytes: &[u8], at: usize| {
                    let two = bytes[at..at + 2].try_into().unwrap();
                    usize::from(match big {
                        true => u16::from_be_bytes(two),
                        false => u16::from_le_bytes(two),
                    })
                };
                let count = number(bytes, 20);
                let end = match count {
                    0 => page,
                    _ => number(bytes, 24 + 2 * count),
                };
                let at = end - thing.len();
                assert!(at > 28 + 2 * count, "the page is full");
                bytes[at..end].copy_from_slice(&thing);
                bytes[26 + 2 * count..28 + 2 * count].copy_from_slice(&short(at));
                bytes[20..22].copy_from_slice(&short(count + 1));
                bytes[22..24].copy_from_slice(&short(at));
            }
        }
        let last = pages.len() - 1;
        let head = &mut pages[0];
        for (at, value) in [
            (12, 0x06_1561),
            (16, 9),
            (20, page),
            (28, 5),
            (32, last),
            (72, 2),
            (76, 3),
            (80, 1),
            (88, rows.len() + 1),
            (96, 1),
            (100, 1),
            (104, 1),
        ] {
            head[at..at + 4].copy_from_slice(&long(value));
        }
        pages.concat()
    }

    const DATABASE: &str = "/usr/lib/sysimage/rpm/rpmdb.sqlite";
    const OLDER: &str = "/var/lib/rpm/Packages";

    fn read_older(bytes: &[u8]) -> Found<Vec<Head>> {
        let little = Little::new();
        little.file(OLDER, 0o644, bytes);
        read(&little.tree)
    }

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

    fn some_packages() -> Vec<Vec<u8>> {
        let many: Vec<String> = (0..300).map(|n| format!("/usr/share/many/{n}")).collect();
        let many: Vec<_> = many
            .iter()
            .map(|path| (&path[..], 0o644, "root", "root"))
            .collect();
        vec![
            package("sudo", &[("/usr/bin/sudo", 0o4755, "root", "wheel")]),
            package("gpg-pubkey", &[]),
            package("many", &many),
            package("iputils", &[("/usr/bin/ping", 0o755, "root", "root")]),
            package("none", &[]),
        ]
    }

    #[test]
    fn an_older_database_says_the_same() {
        let rows = some_packages();
        let sorted = |found: Found<Vec<Head>>| {
            let Found::There(mut heads) = found else {
                panic!("it was not read: {found:?}");
            };
            heads.sort_by(|a, b| a.name.cmp(&b.name));
            heads
        };
        let wanted = sorted(read_of(&database(&rows)));
        assert_eq!(wanted.len(), 4);
        for page in [512, 4096, 65536] {
            for big in [false, true] {
                let whole = hash_table(&rows, page, big);
                assert_eq!(sorted(read_older(&whole)), wanted, "{page}, {big}");
            }
        }
        assert_eq!(read_older(&hash_table(&[], 512, false)), Found::Absent);
    }

    #[test]
    fn an_older_database_that_is_damaged_is_unread() {
        const PAGE: usize = 512;
        let whole = hash_table(&some_packages(), PAGE, false);
        let unread = |bytes: &[u8], what: &str| {
            let found = read_older(bytes);
            match found {
                Found::Unread(why) => why,
                Found::There(heads) => panic!("{what}: {} packages", heads.len()),
                Found::Absent => panic!("{what}: none"),
            }
        };
        for end in (1..whole.len()).step_by(61) {
            unread(&whole[..end], &format!("cut off at {end}"));
        }
        let with = |at: usize, value: &[u8]| {
            let mut other = whole.clone();
            other[at..at + value.len()].copy_from_slice(value);
            other
        };
        let four = |value: u32| value.to_le_bytes();
        // Where a chain of more than one page begins.
        let goes_on = |page: &[u8]| page[25] == 7 && page[16..20] != [0; 4];
        let first = whole.chunks(PAGE).position(goes_on).unwrap();
        for (what, other) in [
            (
                "a bucket that is its own next page",
                with(2 * PAGE + 16, &four(2)),
            ),
            (
                "two pages that name each other",
                with(6 * PAGE + 16, &four(2)),
            ),
            (
                "a bucket that goes on behind the end",
                with(6 * PAGE + 16, &four(9999)),
            ),
            (
                "a chain that goes round",
                with((first + 1) * PAGE + 16, &four(first as u32)),
            ),
            ("a chain that breaks off", with(first * PAGE + 16, &four(0))),
            (
                "a chain that leads to a bucket",
                with(first * PAGE + 16, &four(1)),
            ),
            (
                "a page that says to hold more than it can",
                with(first * PAGE + 22, &[0xff; 2]),
            ),
            ("a page with another number", with(6 * PAGE + 8, &four(7))),
            (
                "a thing that begins behind its page",
                with(PAGE + 26, &[0xff; 2]),
            ),
            (
                "more things than there is room for",
                with(PAGE + 20, &[0xff; 2]),
            ),
            ("a key without anything", with(PAGE + 20, &[1, 0])),
            ("a bucket that was wiped", with(6 * PAGE, &[0; PAGE])),
            ("more buckets than pages", with(72, &four(u32::MAX))),
            ("a group that begins nowhere", with(100, &four(u32::MAX))),
        ] {
            let why = unread(&other, what);
            assert!(why.contains("damaged"), "{what}: {why}");
        }
        for (what, other) in [
            ("a later version", with(16, &four(11))),
            ("a page of no size", with(20, &four(0))),
            ("a page of an odd size", with(20, &four(1000))),
            ("encrypted", with(24, &[1])),
            ("with checksums", with(26, &[1])),
            ("a tree and no hash table", with(12, &four(0x05_3162))),
        ] {
            let why = unread(&other, what);
            assert!(
                why.contains("a form that is not read here"),
                "{what}: {why}"
            );
        }
        let small = hash_table(&some_packages()[3..], PAGE, false);
        // Between the third page and the seventh one nothing is in use.
        for at in (0..3 * PAGE).chain(6 * PAGE..small.len()) {
            for byte in [0, 3, 7, 0xff] {
                let mut other = small.clone();
                other[at] = byte;
                let _ = read_older(&other);
            }
        }
    }

    /// Of a file that Berkeley DB itself wrote, with pages of every size and in
    /// both orders.
    #[test]
    #[ignore = "needs db_load, which not every machine has"]
    fn what_berkeley_db_itself_makes_is_read() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
        // So many that the table grows, and some of them without files.
        let mut rows = some_packages();
        for number in 0..400 {
            let path = format!("/opt/{number}/file");
            let files = [(&path[..], 0o644, "root", "root")];
            let files = &files[..usize::from(number % 5 != 0)];
            rows.push(package(&format!("package{number}"), files));
        }
        let dir = std::env::temp_dir().join(format!("sysemble-bdb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for page in [512, 1024, 4096, 65536] {
            for order in [1234, 4321] {
                let mut text = format!(
                    "VERSION=3\nformat=bytevalue\ntype=hash\ndb_lorder={order}\ndb_pagesize={page}\nHEADER=END\n"
                );
                text.push_str(&format!(" {}\n {}\n", hex(&[0; 4]), hex(&[9, 9, 0, 0])));
                for (row, number) in rows.iter().zip(1u32..) {
                    text.push_str(&format!(" {}\n {}\n", hex(&number.to_le_bytes()), hex(row)));
                }
                text.push_str("DATA=END\n");
                let file = dir.join(format!("{page}-{order}"));
                let mut load = Command::new("db_load")
                    .arg(&file)
                    .stdin(Stdio::piped())
                    .spawn()
                    .unwrap();
                load.stdin
                    .take()
                    .unwrap()
                    .write_all(text.as_bytes())
                    .unwrap();
                assert!(load.wait().unwrap().success());
                let Found::There(heads) = read_older(&std::fs::read(&file).unwrap()) else {
                    panic!("{page}, {order}: it was not read");
                };
                let mut names: Vec<&str> = heads.iter().map(|head| &head.name[..]).collect();
                names.sort_unstable();
                names.dedup();
                assert_eq!(names.len(), rows.len() - 1, "{page}, {order}");
                let many = heads.iter().find(|head| head.name == "many").unwrap();
                assert_eq!(many.files.len(), 300);
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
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
