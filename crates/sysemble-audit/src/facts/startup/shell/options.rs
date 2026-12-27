//! What `getopt(1)` of util-linux makes of the words that a script is given: the
//! options first, each with its value, then `--` and all others. The script goes
//! through that instead of its own words.

use super::MARK;

/// The options that a script takes.
#[derive(Default)]
struct Takes {
    /// `ab:c::`
    short: Vec<u8>,
    /// `all`, `file:`, `color::`
    long: Vec<Vec<u8>>,
    /// `-file` is `--file`.
    long_with_one: bool,
    is_plain: bool,
}

/// Whether an option has a value, and which one it is of all with this
/// beginning.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    None,
    One,
    /// Only one that is joined to it: `--color=red`.
    Perhaps,
}

impl Value {
    fn behind(colons: &[u8]) -> Value {
        match colons {
            [b':', b':', ..] => Value::Perhaps,
            [b':', ..] => Value::One,
            _ => Value::None,
        }
    }
}

impl Takes {
    fn short(&self, letter: u8) -> Option<Value> {
        let at = self
            .short
            .iter()
            .position(|b| *b == letter && letter != b':')?;
        Some(Value::behind(&self.short[at + 1..]))
    }

    /// `--verb` is `--verbose` where no other one begins so.
    fn long(&self, name: &[u8]) -> Option<(&[u8], Value)> {
        let parts = |own: &'_ Vec<u8>| {
            let end = own.iter().position(|b| *b == b':').unwrap_or(own.len());
            (end, Value::behind(&own[end..]))
        };
        let begins = self
            .long
            .iter()
            .filter(|own| own[..parts(own).0].starts_with(name));
        let mut begins = begins.map(|own| (&own[..parts(own).0], parts(own).1));
        let first = begins.clone().find(|(own, _)| *own == name);
        first.or_else(|| begins.next().filter(|_| begins.next().is_none()))
    }
}

/// The words of its own that a `getopt` has a value for.
fn has_a_value(word: &[u8]) -> bool {
    let long = [&b"--options"[..], b"--longoptions", b"--name", b"--shell"];
    let is_long = word.len() > 3 && long.iter().any(|own| own.starts_with(word));
    is_long || matches!(word, [b'-', b'o' | b'l' | b'n' | b's'])
}

/// What it puts out for these words, the first of which is `getopt`, and whether
/// it has nothing to say against them. What only the running system knows stands
/// in them between marks, and with each of them whether it is one word whatever
/// that is. `None` where nobody can tell which of them are options.
pub(super) fn sorted(words: &[(Vec<u8>, bool)]) -> Option<(Vec<u8>, bool)> {
    let mut takes = Takes::default();
    let mut has_short = false;
    let mut rest = words.get(1..)?;
    // `getopt ab: "$@"`: the older way, without quotes.
    takes.is_plain = !rest.first()?.0.starts_with(b"-");
    while let [(word, _), more @ ..] = rest {
        if !word.starts_with(b"-") || word == b"-" {
            break;
        }
        rest = more;
        if word == b"--" {
            break;
        }
        let (name, value) = match word.iter().position(|b| *b == b'=') {
            Some(at) if word.starts_with(b"--") => (&word[..at], word[at + 1..].to_vec()),
            _ if word.len() > 2 && !word.starts_with(b"--") && has_a_value(&word[..2]) => {
                (&word[..2], word[2..].to_vec())
            }
            _ if has_a_value(word) => {
                let (value, more) = rest.split_first()?;
                rest = more;
                (&word[..], value.0.clone())
            }
            _ => (&word[..], Vec::new()),
        };
        if value.contains(&MARK) && !matches!(name, b"-n" | b"--name") {
            return None;
        }
        match name {
            b"-n" | b"-s" | b"-q" | b"-Q" | b"--name" | b"--shell" | b"--quiet" => {}
            b"-o" => (takes.short, has_short) = (value, true),
            b"-l" => takes.long.extend(names(&value)),
            b"-a" | b"--alternative" => takes.long_with_one = true,
            b"-u" | b"--unquoted" => takes.is_plain = true,
            _ if b"--options".starts_with(name) => (takes.short, has_short) = (value, true),
            _ if b"--longoptions".starts_with(name) => takes.long.extend(names(&value)),
            // `-T` says only which one it is.
            _ => return None,
        }
    }
    if !has_short {
        let (first, more) = rest.split_first()?;
        (takes.short, rest) = (first.0.clone(), more);
    }
    if takes.short.contains(&MARK) {
        return None;
    }
    sort(&takes, rest)
}

/// `all,file:,color::`
fn names(text: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    let all = text.split(|b| *b == b',' || b.is_ascii_whitespace());
    all.filter(|name| !name.is_empty()).map(<[u8]>::to_vec)
}

fn sort(takes: &Takes, words: &[(Vec<u8>, bool)]) -> Option<(Vec<u8>, bool)> {
    let (mut out, mut knows_all) = (Vec::new(), true);
    let mut others: Vec<&[u8]> = Vec::new();
    // `+ab`: the first other word ends them. `-ab`: each stays where it is.
    let (stops, stays) = (takes.short.starts_with(b"+"), takes.short.starts_with(b"-"));
    let mut rest = words.iter().map(|(word, is_one)| (&word[..], *is_one));
    while let Some((word, is_one)) = rest.next() {
        if word == b"--" {
            others.extend(rest.by_ref().map(|(word, _)| word));
            break;
        }
        if !is_an_option(word, is_one)? {
            match () {
                () if stays => push(&mut out, &[], Some(word), takes.is_plain),
                () => others.push(word),
            }
            if stops {
                others.extend(rest.by_ref().map(|(word, _)| word));
            }
            continue;
        }
        let dashes = if word.starts_with(b"--") { 2 } else { 1 };
        let sign = word.iter().position(|b| *b == b'=');
        let end = sign.unwrap_or(word.len());
        let name = &word[dashes..end];
        // `-v` is the short one, where there is one.
        let has_more = |word: &[u8]| word.len() > 2 || takes.short(word[1]).is_none();
        let can_be_long = dashes == 2 || (takes.long_with_one && has_more(word));
        let long = can_be_long.then(|| takes.long(name)).flatten();
        if dashes == 2 || long.is_some() {
            if name.contains(&MARK) {
                return None;
            }
            // It says that it does not know that one, and leaves it out.
            let Some((name, value)) = long else {
                knows_all = false;
                continue;
            };
            let joined = sign.map(|at| &word[at + 1..]);
            let value = match value {
                Value::None => None,
                Value::One => match joined {
                    Some(joined) => Some(joined),
                    None => Some(rest.next()?.0),
                },
                Value::Perhaps => Some(joined.unwrap_or_default()),
            };
            push(&mut out, &[b"--", name].concat(), value, takes.is_plain);
            continue;
        }
        let mut letters = &word[1..];
        while let [letter, more @ ..] = letters {
            letters = more;
            if *letter == MARK {
                return None;
            }
            let value = match takes.short(*letter) {
                None => {
                    knows_all = false;
                    continue;
                }
                Some(Value::None) => None,
                Some(Value::One) if letters.is_empty() => Some(rest.next()?.0),
                Some(_) => Some(std::mem::take(&mut letters)),
            };
            push(&mut out, &[b'-', *letter], value, takes.is_plain);
        }
    }
    push(&mut out, b"--", None, takes.is_plain);
    for word in others {
        push(&mut out, &[], Some(word), takes.is_plain);
    }
    Some((out, knows_all))
}

/// `None` when only the running system knows. What has a `/` in it is taken for
/// a path, and `"$file"` for one word that is no option: whoever has options in
/// a variable leaves out the quotes, or it could not be empty.
fn is_an_option(word: &[u8], is_one: bool) -> Option<bool> {
    match word {
        [b'-', _, ..] => Some(true),
        [MARK, ..] if !is_one => {
            let mut known = word.split(|b| *b == MARK).step_by(2);
            known.any(|part| part.contains(&b'/')).then_some(false)
        }
        _ => Some(false),
    }
}

fn push(out: &mut Vec<u8>, option: &[u8], value: Option<&[u8]>, is_plain: bool) {
    if !option.is_empty() {
        out.push(b' ');
        out.extend(option);
    }
    let Some(value) = value else {
        return;
    };
    out.push(b' ');
    match value {
        value if is_plain => out.extend(value),
        // With marks in it, so that these are seen.
        value if value.contains(&MARK) => {
            out.push(b'"');
            for (index, part) in value.split(|b| *b == MARK).enumerate() {
                if index > 0 {
                    out.push(MARK);
                }
                for byte in part {
                    let is_sign = index % 2 == 0 && b"\"$`\\".contains(byte);
                    out.extend(is_sign.then_some(b'\\'));
                    out.push(*byte);
                }
            }
            out.push(b'"');
        }
        value => {
            out.push(b'\'');
            for byte in value {
                match byte {
                    b'\'' => out.extend(b"'\\''"),
                    byte => out.push(*byte),
                }
            }
            out.push(b'\'');
        }
    }
}

/// What `getopts` finds next.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Next {
    /// What its variable has in it then, and what `OPTARG` has, with whether that
    /// is so for sure.
    pub name: Vec<u8>,
    pub value: Option<(Vec<u8>, bool)>,
    /// Where it goes on: at which word, from 1 on, and at which letter of it.
    pub at: (usize, usize),
    /// There was one.
    pub is_one: bool,
}

/// `getopts ab: x`, for the words that it looks through: `word` says each one with
/// its marks, nothing behind the last one, and nothing at all where nobody knows.
/// So does this.
pub(super) fn next_option(
    known: &[u8],
    word: impl Fn(usize) -> Option<Option<(Vec<u8>, bool)>>,
    (index, letter): (usize, usize),
) -> Option<Next> {
    let ends = |index: usize| Next {
        name: b"?".to_vec(),
        value: None,
        at: (index, 1),
        is_one: false,
    };
    let Some((own, true)) = word(index)? else {
        return word(index)?.is_none().then(|| ends(index));
    };
    if letter == 1 {
        match &own[..] {
            [MARK, ..] => return None,
            b"--" => return Some(ends(index + 1)),
            [b'-', _, ..] => {}
            _ => return Some(ends(index)),
        }
    }
    let option = *own.get(letter).filter(|option| **option != MARK)?;
    let is_last = own.len() == letter + 1;
    let behind = match is_last {
        true => (index + 1, 1),
        false => (index, letter + 1),
    };
    // With `:` in front it leaves it to the script to say what is wrong.
    let is_silent = known.starts_with(b":");
    let itself = is_silent.then(|| (vec![option], true));
    let found = known
        .iter()
        .position(|own| *own == option && option != b':');
    let (name, value, at) = match found {
        None => (b'?', itself, behind),
        Some(at) if known.get(at + 1) != Some(&b':') => (option, None, behind),
        Some(_) if !is_last => (
            option,
            Some((own[letter + 1..].to_vec(), true)),
            (index + 1, 1),
        ),
        Some(_) => match word(index + 1)? {
            Some(value) => (option, Some(value), (index + 2, 1)),
            None => (if is_silent { b':' } else { b'?' }, itself, (index + 1, 1)),
        },
    };
    Some(Next {
        name: vec![name],
        value,
        at,
        is_one: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_come_first_each_with_its_value() {
        let told = |words: &str| -> String {
            let words = words.replace('~', "\0");
            // One in quotes stands between `"` here.
            let one = |word: &str| match word.strip_prefix('"') {
                Some(word) => (word.trim_end_matches('"').into(), true),
                None => (word.into(), false),
            };
            let words: Vec<(Vec<u8>, bool)> = words.split('|').map(one).collect();
            let Some((out, knows_all)) = sorted(&words) else {
                return "?".to_string();
            };
            let says = if knows_all { "" } else { " !" };
            String::from_utf8(out).unwrap().replace('\0', "~") + says
        };
        // The right side of each is what getopt of util-linux 2.39 puts out.
        for (words, wanted) in [
            (
                "getopt|-o|ab:c::|--|-a|x|-b|y z|-cq|-c|--|-a",
                " -a -b 'y z' -c 'q' -c '' -- 'x' '-a'",
            ),
            (
                "getopt|-o|ab:|-l|all,file:,colour::|--|--file=x|--al|--colour|r|-ab1",
                " --file 'x' --all --colour '' -a -b '1' -- 'r'",
            ),
            (
                "getopt|-o|h|--long|help|--long|size,mod|--|/x|--si|it's",
                " --size -- '/x' 'it'\\''s'",
            ),
            ("getopt|--options=a|--name|x|--|-a", " -a --"),
            ("getopt|-n|x|-ofo:|--|-f|-|-o|-f", " -f -o '-f' -- '-'"),
            ("getopt|-o|+a|--|x|-a", " -- 'x' '-a'"),
            ("getopt|-o|-a|--|x|-a|y", " 'x' -a 'y' --"),
            (
                "getopt|-a|-o|v|-l|verbose,file:|--|-verbose|-v|-file|x",
                " --verbose -v --file 'x' --",
            ),
            ("getopt|-u|-o|a|--|x y|-a", " -a -- x y"),
            ("getopt|ab:|-b|c d|x|-a", " -b c d -a -- x"),
            ("getopt|--|ab:|-b|c|x", " -b 'c' -- 'x'"),
            // It says that it does not know them, and leaves them out.
            ("getopt|-o|a|-l|all|--|-xa|--other|--all", " -a --all -- !"),
            // What only the running system knows.
            (
                "getopt|-o|f:|-l|unpack|--|~$X~/a|-f|~$Y~",
                " -f \"~$Y~\" -- \"~$X~/a\"",
            ),
            (
                "getopt|-o|f:|-l|dir:|--|--dir=a$b~$Y~",
                " --dir \"a\\$b~$Y~\" --",
            ),
            ("getopt|-o|f:|--|-f~$Y~", " -f \"~$Y~\" --"),
            ("getopt|-o|f:|--|~$X~", "?"),
            ("getopt|-o|f:|--|\"~$X~\"|-f|y", " -f 'y' -- \"~$X~\""),
            ("getopt|-o|f:|--|x~$X~", " -- \"x~$X~\""),
            ("getopt|-o|f|--|-~$X~", "?"),
            ("getopt|-l|a|--|--~$X~", "?"),
            ("getopt|-o|~$X~|--|-a", "?"),
            ("getopt|-T", "?"),
            ("getopt", "?"),
        ] {
            assert_eq!(told(words), wanted, "{words}");
        }
    }
}
