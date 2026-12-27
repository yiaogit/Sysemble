//! What an ELF file says about how it is loaded: for which processor it is,
//! what loads it, which libraries it needs and where it looks for them, and
//! which protections it was built with.
//!
//! Every length and place in the file is somebody's claim. All of them are
//! held against what is there, and a file that does not add up is damaged,
//! never a panic.

pub(crate) mod make;
#[cfg(test)]
mod tests;

use crate::tree::Reading;

pub(crate) const MAGIC: &[u8; 4] = b"\x7fELF";

pub(crate) const X86: u16 = 3;
pub(crate) const ARM: u16 = 40;
pub(crate) const X86_64: u16 = 62;
pub(crate) const AARCH64: u16 = 183;
pub(crate) const RISCV: u16 = 243;

/// No name or path in a file is longer.
const STRING_MAX: usize = 4096;
/// The kernel loads nothing that has more parts, and of longer lists the rest
/// is left out.
const MANY: usize = 4096;

/// Bytes that are read here and there.
pub(crate) trait Bytes {
    fn length(&self) -> u64;
    /// As many as there are from `at` on, up to the length of `into`.
    fn fill(&self, at: u64, into: &mut [u8]) -> usize;

    /// Exactly these, or nothing.
    fn take(&self, at: u64, length: usize) -> Option<Vec<u8>> {
        let end = at.checked_add(length as u64)?;
        if end > self.length() {
            return None;
        }
        let mut bytes = vec![0; length];
        (self.fill(at, &mut bytes) == length).then_some(bytes)
    }
}

impl Bytes for [u8] {
    fn length(&self) -> u64 {
        self.len() as u64
    }

    fn fill(&self, at: u64, into: &mut [u8]) -> usize {
        let from = usize::try_from(at).map_or(&[][..], |at| self.get(at..).unwrap_or_default());
        let length = from.len().min(into.len());
        into[..length].copy_from_slice(&from[..length]);
        length
    }
}

/// An open file, and its beginning, which nearly everything asked for is in.
pub(crate) struct OnDisk<'a> {
    pub file: &'a Reading<'a>,
    pub length: u64,
    pub head: &'a [u8],
}

impl Bytes for OnDisk<'_> {
    fn length(&self) -> u64 {
        self.length
    }

    fn fill(&self, at: u64, into: &mut [u8]) -> usize {
        if at.saturating_add(into.len() as u64) <= self.head.len() as u64 {
            return self.head.fill(at, into);
        }
        let mut done = 0;
        while done < into.len() {
            let from = at.saturating_add(done as u64);
            match self.file.read_at(&mut into[done..], from) {
                Ok(0) | Err(_) => break,
                Ok(read) => done += read,
            }
        }
        done
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// Compiled, not linked: kernel modules, parts of programs.
    Part,
    /// Always loaded at the same address.
    Fixed,
    /// Loaded anywhere: libraries, and programs built that way.
    Anywhere,
    /// Nothing that is started: what was in the memory of one, or what only a
    /// debugger wants of one.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stack {
    /// The file does not say.
    Unsaid,
    ForData,
    ForCode,
}

/// A version of another library's symbols it cannot start without.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub library: Vec<u8>,
    pub version: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Elf {
    /// 64 bits, not 32.
    pub wide: bool,
    pub big_endian: bool,
    pub machine: u16,
    pub class: Class,
    /// What loads it; none for a static program and for a library.
    pub interpreter: Option<Vec<u8>>,
    /// It is linked with libraries, or can be.
    pub dynamic: bool,
    pub needed: Vec<Vec<u8>>,
    pub soname: Option<Vec<u8>>,
    pub rpath: Option<Vec<u8>>,
    pub runpath: Option<Vec<u8>>,
    /// It says itself that it is a program although it is loaded anywhere.
    pub says_program: bool,
    pub only_named_paths: bool,
    pub stack: Stack,
    /// What the loader fills in cannot be changed afterwards.
    pub relro: bool,
    /// All functions are looked up at the start, so that holds for all.
    pub bind_now: bool,
    pub wanted: Vec<Wanted>,
    /// The versions of its own symbols.
    pub offers: Vec<Vec<u8>>,
    /// More stands in these lists than is read.
    pub cut: bool,
}

struct Reader<'a, B: Bytes + ?Sized> {
    bytes: &'a B,
    wide: bool,
    big: bool,
}

impl<B: Bytes + ?Sized> Reader<'_, B> {
    fn number(&self, from: &[u8], at: usize, width: usize) -> u64 {
        let Some(digits) = from.get(at..at + width) else {
            return 0;
        };
        let add = |sum: u64, byte: &u8| (sum << 8) | u64::from(*byte);
        if self.big {
            digits.iter().fold(0, add)
        } else {
            digits.iter().rev().fold(0, add)
        }
    }

    /// An address or a length: as wide as the file's class.
    fn word(&self, from: &[u8], at: usize) -> u64 {
        self.number(from, at, if self.wide { 8 } else { 4 })
    }
}

struct Segment {
    kind: u32,
    flags: u32,
    offset: u64,
    address: u64,
    length: u64,
}

const LOAD: u32 = 1;
const DYNAMIC: u32 = 2;
const INTERPRETER: u32 = 3;
const GNU_STACK: u32 = 0x6474_e551;
const GNU_RELRO: u32 = 0x6474_e552;

impl Elf {
    /// Read a file that begins with [`MAGIC`]; otherwise what is wrong with
    /// it.
    pub fn read<B: Bytes + ?Sized>(bytes: &B) -> Result<Elf, &'static str> {
        const SHORT: &str = "it ends before its headers do";
        const OUTSIDE: &str = "its headers point outside of the file";
        let ident = bytes.take(0, 20).ok_or(SHORT)?;
        let reader = Reader {
            bytes,
            wide: match ident[4] {
                1 => false,
                2 => true,
                _ => return Err("it is neither for 32 nor for 64 bits"),
            },
            big: match ident[5] {
                1 => false,
                2 => true,
                _ => return Err("it does not say in which order its bytes are"),
            },
        };
        let head = bytes
            .take(0, if reader.wide { 64 } else { 52 })
            .ok_or(SHORT)?;
        let mut elf = Elf {
            wide: reader.wide,
            big_endian: reader.big,
            machine: reader.number(&head, 18, 2) as u16,
            class: match reader.number(&head, 16, 2) {
                1 => Class::Part,
                2 => Class::Fixed,
                3 => Class::Anywhere,
                _ => Class::Other,
            },
            interpreter: None,
            dynamic: false,
            needed: Vec::new(),
            soname: None,
            rpath: None,
            runpath: None,
            says_program: false,
            only_named_paths: false,
            stack: Stack::Unsaid,
            relro: false,
            bind_now: false,
            wanted: Vec::new(),
            offers: Vec::new(),
            cut: false,
        };
        if matches!(elf.class, Class::Part | Class::Other) {
            return Ok(elf);
        }
        if reader.is_for_a_debugger(&head) {
            elf.class = Class::Other;
            return Ok(elf);
        }
        let (table, size, count) = if reader.wide {
            (reader.word(&head, 32), 56, reader.number(&head, 56, 2))
        } else {
            (reader.word(&head, 28), 32, reader.number(&head, 44, 2))
        };
        match count as usize {
            0 => return Err("it says nothing about how it is loaded"),
            1..=MANY => {}
            _ => return Err("it has more parts than the kernel loads"),
        }
        let table = bytes.take(table, size * count as usize).ok_or(OUTSIDE)?;
        let segments: Vec<Segment> = table
            .chunks_exact(size)
            .map(|entry| reader.segment(entry))
            .collect();
        for segment in &segments {
            match segment.kind {
                LOAD => {
                    let end = segment.offset.checked_add(segment.length);
                    if end.is_none_or(|end| end > bytes.length()) {
                        return Err("it is cut short: a part it loads is not there");
                    }
                }
                INTERPRETER => {
                    let length = usize::try_from(segment.length)
                        .ok()
                        .filter(|length| *length <= STRING_MAX)
                        .ok_or(OUTSIDE)?;
                    let mut path = bytes.take(segment.offset, length).ok_or(OUTSIDE)?;
                    path.truncate(path.iter().position(|b| *b == 0).unwrap_or(path.len()));
                    elf.interpreter = Some(path);
                }
                GNU_STACK => {
                    elf.stack = if segment.flags & 1 == 0 {
                        Stack::ForData
                    } else {
                        Stack::ForCode
                    };
                }
                GNU_RELRO => elf.relro = true,
                _ => {}
            }
        }
        if let Some(segment) = segments.iter().find(|segment| segment.kind == DYNAMIC) {
            // Kept apart from the program, a table can be empty.
            if segment.length > 0 {
                reader
                    .dynamic(segment, &segments, &mut elf)
                    .ok_or("its list of libraries points outside of the file")?;
            }
        }
        Ok(elf)
    }

    /// A library, as far as the file says: something is linked with it.
    pub fn is_library(&self) -> bool {
        self.class == Class::Anywhere
            && !self.says_program
            && (self.interpreter.is_none() || self.soname.is_some())
    }
}

impl<B: Bytes + ?Sized> Reader<'_, B> {
    /// Whether it is what was taken out of a program for a debugger, and kept
    /// beside it or in a directory of its own (`objcopy --only-keep-debug`):
    /// the sections with code are named, and nothing is in them.
    fn is_for_a_debugger(&self, head: &[u8]) -> bool {
        const LOADED_AND_RUN: u64 = 2 | 4;
        const EMPTY: u64 = 8;
        let (table, size, count) = match self.wide {
            true => (self.word(head, 40), 64, self.number(head, 60, 2)),
            false => (self.word(head, 32), 40, self.number(head, 48, 2)),
        };
        let table = self.bytes.take(table, size * (count as usize).min(MANY));
        let table = table.unwrap_or_default();
        let with_code = |one: &&[u8]| self.word(one, 8) & LOADED_AND_RUN == LOADED_AND_RUN;
        let mut code = table.chunks_exact(size).filter(with_code).peekable();
        code.peek().is_some() && code.all(|one| self.number(one, 4, 4) == EMPTY)
    }

    fn segment(&self, entry: &[u8]) -> Segment {
        let (flags, offset, address, length) = if self.wide {
            (4, 8, 16, 32)
        } else {
            (24, 4, 8, 16)
        };
        Segment {
            kind: self.number(entry, 0, 4) as u32,
            flags: self.number(entry, flags, 4) as u32,
            offset: self.word(entry, offset),
            address: self.word(entry, address),
            length: self.word(entry, length),
        }
    }

    fn dynamic(&self, table: &Segment, segments: &[Segment], elf: &mut Elf) -> Option<()> {
        let size = if self.wide { 16 } else { 8 };
        let length = usize::try_from(table.length).ok()?;
        let most = size * MANY * 4;
        let table = self.bytes.take(table.offset, length.min(most))?;
        (elf.dynamic, elf.cut) = (true, length > most);
        // Where in the file something is that is told by its address.
        let place = |address: u64| {
            segments
                .iter()
                .filter(|segment| segment.kind == LOAD)
                .find(|segment| {
                    address >= segment.address && address - segment.address < segment.length
                })
                .and_then(|segment| segment.offset.checked_add(address - segment.address))
        };
        let (mut needed, mut soname, mut rpath, mut runpath) = (Vec::new(), None, None, None);
        let (mut strings, mut strings_length) = (0, 0);
        let (mut wanted, mut offers) = ((0, 0), (0, 0));
        for entry in table.chunks_exact(size) {
            let value = self.word(entry, size / 2);
            match self.word(entry, 0) {
                0 => break,
                1 if needed.len() < MANY => needed.push(value),
                1 => elf.cut = true,
                5 => strings = value,
                10 => strings_length = value,
                14 => soname = Some(value),
                15 => rpath = Some(value),
                24 => elf.bind_now = true,
                29 => runpath = Some(value),
                30 => elf.bind_now |= value & 0x8 != 0,
                0x6fff_fffb => {
                    elf.bind_now |= value & 0x1 != 0;
                    elf.only_named_paths = value & 0x800 != 0;
                    elf.says_program = value & 0x0800_0000 != 0;
                }
                0x6fff_fffe => wanted.0 = value,
                0x6fff_ffff => wanted.1 = value,
                0x6fff_fffc => offers.0 = value,
                0x6fff_fffd => offers.1 = value,
                _ => {}
            }
        }
        let strings = Strings::of(self.bytes, place(strings), strings_length);
        elf.needed = needed
            .into_iter()
            .map(|at| strings.at(at))
            .collect::<Option<_>>()?;
        elf.soname = soname.and_then(|at| strings.at(at));
        elf.rpath = rpath.map(|at| strings.at(at).ok_or(())).transpose().ok()?;
        elf.runpath = runpath
            .map(|at| strings.at(at).ok_or(()))
            .transpose()
            .ok()?;
        elf.cut |= wanted.1.max(offers.1) > MANY as u64;
        if wanted.1 > 0 {
            elf.wanted = self.wanted(place(wanted.0)?, wanted.1, &strings)?;
            elf.cut |= elf.wanted.len() >= MANY;
        }
        if offers.1 > 0 {
            elf.offers = self.offers(place(offers.0)?, offers.1, &strings)?;
        }
        Some(())
    }

    /// The versions it needs of others: for each library a list.
    fn wanted(&self, at: u64, count: u64, strings: &Strings<'_, B>) -> Option<Vec<Wanted>> {
        let mut found = Vec::new();
        let mut library = at;
        for _ in 0..count.min(MANY as u64) {
            let head = self.bytes.take(library, 16)?;
            let name = strings.at(self.number(&head, 4, 4))?;
            let mut one = library.checked_add(self.number(&head, 8, 4))?;
            for _ in 0..self.number(&head, 2, 2) {
                let entry = self.bytes.take(one, 16)?;
                // Marked weak: it starts without it.
                if self.number(&entry, 4, 2) & 2 == 0 && found.len() < MANY {
                    found.push(Wanted {
                        library: name.clone(),
                        version: strings.at(self.number(&entry, 8, 4))?,
                    });
                }
                match self.number(&entry, 12, 4) {
                    0 => break,
                    next => one = one.checked_add(next)?,
                }
            }
            match self.number(&head, 12, 4) {
                0 => break,
                next => library = library.checked_add(next)?,
            }
        }
        Some(found)
    }

    /// The versions it has itself.
    fn offers(&self, at: u64, count: u64, strings: &Strings<'_, B>) -> Option<Vec<Vec<u8>>> {
        let mut found = Vec::new();
        let mut one = at;
        for _ in 0..count.min(MANY as u64) {
            let head = self.bytes.take(one, 20)?;
            let name = self
                .bytes
                .take(one.checked_add(self.number(&head, 12, 4))?, 8)?;
            found.push(strings.at(self.number(&name, 0, 4))?);
            match self.number(&head, 16, 4) {
                0 => break,
                next => one = one.checked_add(next)?,
            }
        }
        Some(found)
    }
}

/// The names in the file. Read in one go unless there are very many.
struct Strings<'a, B: Bytes + ?Sized> {
    bytes: &'a B,
    at: Option<u64>,
    length: u64,
    whole: Option<Vec<u8>>,
}

impl<'a, B: Bytes + ?Sized> Strings<'a, B> {
    fn of(bytes: &'a B, at: Option<u64>, length: u64) -> Strings<'a, B> {
        let whole = at
            .filter(|_| length <= 256 * 1024)
            .and_then(|at| bytes.take(at, length as usize));
        Strings {
            bytes,
            at,
            length,
            whole,
        }
    }

    fn at(&self, offset: u64) -> Option<Vec<u8>> {
        if offset >= self.length {
            return None;
        }
        let mut read;
        let from = match &self.whole {
            Some(whole) => whole.get(offset as usize..)?,
            None => {
                let room = (self.length - offset).min(STRING_MAX as u64) as usize;
                read = vec![0; room];
                let done = self.bytes.fill(self.at?.checked_add(offset)?, &mut read);
                read.truncate(done);
                &read
            }
        };
        let end = from.iter().take(STRING_MAX).position(|b| *b == 0)?;
        Some(from[..end].to_vec())
    }
}

/// What `uname -m` puts out where programs with such a head run. With 32 bits it
/// has several names, and the kernel may have 64 all the same.
pub(crate) fn uname_of(head: &[u8]) -> Option<&'static str> {
    let is_little = match head.get(..6)? {
        [0x7f, b'E', b'L', b'F', 2, 1] => true,
        [0x7f, b'E', b'L', b'F', 2, 2] => false,
        _ => return None,
    };
    let number = [*head.get(18)?, *head.get(19)?];
    let machine = match is_little {
        true => u16::from_le_bytes(number),
        false => u16::from_be_bytes(number),
    };
    Some(match (machine, is_little) {
        (X86_64, _) => "x86_64",
        (AARCH64, true) => "aarch64",
        (AARCH64, false) => "aarch64_be",
        (RISCV, _) => "riscv64",
        (21, true) => "ppc64le",
        (21, false) => "ppc64",
        (22, _) => "s390x",
        (258, _) => "loongarch64",
        _ => return None,
    })
}

/// What a machine is called: as in a declaration where that has a name for it.
/// Which of ARM's versions with 32 bits a program is for its head does not say.
pub(crate) fn machine_name(machine: u16, wide: bool) -> String {
    match (machine, wide) {
        (X86_64, _) => "x86_64",
        (AARCH64, _) => "aarch64",
        (ARM, _) => "32-bit arm",
        (RISCV, true) => "riscv64",
        (RISCV, false) => "riscv32",
        (X86, _) => "i386",
        (8, _) => "mips",
        (20, _) => "powerpc",
        (21, _) => "powerpc64",
        (22, _) => "s390x",
        (2 | 18 | 43, _) => "sparc",
        (15, _) => "parisc",
        (42, _) => "superh",
        (258, _) => "loongarch64",
        (247, _) => "bpf",
        _ => return format!("machine {machine}"),
    }
    .to_string()
}
