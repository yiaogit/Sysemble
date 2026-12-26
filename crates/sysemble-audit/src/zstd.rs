//! What is packed with zstd (RFC 8878), unpacked: kernels often are.
//!
//! It is one frame or several, and each is a row of blocks of 128 KiB at most. A
//! block is bytes as they are, or one byte many times, or it is packed: then it
//! has some new bytes, the literals, and a list of sequences. A sequence says how
//! many of the literals come next, and how much of what came out before them
//! comes once more.
//!
//! What stands here is somebody's claim, too: nothing is read or written past an
//! end, and memory is taken for what comes out, not for what a head announces.
//! There are no dictionaries here, and nobody works out the check sum.

use std::io::{self, Read};

/// What a frame begins with.
pub(crate) const MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];
/// What something begins with that is passed over; its last four bits can be any.
const PASSED_OVER: u64 = 0x184d_2a50;

/// No block comes to more.
const BLOCK: usize = 128 * 1024;
/// So much is shown at once.
const PIECE: usize = 1024 * 1024;
/// How much is kept beyond the window, for it is moved only when this is full.
const BEYOND: usize = 4 * 1024 * 1024;
/// No kernel has so many blocks. Whoever makes that many wants to keep somebody
/// busy: a few bytes are enough for one that takes long and has nothing in it.
const MANY: usize = 1 << 18;

/// Shows what comes out of `input` piece by piece, until `see` has enough or
/// `most` bytes came out. A piece begins with the last `marked` bytes of the one
/// before it: `see` is told how many of its bytes have been seen. `None` for what
/// is damaged, or not packed like this: what came out until then has been shown.
pub(crate) fn through(
    input: &mut dyn Read,
    marked: usize,
    most: u64,
    see: &mut dyn FnMut(&[u8], usize) -> bool,
) -> Option<()> {
    let mut output = Output::new(marked, most, see);
    let done = frames(input, &mut output);
    if !output.is_enough && output.shown < output.bytes.len() {
        output.show();
    }
    done
}

/// One frame after the other. Behind the last one may stand something else: in a
/// kernel for x86 it is the length of what comes out.
fn frames(input: &mut dyn Read, output: &mut Output) -> Option<()> {
    let mut blocks = Box::new(Blocks::default());
    for at in 0..MANY {
        if output.is_full() {
            break;
        }
        match number(input, 4) {
            Some(magic) if magic == u64::from(u32::from_le_bytes(MAGIC)) => {
                blocks.frame(input, output)?
            }
            Some(magic) if magic & !15 == PASSED_OVER => {
                met("passed over", 0);
                let length = number(input, 4)?;
                let mut passed = Read::take(&mut *input, length);
                let passed = io::copy(&mut passed, &mut io::sink()).ok()?;
                (passed == length).then_some(())?;
            }
            _ if at == 0 => return None,
            _ => break,
        }
    }
    Some(())
}

/// The next `width` bytes as a number, the lowest one first.
fn number(input: &mut dyn Read, width: usize) -> Option<u64> {
    let mut bytes = [0; 8];
    input.read_exact(&mut bytes[..width]).ok()?;
    Some(u64::from_le_bytes(bytes))
}

/// What came out, as far back as it is needed.
struct Output<'a> {
    bytes: Vec<u8>,
    /// Where in there the frame begins, and how far back it reaches at most.
    frame: usize,
    window: usize,
    /// Up to here it has been shown.
    shown: usize,
    /// How much came out of all frames, and how much is wanted.
    came: u64,
    most: u64,
    marked: usize,
    see: &'a mut dyn FnMut(&[u8], usize) -> bool,
    is_enough: bool,
}

impl<'a> Output<'a> {
    fn new(marked: usize, most: u64, see: &'a mut dyn FnMut(&[u8], usize) -> bool) -> Output<'a> {
        Output {
            bytes: Vec::new(),
            frame: 0,
            window: 0,
            shown: 0,
            came: 0,
            most,
            marked,
            see,
            is_enough: false,
        }
    }

    fn is_full(&self) -> bool {
        self.is_enough || self.came >= self.most
    }

    fn show(&mut self) {
        let again = self.shown.min(self.marked);
        self.is_enough = (self.see)(&self.bytes[self.shown - again..], again);
        self.shown = self.bytes.len();
    }

    fn begin(&mut self, window: u64) -> Option<()> {
        // More than what is wanted is never kept.
        self.window = usize::try_from(window.min(self.most)).ok()?;
        self.frame = self.bytes.len();
        Some(())
    }

    /// Room for one more block. It grows with what comes out, up to the window
    /// and a little more; after that the oldest goes.
    fn make_room(&mut self) {
        let there = self.bytes.capacity();
        if there - self.bytes.len() >= BLOCK {
            return;
        }
        let larger = (2 * there.max(PIECE)).min(self.window + BEYOND);
        if larger >= self.bytes.len() + BLOCK {
            self.bytes.reserve_exact(larger - self.bytes.len());
            return;
        }
        let new = self.bytes.len() - self.shown + self.marked;
        let gone = self.bytes.len().saturating_sub(self.window.max(new));
        self.bytes.drain(..gone);
        self.frame = self.frame.saturating_sub(gone);
        self.shown -= gone;
    }

    /// Once more what came out `back` bytes ago. It can be longer than that:
    /// then it goes on with its own beginning.
    fn repeat(&mut self, back: usize, mut length: usize) -> Option<()> {
        let from = self.bytes.len().checked_sub(back)?;
        if back == 0 || back > self.window || from < self.frame {
            return None;
        }
        while length > 0 {
            let there = length.min(self.bytes.len() - from);
            self.bytes.extend_from_within(from..from + there);
            length -= there;
        }
        Some(())
    }
}

/// What the head of a frame says.
struct Head {
    /// How far back a sequence can reach.
    window: u64,
    /// How much comes out, where it says so.
    length: Option<u64>,
    has_sum: bool,
}

impl Head {
    fn read(input: &mut dyn Read) -> Option<Head> {
        let marks = number(input, 1)? as usize;
        // One bit has no meaning yet: whoever sets it wants something new.
        if marks & 8 != 0 {
            return None;
        }
        let is_whole = marks & 32 != 0;
        let window = if is_whole { 0 } else { number(input, 1)? };
        let dictionary = number(input, [0, 1, 2, 4][marks & 3])?;
        if dictionary != 0 {
            return None;
        }
        let length = match (marks >> 6, is_whole) {
            (0, false) => None,
            (0, true) => Some(number(input, 1)?),
            (1, _) => Some(number(input, 2)? + 256),
            (2, _) => Some(number(input, 4)?),
            _ => Some(number(input, 8)?),
        };
        met("window", usize::from(is_whole));
        met("length", length.is_some().into());
        let base = 1 << (10 + (window >> 3));
        let window = base + base / 8 * (window & 7);
        Some(Head {
            // Without one it reaches back to the beginning.
            window: length.filter(|_| is_whole).unwrap_or(window),
            length,
            has_sum: marks & 4 != 0,
        })
    }
}

/// What a block takes over from those before it in the same frame.
struct Blocks {
    tree: Tree,
    tables: [Table; 3],
    /// The last three distances, the newest first.
    distances: [usize; 3],
    literals: Vec<u8>,
    /// The block itself, and how many may still come in all frames.
    bytes: Vec<u8>,
    left: usize,
}

impl Default for Blocks {
    fn default() -> Blocks {
        Blocks {
            tree: Tree::default(),
            tables: [Table::new(); 3],
            distances: [1, 4, 8],
            literals: Vec::new(),
            bytes: Vec::new(),
            left: MANY,
        }
    }
}

impl Blocks {
    /// A frame, behind what it begins with.
    fn frame(&mut self, input: &mut dyn Read, output: &mut Output) -> Option<()> {
        let head = Head::read(input)?;
        self.tree.is_there = false;
        self.tables.iter_mut().for_each(|one| one.is_there = false);
        self.distances = [1, 4, 8];
        output.begin(head.window)?;
        let before = output.came;
        let mut is_last = false;
        while !is_last {
            self.left = self.left.checked_sub(1)?;
            let block = number(input, 3)?;
            is_last = block & 1 == 1;
            output.make_room();
            let from = output.bytes.len();
            let kind = (block >> 1) & 3;
            self.block(kind, (block >> 3) as usize, input, output)?;
            output.came += (output.bytes.len() - from) as u64;
            if output.bytes.len() - output.shown >= PIECE {
                output.show();
            }
            if output.is_full() {
                return Some(());
            }
        }
        if head.has_sum {
            met("check sum", 0);
            number(input, 4)?;
        }
        let is_so_long = |length| output.came - before == length;
        head.length.is_none_or(is_so_long).then_some(())
    }

    fn block(
        &mut self,
        kind: u64,
        size: usize,
        input: &mut dyn Read,
        output: &mut Output,
    ) -> Option<()> {
        // Neither the block nor what comes out of it is longer.
        let most = output.window.min(BLOCK);
        if size > most {
            return None;
        }
        met("block", kind as usize);
        // One byte stands for as many as the size says.
        self.bytes.resize(if kind == 1 { 1 } else { size }, 0);
        input.read_exact(&mut self.bytes).ok()?;
        match kind {
            0 => output.bytes.extend_from_slice(&self.bytes),
            1 => {
                let length = output.bytes.len() + size;
                output.bytes.resize(length, self.bytes[0]);
            }
            2 => return self.packed(most, output),
            _ => return None,
        }
        Some(())
    }

    /// A packed block: its literals, a table for each of the numbers in a
    /// sequence, and the sequences.
    fn packed(&mut self, most: usize, output: &mut Output) -> Option<()> {
        let bytes = std::mem::take(&mut self.bytes);
        let mut rest = &bytes[..];
        self.read_literals(&mut rest, most)?;
        let count = match number(&mut rest, 1)? {
            first @ ..128 => first,
            255 => 0x7f00 + number(&mut rest, 2)?,
            first => ((first - 128) << 8) + number(&mut rest, 1)?,
        };
        if count == 0 {
            output.bytes.extend_from_slice(&self.literals);
            rest.is_empty().then_some(())?;
        } else {
            let kinds = number(&mut rest, 1)? as usize;
            if kinds & 3 != 0 {
                return None;
            }
            for (which, table) in self.tables.iter_mut().enumerate() {
                let kind = (kinds >> (6 - 2 * which)) & 3;
                met("table", 4 * which + kind);
                table.read(kind, &NUMBERS[which], &mut rest)?;
            }
            self.sequences(count as usize, rest, most, output)?;
        }
        self.bytes = bytes;
        Some(())
    }

    /// As they are, or one byte many times, or as words of a tree: that stands in
    /// front of them, or it is the last one again.
    fn read_literals(&mut self, rest: &mut &[u8], most: usize) -> Option<()> {
        let first = usize::from(*rest.first()?);
        let (kind, form) = (first & 3, (first >> 2) & 3);
        met("literals", kind);
        // How long the head is, and where in it and in how many bits the size is.
        let (width, at, bits) = match (kind, form) {
            (0 | 1, 0 | 2) => (1, 3, 5),
            (0 | 1, 1) => (2, 4, 12),
            (0 | 1, _) => (3, 4, 20),
            (_, 0 | 1) => (3, 4, 10),
            (_, 2) => (4, 4, 14),
            _ => (5, 4, 18),
        };
        let head = number(rest, width)? as usize >> at;
        let size = head & ((1 << bits) - 1);
        if size > most {
            return None;
        }
        self.literals.clear();
        if kind == 0 {
            self.literals.extend_from_slice(next(rest, size)?);
            return Some(());
        }
        if kind == 1 {
            self.literals.resize(size, next(rest, 1)?[0]);
            return Some(());
        }
        self.literals.resize(size, 0);
        let mut packed = next(rest, head >> bits)?;
        if kind == 2 {
            self.tree.read(&mut packed)?;
        }
        if !self.tree.is_there {
            return None;
        }
        met("streams", usize::from(form > 0));
        match form {
            0 => self.tree.stream(packed, &mut self.literals),
            _ => self.tree.four_streams(packed, &mut self.literals),
        }
    }

    fn sequences(
        &mut self,
        count: usize,
        bytes: &[u8],
        most: usize,
        output: &mut Output,
    ) -> Option<()> {
        let [runs, distances, lengths] = &self.tables;
        let mut literals = &self.literals[..];
        let mut room = most;
        let mut bits = Bits::of(bytes)?;
        let mut run = runs.first(&mut bits);
        let mut distance = distances.first(&mut bits);
        let mut length = lengths.first(&mut bits);
        for left in (0..count).rev() {
            // These are 47 bits at most, and those behind them 42.
            bits.fill();
            let back = distance.number(&mut bits);
            let again = length.number(&mut bits);
            bits.fill();
            let new = run.number(&mut bits);
            if left > 0 {
                run = runs.next(run, &mut bits);
                length = lengths.next(length, &mut bits);
                distance = distances.next(distance, &mut bits);
            }
            room = room.checked_sub(new)?.checked_sub(again)?;
            output.bytes.extend_from_slice(next(&mut literals, new)?);
            let back = distance_of(&mut self.distances, back, new == 0);
            output.repeat(back, again)?;
        }
        // Those that are left come last.
        output.bytes.extend_from_slice(literals);
        (bits.left == 0 && literals.len() <= room).then_some(())
    }
}

/// So many bytes, and what is behind them stays.
fn next<'a>(rest: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
    let (these, behind) = rest.split_at_checked(count)?;
    *rest = behind;
    Some(these)
}

/// How far back it is. The first three numbers stand for the last three
/// distances; right behind the last sequence, without a literal between them, for
/// the second and the third of them and for one byte less than the first.
fn distance_of(last: &mut [usize; 3], number: usize, is_right_behind: bool) -> usize {
    let [first, second, third] = *last;
    let which = number - 1 + usize::from(is_right_behind);
    let distance = match (number, which) {
        (4.., _) => number - 3,
        (_, 0) => first,
        (_, 1) => second,
        (_, 2) => third,
        _ => first - 1,
    };
    met("distance", if number > 3 { 4 } else { which });
    *last = match (number, which) {
        (..4, 0) => *last,
        (..4, 1) => [second, first, third],
        _ => [distance, first, second],
    };
    distance
}

/// Bits that are read from the last to the first.
struct Bits<'a> {
    bytes: &'a [u8],
    /// How many are left; below zero where more were asked for than there are.
    left: isize,
    /// The next ones from the top on: at least 57 of them once it was filled.
    next: u64,
}

impl Bits<'_> {
    /// The last byte has a one behind the last of them, and zeros above it.
    fn of(bytes: &[u8]) -> Option<Bits<'_>> {
        let last = bytes.last().filter(|last| **last != 0)?;
        let left = 8 * bytes.len() - 1 - last.leading_zeros() as usize;
        let mut bits = Bits {
            bytes,
            left: left as isize,
            next: 0,
        };
        bits.fill();
        Some(bits)
    }

    /// Where there are no more, zeros come.
    #[inline(always)]
    fn fill(&mut self) {
        let left = self.left.max(0) as usize;
        let end = left.div_ceil(8);
        let next = match self.bytes[..end].last_chunk() {
            Some(eight) => u64::from_le_bytes(*eight),
            None => {
                let mut eight = [0; 8];
                eight[8 - end..].copy_from_slice(&self.bytes[..end]);
                u64::from_le_bytes(eight)
            }
        };
        self.next = next << (8 * end - left);
    }

    #[inline(always)]
    fn take(&mut self, count: u8) -> usize {
        let bits = self.next >> 1 >> (63 - count);
        self.next <<= count;
        self.left -= isize::from(count);
        bits as usize
    }
}

/// The most states of a table for sequences are two to this many.
const STATES: usize = 1 << 9;

/// What a code stands for: a number, and how many bits say what comes to it.
type Code = (u32, u8);

/// Each code begins where the one before it ends.
const fn codes<const N: usize>(mut begins: u32, bits: [u8; N]) -> [Code; N] {
    let mut codes = [(0, 0); N];
    let mut at = 0;
    while at < N {
        codes[at] = (begins, bits[at]);
        begins = begins.wrapping_add(1 << bits[at]);
        at += 1;
    }
    codes
}

/// One of the numbers that are packed by how common they are.
struct Number {
    codes: &'static [Code],
    /// It has at most so many states, as a power of two.
    most: u8,
    /// How common each code is where a block does not say so.
    usual: &'static [i16],
}

/// The three of a sequence: how many literals come first, how far back the rest
/// is, and how long.
#[rustfmt::skip]
const NUMBERS: [Number; 3] = [
    Number {
        codes: &codes(0, [
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            1, 1, 1, 1, 2, 2, 3, 3, 4, 6, 7, 8, 9, 10, 11, 12,
            13, 14, 15, 16,
        ]),
        most: 9,
        usual: &[
            4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1,
            2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1, 1, 1,
            -1, -1, -1, -1,
        ],
    },
    Number {
        codes: &codes(1, [
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
            16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31,
        ]),
        most: 8,
        usual: &[
            1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1,
            1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1,
        ],
    },
    Number {
        codes: &codes(3, [
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            1, 1, 1, 1, 2, 2, 3, 3, 4, 4, 5, 7, 8, 9, 10, 11,
            12, 13, 14, 15, 16,
        ]),
        most: 9,
        usual: &[
            1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1,
            1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
            1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1,
            -1, -1, -1, -1, -1,
        ],
    },
];

/// How many bits the words of a tree have, told by a weight.
const WEIGHTS: Number = Number {
    codes: &codes(0, [0; 12]),
    most: 6,
    usual: &[],
};

/// Where one is in a table: the number that stands for, and how to go on.
#[derive(Clone, Copy, Default)]
struct State {
    begins: u32,
    more: u8,
    /// So many bits come to `next`, and that is the next one.
    bits: u8,
    next: u16,
}

impl State {
    #[inline(always)]
    fn number(self, bits: &mut Bits) -> usize {
        self.begins as usize + bits.take(self.more)
    }
}

/// The states for one of the numbers.
#[derive(Clone, Copy)]
struct Table {
    is_there: bool,
    /// Two to this many are used.
    bits: u8,
    states: [State; STATES],
}

impl Table {
    fn new() -> Table {
        Table {
            is_there: false,
            bits: 0,
            states: [State::default(); STATES],
        }
    }

    #[inline(always)]
    fn first(&self, bits: &mut Bits) -> State {
        self.states[bits.take(self.bits) % STATES]
    }

    #[inline(always)]
    fn next(&self, state: State, bits: &mut Bits) -> State {
        self.states[(usize::from(state.next) + bits.take(state.bits)) % STATES]
    }

    /// The usual one, one with a single code, one that is described here, or the
    /// last one again.
    fn read(&mut self, kind: usize, of: &Number, rest: &mut &[u8]) -> Option<()> {
        match kind {
            0 => self.fill(of.usual, of.codes),
            1 => {
                let code = usize::from(next(rest, 1)?[0]);
                let (begins, more) = *of.codes.get(code)?;
                self.bits = 0;
                self.states[0] = State {
                    begins,
                    more,
                    ..State::default()
                };
            }
            2 => self.fill(&how_common(of, rest)?, of.codes),
            _ => return self.is_there.then_some(()),
        }
        self.is_there = true;
        Some(())
    }

    /// Each code has as many states as it is common, scattered over all of them;
    /// those that are less common than one have one of the last.
    fn fill(&mut self, common: &[i16], codes: &[Code]) {
        let size: usize = common
            .iter()
            .map(|one| usize::from(one.unsigned_abs()))
            .sum();
        let mut own = [0u8; STATES];
        let mut end = size;
        for (code, _) in common.iter().enumerate().filter(|(_, one)| **one < 0) {
            end -= 1;
            own[end] = code as u8;
        }
        let mut at = 0;
        for (code, one) in common.iter().enumerate() {
            for _ in 0..*one {
                own[at] = code as u8;
                at = (at + size / 2 + size / 8 + 3) % size;
                while at >= end {
                    at = (at + size / 2 + size / 8 + 3) % size;
                }
            }
        }
        self.bits = size.ilog2() as u8;
        let mut seen: Vec<u16> = common.iter().map(|one| one.unsigned_abs()).collect();
        for (state, code) in self.states.iter_mut().zip(&own[..size]) {
            let code = usize::from(*code);
            let bits = self.bits - seen[code].ilog2() as u8;
            let (begins, more) = codes[code];
            *state = State {
                begins,
                more,
                bits,
                next: (seen[code] << bits) - size as u16,
            };
            seen[code] += 1;
        }
    }
}

/// How common each code is: together they come to a power of two. Less than one
/// is -1 and counts as one. Here the bits are read from the first to the last.
fn how_common(of: &Number, rest: &mut &[u8]) -> Option<Vec<i16>> {
    let bytes = *rest;
    let look = |at: usize, count: u32| {
        let three = bytes.iter().skip(at / 8).take(3).enumerate();
        let three = three.fold(0, |all, (at, byte)| all | (usize::from(*byte) << (8 * at)));
        (three >> (at % 8)) & ((1 << count) - 1)
    };
    let bits = look(0, 4) + 5;
    if bits > usize::from(of.most) {
        return None;
    }
    let (mut at, mut left, mut all) = (4, 1usize << bits, Vec::new());
    while left > 0 {
        // Up to one more than is left can stand here. Not every number of so many
        // bits is needed for that, so the first ones have a bit less.
        let bits = (left + 1).ilog2() + 1;
        let half = 1 << (bits - 1);
        let shorter = 2 * half - 1 - (left + 1);
        let mut common = look(at, bits);
        at += bits as usize;
        if common % half < shorter {
            common %= half;
            at -= 1;
        } else if common >= half {
            common -= shorter;
        }
        left -= common.abs_diff(1);
        all.push(common as i16 - 1);
        // Behind a zero stands how many more there are, up to three at once.
        let mut more = if common == 1 { 3 } else { 0 };
        while more == 3 && all.len() <= of.codes.len() {
            more = look(at, 2);
            at += 2;
            all.resize(all.len() + more, 0);
        }
        if all.len() > of.codes.len() {
            return None;
        }
    }
    next(rest, at.div_ceil(8))?;
    Some(all)
}

/// No word of a tree has more bits.
const DEEPEST: u8 = 11;

/// The words that stand for the literals, by the next bits: the byte, and above it
/// how many of the bits are its word.
struct Tree {
    is_there: bool,
    words: [u16; 1 << DEEPEST],
}

impl Default for Tree {
    fn default() -> Tree {
        Tree {
            is_there: false,
            words: [0; 1 << DEEPEST],
        }
    }
}

impl Tree {
    /// It is told by a weight for each byte: the more, the shorter its word.
    fn read(&mut self, rest: &mut &[u8]) -> Option<()> {
        let head = usize::from(next(rest, 1)?[0]);
        met("weights", usize::from(head < 128));
        let weights = match head {
            // As they are, two in a byte.
            128.. => {
                let count = head - 127;
                let both = next(rest, count.div_ceil(2))?.iter();
                let all = both.flat_map(|both| [both >> 4, both & 15]);
                all.take(count).collect()
            }
            _ => weights(next(rest, head)?)?,
        };
        self.fill(weights)
    }

    fn fill(&mut self, mut weights: Vec<u8>) -> Option<()> {
        let share = |weight: u8| (1usize << weight) >> 1;
        let sum: usize = weights.iter().map(|weight| share(*weight)).sum();
        // The last one is not told: it is what is missing to a power of two.
        let depth = sum.checked_ilog2()? as u8 + 1;
        let missing = (1 << depth) - sum;
        if depth > DEEPEST || !missing.is_power_of_two() || !weights.contains(&1) {
            return None;
        }
        weights.push(missing.ilog2() as u8 + 1);
        // The longest words come first.
        let mut at = 0;
        for weight in 1..=depth {
            let count = share(weight) << (DEEPEST - depth);
            let own = weights
                .iter()
                .enumerate()
                .filter(|(_, one)| **one == weight);
            for (byte, _) in own {
                let word = (u16::from(depth + 1 - weight) << 8) | byte as u16;
                self.words[at..at + count].fill(word);
                at += count;
            }
        }
        self.is_there = true;
        Some(())
    }

    /// A quarter of the literals each, only the last one can be shorter.
    fn four_streams(&self, packed: &[u8], mut into: &mut [u8]) -> Option<()> {
        let (mut sizes, mut rest) = packed.split_at_checked(6)?;
        let quarter = into.len().div_ceil(4);
        for _ in 0..3 {
            let size = number(&mut sizes, 2)? as usize;
            let (these, behind) = into.split_at_mut_checked(quarter)?;
            self.stream(next(&mut rest, size)?, these)?;
            into = behind;
        }
        self.stream(rest, into)
    }

    fn stream(&self, bytes: &[u8], into: &mut [u8]) -> Option<()> {
        let mut bits = Bits::of(bytes)?;
        let one = |bits: &mut Bits| {
            let word = self.words[(bits.next >> (64 - DEEPEST)) as usize];
            bits.take((word >> 8) as u8);
            word as u8
        };
        // So many have room in what is filled at once.
        let (fives, rest) = into.as_chunks_mut::<5>();
        for five in fives {
            bits.fill();
            for byte in five {
                *byte = one(&mut bits);
            }
        }
        bits.fill();
        for byte in rest {
            *byte = one(&mut bits);
        }
        (bits.left == 0).then_some(())
    }
}

/// The weights of a tree where they are packed: two states take turns, until one
/// of them wants more bits than there are.
fn weights(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut table = Table::new();
    table.read(2, &WEIGHTS, &mut rest)?;
    let mut bits = Bits::of(rest)?;
    let (mut now, mut other) = (table.first(&mut bits), table.first(&mut bits));
    if bits.left < 0 {
        return None;
    }
    let mut weights = Vec::new();
    while bits.left >= 0 {
        // The last of the 256 bytes has none.
        if weights.len() > 253 {
            return None;
        }
        weights.push(now.begins as u8);
        bits.fill();
        now = table.next(now, &mut bits);
        (now, other) = (other, now);
    }
    weights.push(now.begins as u8);
    Some(weights)
}

/// Which way was gone through a frame, for the tests.
#[cfg(not(test))]
#[inline(always)]
fn met(_: &'static str, _: usize) {}
#[cfg(test)]
use tests::met;

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use sha2::{Digest, Sha256};

    use super::*;

    thread_local!(static MET: RefCell<BTreeMap<(&'static str, usize), usize>> = RefCell::default());

    pub(super) fn met(what: &'static str, which: usize) {
        MET.with_borrow_mut(|all| *all.entry((what, which)).or_default() += 1);
    }

    /// Small files that `zstd` 1.5.5 packed, and the SHA-256 of what it packed.
    /// They were picked from thousands for the ways they go through this file:
    /// together all of them. With a window of 1 KiB, which is `wlog=10`, a small
    /// file has several blocks; from a pipe `zstd` does not know how long it is.
    const SAMPLES: [(&[u8], &str); 5] = [
        // `zstd -22 --ultra --zstd=wlog=10 < file`
        (
            b"(\xb5/\xfd\x04\0T\x04\0\xe2B\x07\n\xb0\xb9\x01\x0c\x8b\xc4\x88H\xb6\x0d\x83\xf9X\
            \x18\x8f\x82\xd2f\xadd\x92\xedK\x04\xe5[i\xb31\xa0\xd1\xf7\xb8\xdf\x01\x10\x10\
            \x81b\xac\xce\x03\xf0\x13\x09\xbb2\xa2\x15\x84f\xe6\xe2\xc6\xaf7\xf9\xee\x8d[\
            \x08\xcf\xd2\xcd\xd0]\xac\xf1\x99A}4oGS\x86\" C\xdf\xa8\xd1\xde\xf4<vl\x8dv;\xb9\
            \xc9\xbd\x89\x818<:L\xd8\0\\\xd3Z\xaa \xdca\x1d\xde\xdc\xa9\xddBS\x08`\x0b\xc5a8\
            n\xff\xefzs[q\x0f)\xffjsU\x15\x01\0A\xf4\x0e\xb00\x1f4\x90\xa0\x90RH\x13\x08:[\
            \x01\xbe\x09^\x92-\"\xc8\xd9\x88\x04\xd0\xec\x1d\xfd\xa0t\x02'\x7f\xf6\xae",
            "fd21ee80fc7bb46e0bf728defdae54a370a993fc9ca0e5cd091be811f41479ed",
        ),
        // `zstd -1 --zstd=wlog=10,strat=7 file`
        (
            b"(\xb5/\xfdd^\x02\x85\x06\0\"\x83\x08\x0d\xc0\xb5p\xd2\xff\x07\x88\x90&K\x18\xe0\
            \x9c\xeb\xaa\xbf\xbe.\xb4!\x02\xda\x18\x84\xc5\x12h3H\xd0f\xacMu\xa8\xa0\xa9\xd0\
            \x9e\x010\xcc\x98\x99m\x10 \xe6dM\x1b \x01\xe5\xccx\xd2\xef\x03\xb3^\xd0vd\xb6Bl\
            8\n\xb44\xf7,@a\xf6\x8f\xd0\x9e?\x96>]\xeb\x83 \x80\x8b8\xc5\x1e\xa2\xd1\\\xc02B\
            }\xe7\x95#\xc3{\x0bI\xf55\x81\xb0\xf8i\x04as\x1c\"Sf\xa9p\xc3qeWd\x04\xd1\xfe\
            \x0d\x08_\x96\x0e\xb3w[\xa6I\x12Uq6\x15\x83\xbb\xd3\xedu\xcf\xcb\xd7r\x14nc\xa3\
            \xea\xc5\xd5w[\x90\xd7g\xde8@\xac\0\"\xef#\x9ao\xc3R\xaa.?\x0b\xfc5`\x8c\x80\xfb\
            \xc7M\x88\xdcF\xd7\x16\xb7\xda\x7f\xbf=\xa1l\xe3R\x9e;\xb2\xf5\xdd]",
            "33c6b944a39c004cc193d69fcde68df3a85b74924a036637d7b1bc1c071e4df6",
        ),
        // `zstd -16 --zstd=wlog=10 --no-check < file`
        (
            b"(\xb5/\xfd\0\0|\x06\x006\x92'\x13\xb0\xa5\x90\x03\x90\xd3\x09\x87\xf50\x85\x94\x94\
            r\xe7>\x938\x10%\0\x1f\0 \0\n\xb3'\xa4a\xd1R\x1b\x1f\x86\x98\x98\xaab\xa0\xac\
            \xe3>L$\xe2C|\xb5*\x7fp\x02`0  (\x08\x18\x10\x08+_Jl\x9d\xf4\x85|\xe85\x0bs)U/\
            \x82\xfd\xca\x0b'\xc4\xf7JmsF\xb6\xcc\xbck\x01#\xd3\x85\xb3\x09\x09\x97\x11q\x87\
            ;\x87\x893\xe1\xea\x8d\x9092\x93m\x88\x86'\x93E\xf6\x10}\x16\x16\x9c\xcdl\xa5,\
            \x92\x90$\x04~U\x1f\xe8Os\x90\x09~\x88\x08\xb3D9l$%\xfd\xbb\x0bg\x94\x01N\xa8\
            \x10\x10\x03\xf9\xbe\x01\xf0Y\x03\x10\x16\x9b\x07h\xe5\\\xff\x81\xe3\x1c\x0c\xce\
            0\x87N\n\xbb,v=,\x14,\xa83]\xfaZ\xee\xdc\xa9\xc0\xa7\x14\xb5\x02\0s\x8a\x12sZ\n\
            \xe70|\xc2a\xea\x18\xf8\x91\x1e\xc2\x0d\xd6\x86_\xe5\x921\x19\x7f~a\xd0\xa5\x10\
            \x16\xf8\x19\x99\xcc\xd4\x97\x87Z\xf4\x09s\xd9\x0d\xafVi\\$\xb81\xbd\xcc\x92\x84\
            \x09\xe98x\xa3y\xf0\x1e\xe2\xc6\xaa\xc0`7|#\xb5$\xb4\xa2\x01)\xd4\0\x06\xddn\xb7\
            \x0b\x01",
            "de6969daa1e690cce962f3e21d0130c38fcafab059b788c330dc0979490ac40c",
        ),
        // `zstd -1 --zstd=wlog=10 < file`
        (
            b"(\xb5/\xfd\x04\0L\0\0\x10rr\x01\0\xfb+\x80\x05\x02 \0rT\x03\0\xd2\x87\x07\x05\
            \xe0\x0f\xf1\x11\x12\x91$I\x92$I\x92$I\x92$I\x92$I\x92$I\x92$I\x92\xe4\x07<\x10\
            \0\x94\n\x1b6l\xd8\xb0a\xc3\x86\x0d\x1b6l\xd8\xb0a\xc3\x86\x0d\x1b6l\xd8\xb0a\
            \xc3\x86\x0d\x1b6l\xd8\xb0a\xc3\x86\x0d\x1b6l\xd8\xb0a\xc3\x86\x0d\x1b6l\xd8\xb0\
            a\xc3\x86\x0d\x1b6l\xd8\xb0a\xc3\x86\x0d\x1b6l\x19\x01\xe1\x01\0\x06\x03\x04\x02\
            \x07\x02\0\x02\0\0\x07\x04\x05\x02\x01\x01\x01\0\x07\x01\x01\x02\x06\x05\x05\x01\
            \0\x07\x01\x06\x07\x05\x06\x02\x05\x04\0\0\0\x03\x04\x03\x02\x04\x03\x04\0\x02\
            \x02\x06\x06\x05\0\x02\x06\x02\x02\x05\x01\0d\x04\x89\xb8",
            "c631d96d5204cfc37962a80d83fd89e8e2196a742fd6ffc71feb475845d1cfb0",
        ),
        // `zstd -22 --ultra --zstd=wlog=10 file`
        (
            b"(\xb5/\xfdD\0L\x03\xc4\x04\0\xd2A\x04\x89\x13\x12\x111\0\xfb\xbe\x8fCS\x16T2\xa1\
            \xdc\x03O\xa8\xd0k\xf6\x0dPF0SX7\x114\x1c\" \xac0yi[\xdf\xf2\x95\xbf\x17!\xd8\
            \x9c~Q\xe40\xad\x1d#\xb5(\xa7\x0c\x8d<\xc9\x91\xd6\xcdZ\xbb\xbd\xb8\xf7\x8c0\xb3\
            \x0en`m\xd6\x06\xa9\xa1\x13P\x08\x1a:\xb1(\x90\x04\x85'\xa0G\xd0Cr\xe6\x0c\xab\
            \xaa\xd0\x9fD|\xbff\xdd936X1\xb5c\xdc\xe8\xb6C\xb0\x1c\xb0\xa0\xe4Xz@8\x11\xa9\
            \x04wD\xa3\xc66t\xc2<\x81\x8f3b\x03\x80{ \x17\x0b)e\0\0\0\x05|\0\xf7b}1+9\x8c\
            \x0c\x8e\x8f\xc1T",
            "026d9bc3a0368c8b0b4ed956847bc0beed95c77a4d9ae844d8002647a07f3fb1",
        ),
    ];

    /// Something to pass over, with twelve bytes in it.
    const NOTHING: &[u8] = b"\x5a\x2a\x4d\x18\x0c\0\0\0Hello, world";

    /// All that comes out, and whether it is whole.
    fn unpacked(packed: &[u8], most: u64) -> (Vec<u8>, bool) {
        let mut all: Vec<u8> = Vec::new();
        let mut see = |piece: &[u8], again: usize| {
            // Each piece begins with the end of the one before it.
            assert_eq!(again, all.len().min(256));
            assert!(all.ends_with(&piece[..again]));
            all.extend_from_slice(&piece[again..]);
            false
        };
        let done = through(&mut &packed[..], 256, most, &mut see);
        (all, done.is_some())
    }

    /// A frame of blocks that are not packed: whether one byte is there many
    /// times, and what comes out.
    fn frame(head: &[u8], blocks: &[(bool, &[u8])]) -> Vec<u8> {
        let mut frame = [&MAGIC, head].concat();
        for (at, (is_one, bytes)) in blocks.iter().enumerate() {
            let is_last = at + 1 == blocks.len();
            let head = 8 * bytes.len() + 2 * usize::from(*is_one) + usize::from(is_last);
            frame.extend(&head.to_le_bytes()[..3]);
            frame.extend(&bytes[..if *is_one { 1 } else { bytes.len() }]);
        }
        frame
    }

    #[test]
    fn every_kind_of_block_and_of_table_is_unpacked() {
        MET.take();
        let mut together = Vec::new();
        let mut one_by_one = Vec::new();
        for (packed, digest) in SAMPLES {
            let (all, is_whole) = unpacked(packed, 1 << 20);
            assert!(is_whole);
            assert_eq!(format!("{:x}", Sha256::digest(&all)), digest);
            together.extend([NOTHING, packed].concat());
            one_by_one.extend(all);
        }
        // Several frames, and behind them the length of it all.
        together.extend(one_by_one.len().to_le_bytes());
        assert_eq!(unpacked(&together, 1 << 20), (one_by_one, true));
        let ways = [
            // As it is, one byte many times, packed.
            ("block", 3),
            ("check sum", 1),
            // One of the last three, one byte less than the last one, a new one.
            ("distance", 5),
            ("length", 2),
            // As they are, one byte many times, packed, and with the last tree.
            ("literals", 4),
            ("passed over", 1),
            // One or four of them.
            ("streams", 2),
            // Three times: the usual one, a single code, one of its own, the last.
            ("table", 12),
            ("weights", 2),
            ("window", 2),
        ];
        let all = ways
            .iter()
            .flat_map(|(way, kinds)| (0..*kinds).map(move |kind| (*way, kind)));
        let gone: Vec<(&str, usize)> = MET.take().into_keys().collect();
        assert_eq!(gone, all.collect::<Vec<_>>());
    }

    /// Wherever it is cut off or changed: an answer, and no more than there was.
    #[test]
    fn what_is_damaged_comes_to_an_end() {
        let mut number = 1u32;
        let mut any = |below: usize| {
            number = number.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (number >> 8) as usize % below
        };
        for (packed, _) in SAMPLES {
            let (whole, _) = unpacked(packed, 1 << 20);
            for length in 0..packed.len() {
                let (all, is_whole) = unpacked(&packed[..length], 1 << 20);
                assert!(!is_whole && whole.starts_with(&all), "{length}");
            }
            for _ in 0..2000 {
                let mut changed = packed.to_vec();
                changed[any(packed.len())] = any(256) as u8;
                let (all, _) = unpacked(&changed, 1 << 18);
                assert!(all.len() < (1 << 18) + BLOCK);
            }
        }
        // A dictionary, a bit that means nothing yet, a kind of block there is
        // not, and no frame at all.
        let (small, large) = (&[(false, &b"abc"[..])], &[(false, &[0; 1025][..])]);
        assert_eq!(unpacked(&frame(&[0, 0], small), 9), (b"abc".to_vec(), true));
        for damaged in [
            frame(&[1, 0, 7], small),
            frame(&[8, 0], small),
            [&MAGIC[..], &[0, 0, 7, 0, 0]].concat(),
            NOTHING[1..].to_vec(),
            // Longer than the window, and than it said.
            frame(&[0, 0], large),
            frame(&[0x20, 4], small),
            // Blocks without anything in them.
            [&MAGIC[..], &[0; 2], &[0; 3 * (MANY + 1)]].concat(),
        ] {
            let (all, is_whole) = unpacked(&damaged, 1 << 20);
            assert!(!is_whole && all.len() <= 3, "{:?}", &damaged[..9]);
        }
    }

    #[test]
    fn it_is_shown_piece_by_piece() {
        let bytes: Vec<u8> = (0..BLOCK).map(|at| (at * at / 128) as u8).collect();
        let blocks = [(false, &bytes[..]), (true, &[7; BLOCK])].repeat(25);
        // With the smallest window that has such blocks, and behind them others
        // that repeat something.
        let mut packed = frame(&[0, 7 << 3], &blocks);
        packed.extend(SAMPLES[0].0);
        let whole: Vec<u8> = blocks
            .iter()
            .flat_map(|(_, bytes)| bytes.to_vec())
            .collect();
        let whole = [whole, unpacked(SAMPLES[0].0, 1 << 20).0].concat();
        assert!(whole.len() > BEYOND + PIECE);
        assert!(unpacked(&packed, u64::MAX) == (whole.clone(), true));
        // No more than somebody wants.
        for (most, enough, comes) in [
            (3 * PIECE as u64, 100, 3 * PIECE),
            (3 * PIECE as u64 + 1, 100, 3 * PIECE + BLOCK),
            (u64::MAX, 2, 2 * PIECE),
        ] {
            let (mut pieces, mut came) = (0, 0);
            let mut see = |piece: &[u8], again: usize| {
                assert!(piece.len() <= PIECE + BLOCK + 256);
                came += piece.len() - again;
                pieces += 1;
                pieces == enough
            };
            assert!(through(&mut &packed[..], 256, most, &mut see).is_some());
            assert_eq!(came, comes);
        }
    }

    /// A head can say that it goes back terabytes. Memory is for what comes out.
    #[test]
    fn no_memory_is_taken_for_a_promise() {
        let far = frame(&[0, 0xff], &[(true, &[1; 9])]);
        assert_eq!(unpacked(&far, u64::MAX), (vec![1; 9], true));
        let mut see = |_: &[u8], _| false;
        let mut output = Output::new(256, u64::MAX, &mut see);
        let window = 8 * PIECE;
        output.begin(window as u64).unwrap();
        for _ in 0..200 {
            output.make_room();
            let there = output.bytes.capacity();
            let length = output.bytes.len();
            assert!(
                there <= (2 * (length + PIECE)).min(window + BEYOND),
                "{length}"
            );
            assert!(there >= length + BLOCK);
            output.bytes.resize(length + BLOCK, 0);
            output.shown = output.bytes.len();
        }
        assert!(output.bytes.len() >= window);
    }
}
