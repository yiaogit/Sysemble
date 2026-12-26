//! What `sed` makes of a text, as far as start scripts change account files
//! with it: `s`, `d`, `a`, `i` and `c`, each for the lines an address names.
//! `None` stands for everything else: then nobody knows what comes of it.
//!
//! What only the running system knows stands between zero bytes. In the new
//! text of `s` it stays what it is; in a pattern it leaves nothing known.

use std::ops::Range;

const MARK: u8 = 0;
/// No pattern has more parts.
const PIECES: usize = 1000;

/// Take this many steps. `None` when there are none left.
fn spend(steps: &mut usize, count: usize) -> Option<()> {
    *steps = steps.saturating_sub(count);
    (*steps > 0).then_some(())
}

enum Atom {
    One(Box<[bool; 256]>),
    Begin,
    End,
    Open(usize),
    Close(usize),
    /// The same as the group with this number.
    Again(usize),
}

struct Piece {
    atom: Atom,
    least: usize,
    most: usize,
}

struct Pattern {
    pieces: Vec<Piece>,
    groups: usize,
    any_case: bool,
}

/// Where the whole and each group was found.
type Places = Vec<Option<Range<usize>>>;

impl Pattern {
    fn read(text: &[u8], extended: bool, any_case: bool) -> Option<Pattern> {
        let mut pieces: Vec<Piece> = Vec::new();
        let (mut open, mut groups, mut at) = (Vec::new(), 0, 0);
        while let Some(&byte) = text.get(at) {
            at += 1;
            // Whether nothing stands before it that could be there again.
            let first = matches!(
                pieces.last().map(|piece| &piece.atom),
                None | Some(Atom::Begin | Atom::Open(_))
            );
            let escaped = byte == b'\\';
            let sign = match escaped {
                true => {
                    at += 1;
                    *text.get(at - 1)?
                }
                false => byte,
            };
            // `\(` in the one kind is `(` in the other.
            let special = match sign {
                b'(' | b')' | b'{' | b'}' | b'+' | b'?' | b'|' => escaped != extended,
                b'*' => !escaped && !first,
                b'.' | b'[' => !escaped,
                b'^' => !escaped && (extended || first),
                b'$' => {
                    let rest = &text[at..];
                    let ends = rest.is_empty() || rest.starts_with(b"\\)");
                    !escaped && (extended || ends)
                }
                _ => false,
            };
            let mut push = |atom| {
                pieces.push(Piece {
                    atom,
                    least: 1,
                    most: 1,
                });
            };
            match sign {
                MARK => return None,
                b'(' if special => {
                    groups += 1;
                    open.push(groups);
                    push(Atom::Open(groups));
                }
                b')' if special => push(Atom::Close(open.pop()?)),
                b'^' if special => push(Atom::Begin),
                b'$' if special => push(Atom::End),
                b'.' if special => push(Atom::One(Box::new([true; 256]))),
                b'[' if special => {
                    let (set, length) = set(&text[at..])?;
                    at += length;
                    push(Atom::One(set));
                }
                b'*' | b'+' | b'?' | b'{' if special => {
                    let last = pieces.last_mut()?;
                    if !matches!(last.atom, Atom::One(_)) || (last.least, last.most) != (1, 1) {
                        return None;
                    }
                    (last.least, last.most) = match sign {
                        b'*' => (0, usize::MAX),
                        b'+' => (1, usize::MAX),
                        b'?' => (0, 1),
                        _ => {
                            let end = text[at..].iter().position(|b| *b == b'}')?;
                            let inner = std::str::from_utf8(&text[at..at + end]).ok()?;
                            at += end + 1;
                            let inner = inner.strip_suffix('\\').unwrap_or(inner);
                            let (least, most) = inner.split_once(',').unwrap_or((inner, inner));
                            let least = least.parse().ok()?;
                            let most = match most {
                                "" => usize::MAX,
                                most => most.parse().ok()?,
                            };
                            (least, most)
                        }
                    };
                }
                b'|' | b'}' if special => return None,
                b'1'..=b'9' if escaped => push(Atom::Again(usize::from(sign - b'0'))),
                b'n' if escaped => push(Atom::One(only(b'\n'))),
                b't' if escaped => push(Atom::One(only(b'\t'))),
                b's' | b'S' if escaped => {
                    let mut set = [sign == b'S'; 256];
                    for space in b" \t\n\r\x0b\x0c" {
                        set[usize::from(*space)] = sign == b's';
                    }
                    push(Atom::One(Box::new(set)));
                }
                _ if escaped && sign.is_ascii_alphanumeric() => return None,
                sign => push(Atom::One(only(sign))),
            }
        }
        let whole = open.is_empty() && pieces.len() <= PIECES;
        whole.then_some(Pattern {
            pieces,
            groups,
            any_case,
        })
    }

    /// The first place from `from` on where it fits.
    fn find(&self, text: &[u8], from: usize, steps: &mut usize) -> Option<Places> {
        (from..=text.len()).find_map(|begin| {
            let mut places = vec![None; self.groups + 1];
            let end = self.fits(&self.pieces, text, begin, &mut places, steps)?;
            places[0] = Some(begin..end);
            Some(places)
        })
    }

    fn fits(
        &self,
        pieces: &[Piece],
        text: &[u8],
        at: usize,
        places: &mut Places,
        steps: &mut usize,
    ) -> Option<usize> {
        spend(steps, 1)?;
        let Some((piece, rest)) = pieces.split_first() else {
            return Some(at);
        };
        match &piece.atom {
            Atom::Begin if at == 0 => self.fits(rest, text, at, places, steps),
            Atom::End if at == text.len() => self.fits(rest, text, at, places, steps),
            Atom::Begin | Atom::End => None,
            Atom::Open(group) => {
                let before = places[*group].replace(at..at);
                let end = self.fits(rest, text, at, places, steps);
                if end.is_none() {
                    places[*group] = before;
                }
                end
            }
            Atom::Close(group) => {
                let begin = places[*group].clone()?.start;
                let before = places[*group].replace(begin..at);
                let end = self.fits(rest, text, at, places, steps);
                if end.is_none() {
                    places[*group] = before;
                }
                end
            }
            Atom::Again(group) => {
                let same = &text[places.get(*group)?.clone()?];
                let end = at + same.len();
                spend(steps, same.len() / 8)?;
                (text.get(at..end) == Some(same))
                    .then(|| self.fits(rest, text, end, places, steps))?
            }
            Atom::One(set) => {
                let is_in = |byte: &u8| {
                    let other = match byte.is_ascii_lowercase() {
                        true => byte.to_ascii_uppercase(),
                        false => byte.to_ascii_lowercase(),
                    };
                    set[usize::from(*byte)] || (self.any_case && set[usize::from(other)])
                };
                let most = text[at..].iter().take(piece.most).take_while(|b| is_in(b));
                let most = most.count();
                spend(steps, most / 8)?;
                // As many as there are, and then fewer.
                (piece.least..=most)
                    .rev()
                    .find_map(|count| self.fits(rest, text, at + count, places, steps))
            }
        }
    }
}

fn only(byte: u8) -> Box<[bool; 256]> {
    let mut set = Box::new([false; 256]);
    set[usize::from(byte)] = true;
    set
}

/// What stands between `[` and `]`, and how long that is with the `]`.
fn set(text: &[u8]) -> Option<(Box<[bool; 256]>, usize)> {
    let not = text.first() == Some(&b'^');
    let mut at = usize::from(not);
    let begin = at;
    let mut set = Box::new([false; 256]);
    loop {
        let byte = *text.get(at)?;
        match byte {
            b']' if at > begin => break,
            MARK => return None,
            b'[' if text.get(at + 1) == Some(&b':') => {
                let rest = &text[at + 2..];
                let end = rest.windows(2).position(|two| two == b":]")?;
                let is: fn(&u8) -> bool = match &rest[..end] {
                    b"alpha" => u8::is_ascii_alphabetic,
                    b"digit" => u8::is_ascii_digit,
                    b"alnum" => u8::is_ascii_alphanumeric,
                    b"upper" => u8::is_ascii_uppercase,
                    b"lower" => u8::is_ascii_lowercase,
                    b"space" => |b| b.is_ascii_whitespace() || *b == 0x0b,
                    b"blank" => |b| matches!(b, b' ' | b'\t'),
                    b"punct" => u8::is_ascii_punctuation,
                    _ => return None,
                };
                (0..=255u8)
                    .filter(is)
                    .for_each(|b| set[usize::from(b)] = true);
                at += end + 4;
                continue;
            }
            b'[' if matches!(text.get(at + 1), Some(b'.' | b'=')) => return None,
            _ => {}
        }
        // `\n` is one sign here, too, and every other `\` stands for itself.
        let (first, length) = match (byte, text.get(at + 1)) {
            (b'\\', Some(b'n')) => (b'\n', 2),
            (b'\\', Some(b't')) => (b'\t', 2),
            _ => (byte, 1),
        };
        at += length;
        let last = match (text.get(at), text.get(at + 1)) {
            (Some(b'-'), Some(last)) if *last != b']' => {
                at += 2;
                *last
            }
            _ => first,
        };
        (first..=last).for_each(|b| set[usize::from(b)] = true);
    }
    if not {
        set.iter_mut().for_each(|one| *one = !*one);
    }
    Some((set, at + 1))
}

enum Address {
    Line(usize),
    Last,
    Like(Pattern),
}

enum Does {
    Put {
        pattern: Pattern,
        new: Vec<New>,
        all: bool,
        which: usize,
    },
    Delete,
    Behind(Vec<u8>),
    Before(Vec<u8>),
    Instead(Vec<u8>),
}

/// A part of the new text of `s`.
enum New {
    Text(Vec<u8>),
    Group(usize),
}

struct Command {
    from: Option<Address>,
    to: Option<Address>,
    not: bool,
    does: Does,
}

struct Script<'s> {
    text: &'s [u8],
    at: usize,
    extended: bool,
}

impl Script<'_> {
    fn next(&mut self) -> Option<u8> {
        let byte = self.text.get(self.at).copied();
        self.at += usize::from(byte.is_some());
        byte
    }

    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn skip(&mut self, signs: &[u8]) {
        while self.peek().is_some_and(|b| signs.contains(&b)) {
            self.at += 1;
        }
    }

    /// Up to the sign that parts, which counts as itself behind a `\`. What is
    /// not known is one piece, whatever stands in it.
    fn part(&mut self, sign: u8) -> Option<Vec<u8>> {
        let (mut out, mut marked) = (Vec::new(), false);
        loop {
            match self.next()? {
                MARK => {
                    marked = !marked;
                    out.push(MARK);
                }
                byte if marked => out.push(byte),
                byte if byte == sign => return Some(out),
                b'\\' if self.peek() == Some(sign) => {
                    self.at += 1;
                    // One that means something there keeps its sign.
                    if b".*[]^$+?(){}|&".contains(&sign) {
                        out.push(b'\\');
                    }
                    out.push(sign);
                }
                b'\\' => {
                    out.push(b'\\');
                    out.push(self.next()?);
                }
                byte => out.push(byte),
            }
        }
    }

    fn address(&mut self) -> Option<Option<Address>> {
        Some(Some(match self.peek() {
            Some(b'$') => {
                self.at += 1;
                Address::Last
            }
            Some(b'0'..=b'9') => {
                let digits = self.text[self.at..]
                    .iter()
                    .take_while(|b| b.is_ascii_digit());
                let length = digits.count();
                let digits = &self.text[self.at..self.at + length];
                self.at += length;
                Address::Line(std::str::from_utf8(digits).ok()?.parse().ok()?)
            }
            Some(sign @ (b'/' | b'\\')) => {
                self.at += 1;
                let sign = if sign == b'\\' { self.next()? } else { sign };
                let text = self.part(sign)?;
                let any_case = self.peek() == Some(b'I');
                self.at += usize::from(any_case);
                Address::Like(Pattern::read(&text, self.extended, any_case)?)
            }
            _ => return Some(None),
        }))
    }

    fn command(&mut self) -> Option<Command> {
        let from = self.address()?;
        self.skip(b" \t");
        let mut to = None;
        if from.is_some() && self.peek() == Some(b',') {
            self.at += 1;
            self.skip(b" \t");
            to = Some(self.address()??);
        }
        self.skip(b" \t");
        let not = self.peek() == Some(b'!');
        self.skip(b"! \t");
        let does = match self.next()? {
            b's' => {
                let sign = self.next().filter(|sign| !b"\\\n\0".contains(sign))?;
                let pattern = self.part(sign)?;
                let new = self.part(sign)?;
                let (mut all, mut which, mut any_case) = (false, 1, false);
                while let Some(flag) = self.peek().filter(|flag| !b";\n} \t".contains(flag)) {
                    self.at += 1;
                    match flag {
                        b'g' => all = true,
                        b'p' => {}
                        b'i' | b'I' => any_case = true,
                        b'1'..=b'9' => which = usize::from(flag - b'0'),
                        _ => return None,
                    }
                }
                Does::Put {
                    pattern: Pattern::read(&pattern, self.extended, any_case)?,
                    new: new_text(&new)?,
                    all,
                    which,
                }
            }
            b'd' => Does::Delete,
            sign @ (b'a' | b'i' | b'c') => {
                self.skip(b" \t");
                if self.peek() == Some(b'\\') {
                    self.at += 1;
                    self.skip(b" \t");
                    self.at += usize::from(self.peek() == Some(b'\n'));
                }
                let rest = &self.text[self.at..];
                let end = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
                self.at += end;
                // One that goes on in the next line is not followed.
                if end == 0 || rest[..end].ends_with(b"\\") {
                    return None;
                }
                let mut text = Vec::new();
                for part in new_text(
                    &rest[..end]
                        .iter()
                        .flat_map(|b| match b {
                            b'&' => vec![b'\\', b'&'],
                            other => vec![*other],
                        })
                        .collect::<Vec<u8>>(),
                )? {
                    match part {
                        New::Text(part) => text.extend(part),
                        New::Group(_) => return None,
                    }
                }
                match sign {
                    b'a' => Does::Behind(text),
                    b'i' => Does::Before(text),
                    _ => Does::Instead(text),
                }
            }
            _ => return None,
        };
        self.skip(b" \t");
        let ends = self.next().is_none_or(|byte| byte == b';' || byte == b'\n');
        ends.then_some(Command {
            from,
            to,
            not,
            does,
        })
    }
}

fn new_text(text: &[u8]) -> Option<Vec<New>> {
    let (mut parts, mut now, mut marked, mut at) = (Vec::new(), Vec::new(), false, 0);
    while let Some(&byte) = text.get(at) {
        at += 1;
        marked ^= byte == MARK;
        let group = match byte {
            b'&' if !marked => 0,
            b'\\' if !marked => {
                at += 1;
                match *text.get(at - 1)? {
                    digit @ b'0'..=b'9' => usize::from(digit - b'0'),
                    letter => {
                        now.push(match letter {
                            b'n' => b'\n',
                            b't' => b'\t',
                            letter if letter.is_ascii_alphanumeric() => return None,
                            other => other,
                        });
                        continue;
                    }
                }
            }
            byte => {
                now.push(byte);
                continue;
            }
        };
        parts.push(New::Text(std::mem::take(&mut now)));
        parts.push(New::Group(group));
    }
    parts.push(New::Text(now));
    Some(parts)
}

/// One line with the new text in it.
fn put(
    line: &[u8],
    (pattern, new, all, which): (&Pattern, &[New], bool, usize),
    steps: &mut usize,
) -> Option<Vec<u8>> {
    let (mut out, mut from, mut count) = (Vec::new(), 0, 0);
    let (mut kept, mut last) = (0, None);
    while from <= line.len() {
        let Some(places) = pattern.find(line, from, steps) else {
            break;
        };
        let whole = places[0].clone()?;
        // An empty one right behind the last does not count.
        if whole.is_empty() && last == Some(whole.start) {
            from = whole.end + 1;
            continue;
        }
        (count, last) = (count + 1, Some(whole.end));
        if count >= which {
            out.extend(&line[kept..whole.start]);
            for part in new {
                let text = match part {
                    New::Text(text) => &text[..],
                    New::Group(group) => &line[places.get(*group)?.clone().unwrap_or_default()],
                };
                spend(steps, text.len())?;
                out.extend(text);
            }
            kept = whole.end;
            if !all {
                break;
            }
        }
        from = whole.end + usize::from(whole.is_empty());
    }
    out.extend(&line[kept..]);
    (*steps > 0).then_some(out)
}

/// What `sed` makes of `text` with this script. `steps` is all it may cost:
/// each place where a part of a pattern is tried is one, and each letter that
/// is put in. There are patterns that need more than anybody can wait for.
pub(crate) fn edited(
    script: &[u8],
    extended: bool,
    text: &[u8],
    steps: &mut usize,
) -> Option<Vec<u8>> {
    let mut reader = Script {
        text: script,
        at: 0,
        extended,
    };
    // Each with whether its lines have begun, and whether they are over.
    let mut commands = Vec::new();
    loop {
        reader.skip(b" \t\n;");
        if reader.peek().is_none() {
            break;
        }
        commands.push((reader.command()?, false, false));
    }
    let (text, ends) = match text.strip_suffix(b"\n") {
        Some(text) => (text, true),
        None => (text, false),
    };
    let lines: Vec<&[u8]> = match text.is_empty() && !ends {
        true => Vec::new(),
        false => text.split(|b| *b == b'\n').collect(),
    };
    let mut out: Vec<Vec<u8>> = Vec::new();
    // What is put between the lines has an end of its own.
    let mut ends = ends;
    for (index, line) in lines.iter().enumerate() {
        let (mut now, mut behind) = (Some(line.to_vec()), Vec::new());
        for (command, inside, over) in &mut commands {
            let Some(line) = &mut now else {
                break;
            };
            spend(steps, 1 + line.len() / 8)?;
            let mut is = |address: &Address| match address {
                Address::Line(number) => *number == index + 1,
                Address::Last => index + 1 == lines.len(),
                Address::Like(pattern) => pattern.find(line, 0, steps).is_some(),
            };
            let here = match (&command.from, &command.to) {
                (None, _) => true,
                (Some(from), None) => is(from),
                (Some(from), Some(to)) => {
                    let past = matches!(to, Address::Line(last) if *last <= index + 1);
                    let gone = matches!(to, Address::Line(last) if *last <= index);
                    // Of a number the first line counts that comes to it.
                    let begins = !*inside
                        && match from {
                            Address::Line(number) if *number <= index => !*over && !gone,
                            from => is(from),
                        };
                    let here = (*inside && !gone) || begins;
                    if here || *inside {
                        *inside = !past && !gone && (begins || !is(to));
                        *over |= !*inside;
                    }
                    here
                }
            };
            if here == command.not {
                continue;
            }
            match &command.does {
                Does::Put {
                    pattern,
                    new,
                    all,
                    which,
                } => *line = put(line, (pattern, new, *all, *which), steps)?,
                Does::Delete => now = None,
                Does::Before(text) => {
                    spend(steps, text.len())?;
                    out.push(text.clone());
                }
                Does::Behind(text) => {
                    spend(steps, text.len())?;
                    behind.push(text.clone());
                }
                Does::Instead(text) => {
                    spend(steps, text.len())?;
                    // Of several lines together only the last one has it.
                    if command.to.is_none() || !*inside {
                        out.push(text.clone());
                        ends |= index + 1 == lines.len();
                    }
                    now = None;
                }
            }
        }
        ends |= !behind.is_empty() && index + 1 == lines.len();
        out.extend(now);
        out.append(&mut behind);
        if *steps == 0 {
            return None;
        }
    }
    let mut text = out.join(&b'\n');
    if ends && !out.is_empty() {
        text.push(b'\n');
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    const TEXT: &str = "root:x:0:0:root:/root:/bin/sh\nweb:x:1000:1000::/srv:/bin/false\n";
    const STEPS: usize = 1_000_000;

    /// With so many steps that all but one script here come to their end.
    fn edited(script: &[u8], extended: bool, text: &[u8]) -> Option<Vec<u8>> {
        super::edited(script, extended, text, &mut { STEPS })
    }

    /// Tried with GNU sed 4.9, and so were 8,600 scripts made at random, none of
    /// which gave another text.
    #[test]
    fn a_text_is_changed_as_the_program_does() {
        for (script, extended, wanted) in [
            ("s/^root:x:/root::/", false, "root::0:0:root:/root:/bin/sh\nweb:x:1000:1000::/srv:/bin/false\n"),
            ("s:^root\\:[^\\:]*\\::root\\:\\::", false, "root::0:0:root:/root:/bin/sh\nweb:x:1000:1000::/srv:/bin/false\n"),
            ("s|^root:[^:]*|root:$6$a$b|g", false, "root:$6$a$b:0:0:root:/root:/bin/sh\nweb:x:1000:1000::/srv:/bin/false\n"),
            ("/^web:/d", false, "root:x:0:0:root:/root:/bin/sh\n"),
            ("/^web:/s/1000/0/g", false, "root:x:0:0:root:/root:/bin/sh\nweb:x:0:0::/srv:/bin/false\n"),
            ("/^web:/!s/x/!/", false, "root:!:0:0:root:/root:/bin/sh\nweb:x:1000:1000::/srv:/bin/false\n"),
            ("$ a late::0:0::/:/bin/sh", false, "root:x:0:0:root:/root:/bin/sh\nweb:x:1000:1000::/srv:/bin/false\nlate::0:0::/:/bin/sh\n"),
            ("1i\\\nlate::0:0::/:/bin/sh", false, "late::0:0::/:/bin/sh\nroot:x:0:0:root:/root:/bin/sh\nweb:x:1000:1000::/srv:/bin/false\n"),
            ("s/^\\(root\\):\\([^:]*\\):/\\1:!\\2:/;s/:x:/::/", false, "root:!x:0:0:root:/root:/bin/sh\nweb::1000:1000::/srv:/bin/false\n"),
            ("s/^(root|web):x/\\1:/", true, ""),
            ("s/^([a-z]+):x/\\1:/", true, "root::0:0:root:/root:/bin/sh\nweb::1000:1000::/srv:/bin/false\n"),
            ("s/X/&&/I2", false, "root:x:0:0:root:/root:/bin/sh\nweb:x:1000:1000::/srv:/bin/false\n"),
            ("s/o/0/2", false, "ro0t:x:0:0:root:/root:/bin/sh\nweb:x:1000:1000::/srv:/bin/false\n"),
            ("1,/^web/s/x//", false, "root::0:0:root:/root:/bin/sh\nweb::1000:1000::/srv:/bin/false\n"),
            ("s/a\\{2,\\}//;s/0\\{2,3\\}/9/", false, "root:x:0:0:root:/root:/bin/sh\nweb:x:19:1000::/srv:/bin/false\n"),
            ("2,$d", false, "root:x:0:0:root:/root:/bin/sh\n"),
            // What is not followed here.
            ("y/abc/def/", false, ""),
            ("s/x/y/w /etc/other", false, ""),
            ("/^root/{s/x//}", false, ""),
        ] {
            let found = edited(script.as_bytes(), extended, TEXT.as_bytes());
            let found = found.map(|text| String::from_utf8(text).unwrap());
            assert_eq!(found.unwrap_or_default(), wanted, "{script}");
        }
    }

    #[test]
    fn what_is_not_known_stays_what_it_is_in_the_new_text_only() {
        let marked = "s:^root\\:[^\\:]*\\::root\\:\0$(sed -ne s/:/\\1/p x)\0\\::";
        let found = edited(marked.as_bytes(), false, b"root:x:0\n").unwrap();
        assert_eq!(found, b"root:\0$(sed -ne s/:/\\1/p x)\0:0\n");
        assert_eq!(edited(b"s/^\0$1\0:x/y/", false, b"a:x\n"), None);
    }

    #[test]
    fn a_script_that_takes_for_ever_is_given_up() {
        let line = [vec![b'a'; 60_000], b"\n".to_vec()].concat();
        let doubled = "s/.*/&&/;".repeat(60);
        let long = format!("s/a/{}/g", "b".repeat(1000));
        for script in [
            "s/a*a*a*a*a*b//",
            "s/a\\{59999\\}b//g",
            &doubled,
            &long,
            &format!("i {}", "b".repeat(STEPS)),
        ] {
            let mut steps = STEPS;
            let found = super::edited(script.as_bytes(), false, &line, &mut steps);
            assert_eq!((found, steps), (None, 0), "{}", &script[..15]);
        }
        for script in [
            "s",
            "s/",
            "s/a",
            "s/a/b",
            "/",
            "1,",
            "a",
            "s/[/b/",
            "s/\\(a/b/",
            "\\",
            "$",
            "!",
        ] {
            assert_eq!(edited(script.as_bytes(), false, b"x\n"), None, "{script}");
        }
    }
}
