//! What a script learns of the words that the kernel is told. Only the running
//! system has a file with them. Where a boot loader's files say which words
//! these are, what is asked of it can be answered: `grep -q x /proc/cmdline`.

use super::run::Field;
use super::MARK;

pub(crate) const LINE: &[u8] = b"/proc/cmdline";
/// `1` where one of these words is `fips=1`.
pub(crate) const FIPS: &[u8] = b"/proc/sys/crypto/fips_enabled";

pub(super) fn is_told(file: &[u8]) -> bool {
    file == LINE || file == FIPS
}

/// Whether a file, or what `sysctl` is asked for, goes by these words.
pub(super) fn goes_by_the_line(word: &[u8]) -> bool {
    word == LINE || word.windows(12).any(|part| part == b"fips_enabled")
}

/// What a boot loader puts there by itself, and in no file.
const OF_LOADERS: [&[u8]; 2] = [b"BOOT_IMAGE=", b"initrd="];

/// Go behind `[a-z]`, `[]x]`, `[^]x]` or `[[:space:]x]`.
fn one_of_these(letters: &mut impl Iterator<Item = u8>) {
    let mut first = letters.next();
    if first == Some(b'^') {
        first = letters.next();
    }
    let mut now = first.map(|letter| if letter == b']' { b'x' } else { letter });
    let mut before = b'x';
    let mut in_a_class = false;
    while let Some(letter) = now {
        match (before, letter) {
            (b'[', b':' | b'.' | b'=') => in_a_class = true,
            (_, b']') if in_a_class => in_a_class = false,
            (_, b']') => return,
            _ => {}
        }
        before = letter;
        now = letters.next();
    }
}

/// What `grep` is asked.
struct Asks<'a> {
    pattern: &'a [u8],
    is_extended: bool,
    is_text: bool,
    any_case: bool,
    is_whole: bool,
}

impl<'a> Asks<'a> {
    /// With the files it is told. `None` where one of its options is another one.
    fn of(first: &[u8], mut rest: &'a [Field]) -> Option<(Asks<'a>, &'a [Field])> {
        let mut asks = Asks {
            pattern: b"",
            is_extended: first == b"egrep",
            is_text: first == b"fgrep",
            any_case: false,
            is_whole: false,
        };
        while let [one, behind @ ..] = rest {
            let options = match &one.text[..] {
                b"--quiet" | b"--silent" => &b"q"[..],
                [b'-', letters @ ..] if letters.first().is_some_and(|b| *b != b'-') => letters,
                _ => break,
            };
            rest = behind;
            for (at, letter) in options.iter().enumerate() {
                match letter {
                    b'q' | b's' | b'h' | b'o' => {}
                    b'E' | b'P' => asks.is_extended = true,
                    b'F' => asks.is_text = true,
                    b'i' => asks.any_case = true,
                    b'w' | b'x' => asks.is_whole = true,
                    b'e' if at + 1 == options.len() => {}
                    _ => return None,
                }
            }
            if options.ends_with(b"e") {
                break;
            }
        }
        let (pattern, files) = rest.split_first()?;
        let is_known = pattern.is_sure && !pattern.text.contains(&MARK);
        asks.pattern = &pattern.text;
        (is_known && !pattern.text.is_empty()).then_some((asks, files))
    }

    /// Whether every letter stands for itself.
    fn is_plain(&self) -> bool {
        self.is_text
            || !self
                .pattern
                .iter()
                .any(|b| b"\\[]*.^$(){}|?+\n".contains(b))
    }

    /// The runs of letters that stand in each line that fits, for each of the
    /// ways in which one can: `a.*b|c` has two. What is in brackets is left out.
    fn needs(&self) -> Vec<Vec<Vec<u8>>> {
        if self.is_text {
            let lines = self.pattern.split(|b| *b == b'\n');
            return lines.map(|line| vec![line.to_vec()]).collect();
        }
        let (mut ways, mut way, mut run) = (Vec::new(), Vec::new(), Vec::new());
        let mut depth = 0_usize;
        let mut letters = self.pattern.iter().copied();
        while let Some(letter) = letters.next() {
            let has_two_ways = b"(){}|?+".contains(&letter);
            let (sign, is_itself) = match letter {
                b'\\' => match letters.next().unwrap_or(b'n') {
                    // `\b`, `\<`, `\1`
                    next if next.is_ascii_alphanumeric() || b"<>`'".contains(&next) => {
                        (b'.', false)
                    }
                    next if b"(){}|?+".contains(&next) => (next, self.is_extended),
                    next => (next, true),
                },
                letter if has_two_ways => (letter, !self.is_extended),
                letter => (letter, !b"[*.^$\n".contains(&letter)),
            };
            if is_itself {
                run.extend((depth == 0).then_some(sign));
                continue;
            }
            if b"*?{".contains(&sign) {
                // The letter in front of it need not be there.
                run.pop();
            }
            if !run.is_empty() {
                way.push(std::mem::take(&mut run));
            }
            match sign {
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                b'|' | b'\n' if depth == 0 => ways.push(std::mem::take(&mut way)),
                b'{' => _ = letters.find(|b| *b == b'}'),
                b'[' => one_of_these(&mut letters),
                _ => {}
            }
        }
        way.extend((!run.is_empty()).then_some(run));
        ways.push(way);
        ways
    }

    /// Whether this text has a line that fits. `None` where that takes more than
    /// a look for letters.
    fn is_in(&self, text: &[u8]) -> Option<bool> {
        let small = |text: &[u8]| match self.any_case {
            true => text.to_ascii_lowercase(),
            false => text.to_vec(),
        };
        let has = |text: &[u8], part: &[u8]| text.windows(part.len()).any(|own| own == part);
        let text = small(text);
        if self.is_plain() && !self.is_whole && has(&text, &small(self.pattern)) {
            return Some(true);
        }
        let is_missing = |run: &Vec<u8>| {
            let of_a_loader = OF_LOADERS.iter().any(|own| has(own, run) || has(run, own));
            !run.is_empty() && !of_a_loader && !has(&text, &small(run))
        };
        let never = |way: &Vec<Vec<u8>>| way.iter().any(is_missing);
        self.needs().iter().all(never).then_some(false)
    }
}

/// What `grep` with these words says of a text, when it is asked about that:
/// from its file, or in any other way (`is_given`).
pub(super) fn finds(
    first: &[u8],
    rest: &[Field],
    is_given: bool,
    (file, text): (&[u8], &[u8]),
) -> Option<bool> {
    let (asks, files) = Asks::of(first, rest)?;
    let is_about_it = match files {
        [] => is_given,
        [one] => one.text == file,
        _ => false,
    };
    is_about_it.then(|| asks.is_in(text)).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn says(command: &str) -> Option<bool> {
        let field = |word: &str| Field {
            text: word.replace('~', " ").into_bytes(),
            is_sure: true,
            ..Field::default()
        };
        let fields: Vec<Field> = command.split(' ').map(field).collect();
        let line = b"root=/dev/vda1 ro own=yes quiet";
        finds(&fields[0].text, &fields[1..], false, (LINE, line))
    }

    #[test]
    fn what_grep_says_of_the_line_is_known_where_letters_tell() {
        for (command, is) in [
            ("grep -q own=yes /proc/cmdline", Some(true)),
            ("grep -qs own=no /proc/cmdline", Some(false)),
            ("grep own=no /proc/cmdline", Some(false)),
            ("grep -q -e own=no /proc/cmdline", Some(false)),
            ("grep -qi OWN=YES /proc/cmdline", Some(true)),
            ("grep -qi OWN=NO /proc/cmdline", Some(false)),
            ("grep -q OWN=YES /proc/cmdline", Some(false)),
            // As a word, or in a pattern: that it is there is not all.
            ("grep -qw own /proc/cmdline", None),
            ("grep -qw other /proc/cmdline", Some(false)),
            ("grep -qE (^|~)own=no(~|$) /proc/cmdline", Some(false)),
            ("grep -qE (^|~)own=yes(~|$) /proc/cmdline", None),
            (
                "grep -q \\(^\\|~\\)own=no\\(~\\|$\\) /proc/cmdline",
                Some(false),
            ),
            ("egrep -q own=no|own=never /proc/cmdline", Some(false)),
            ("egrep -q own=no|own=yes /proc/cmdline", None),
            // A bar is one like any other there.
            ("grep -q own=no|own=yes /proc/cmdline", Some(false)),
            ("grep -q own=no\\|own=yes /proc/cmdline", None),
            // The last letter need not be there.
            ("grep -q own=yesx* /proc/cmdline", None),
            ("grep -qE own=yesx? /proc/cmdline", None),
            ("grep -qE own=yesx+ /proc/cmdline", Some(false)),
            ("grep -qE own=yesx{0,1}~quiet /proc/cmdline", None),
            ("grep -q [[:space:]]own=never /proc/cmdline", Some(false)),
            ("grep -q [[:space:]]own=yes /proc/cmdline", None),
            ("grep -q [^[:alnum:]_]own=yes /proc/cmdline", None),
            ("grep -q [^]a]own=yes /proc/cmdline", None),
            ("grep -q [^]a]own=no /proc/cmdline", Some(false)),
            ("grep -q []a]own=yes /proc/cmdline", None),
            ("grep -q \\bown=yes\\b /proc/cmdline", None),
            ("grep -q \\.own /proc/cmdline", Some(false)),
            ("grep -qF own.yes /proc/cmdline", Some(false)),
            ("grep -q own.yes /proc/cmdline", None),
            // A boot loader puts it there, whatever its files say.
            ("grep -q BOOT_IMAGE /proc/cmdline", None),
            // Another question, or about another file.
            ("grep -qv own=no /proc/cmdline", None),
            ("grep -c own=no /proc/cmdline", None),
            ("grep -q own=no /etc/x", None),
            ("grep -q own=no /proc/cmdline /etc/x", None),
            ("grep -q own=no", None),
        ] {
            assert_eq!(says(command), is, "{command}");
        }
    }
}
