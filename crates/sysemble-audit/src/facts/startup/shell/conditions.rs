//! What a script asks before it does something, as far as the answer is known:
//! `[ "$1" = start ]`, `case x in y)`, `$((a + 1))`.

use super::run::{Disk, Field};
use super::MARK;
use crate::sed;
use crate::text::{fits, has_pattern};

/// Both, as far as each is known.
fn both(one: Option<bool>, other: Option<bool>) -> Option<bool> {
    match (one, other) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

pub(super) fn either(one: Option<bool>, other: Option<bool>) -> Option<bool> {
    both(one.map(|is| !is), other.map(|is| !is)).map(|is| !is)
}

fn is_known(field: &Field) -> bool {
    field.is_sure && !field.text.contains(&MARK)
}

fn number(field: &Field) -> Option<i64> {
    let text = std::str::from_utf8(&field.text).ok()?;
    text.trim().parse().ok().filter(|_| is_known(field))
}

/// `[[ $1 =~ ^-?1$ ]]`: the pattern stands there as it is written, and is known
/// where nothing in it is for the shell.
fn of_a_regex(word: &Field, pattern: &Field) -> Option<bool> {
    let pattern = pattern.text.strip_prefix(&[MARK])?.strip_suffix(&[MARK])?;
    let for_the_shell = |at: usize| match pattern[at] {
        b'"' | b'\'' | b'`' | MARK => true,
        b'$' => pattern
            .get(at + 1)
            .is_some_and(|next| !b")|".contains(next)),
        _ => false,
    };
    let is_plain = !(0..pattern.len()).any(for_the_shell);
    (is_plain && is_known(word)).then(|| sed::has_a_place(pattern, &word.text))?
}

/// Who can say what is asked with `[`, `test` or `[[`.
pub(super) struct Asks<'d> {
    pub disk: Option<&'d dyn Disk>,
    pub went: Option<&'d [u8]>,
    /// Between `[[` and `]]` the word behind `==` is a pattern.
    pub by_patterns: bool,
    /// The script has taken one by itself: `exec < /dev/tty1`.
    pub has_a_terminal: bool,
}

impl Asks<'_> {
    /// Of a file: `[ -x path ]`. A path that does not begin at the root is below
    /// [`Asks::went`].
    fn of_a_file(&self, sign: u8, path: &Field) -> Option<bool> {
        let path = Some(path).filter(|path| is_known(path) && !path.text.is_empty())?;
        let whole = super::whole(&path.text, self.went)?;
        self.disk?.is(sign, &whole)
    }

    /// `[ -t 0 ]`
    fn of_a_terminal(&self, number: &Field) -> Option<bool> {
        let number = Some(number).filter(|number| is_known(number) && !self.has_a_terminal)?;
        match &number.text[..] {
            [digit @ b'0'..=b'9'] => self.disk?.terminal(digit - b'0'),
            _ => None,
        }
    }

    /// What is asked, without the brackets.
    pub fn answer(&self, words: &[Field]) -> Option<bool> {
        let is = |at: usize, text: &str| {
            let own = words.get(at);
            own.is_some_and(|own| !own.is_quoted && own.text == text.as_bytes())
        };
        match words {
            [] => return Some(false),
            [one] => {
                let has_letters = one
                    .text
                    .split(|b| *b == MARK)
                    .step_by(2)
                    .any(|part| !part.is_empty());
                return match has_letters {
                    // Another value may have none.
                    true => (one.is_sure || one.text.contains(&MARK)).then_some(true),
                    false => is_known(one).then_some(false),
                };
            }
            [_, one] if is(0, "!") => return self.answer(std::slice::from_ref(one)).map(|is| !is),
            [sign, one] => {
                return match &sign.text[..] {
                    b"-n" => self.answer(std::slice::from_ref(one)),
                    b"-z" => self.answer(std::slice::from_ref(one)).map(|is| !is),
                    b"-t" => self.of_a_terminal(one),
                    [b'-', letter] => self.of_a_file(*letter, one),
                    _ => None,
                };
            }
            [one, sign, other] if !is(0, "!") && !is(0, "(") => {
                let known = is_known(one) && is_known(other);
                return match &sign.text[..] {
                    b"=" | b"==" | b"!=" if has_pattern(&other.text) && !other.is_quoted => {
                        let is_so = self.by_patterns.then(|| is_one(other, one)).flatten();
                        is_so.map(|is_so| is_so == (sign.text != b"!="))
                    }
                    b"=" | b"==" => known.then(|| one.text == other.text),
                    b"!=" => known.then(|| one.text != other.text),
                    b"=~" => of_a_regex(one, other),
                    b"-eq" => Some(number(one)? == number(other)?),
                    b"-ne" => Some(number(one)? != number(other)?),
                    b"-lt" => Some(number(one)? < number(other)?),
                    b"-le" => Some(number(one)? <= number(other)?),
                    b"-gt" => Some(number(one)? > number(other)?),
                    b"-ge" => Some(number(one)? >= number(other)?),
                    b"-a" | b"&&" => both(self.answer(&words[..1]), self.answer(&words[2..])),
                    b"-o" | b"||" => either(self.answer(&words[..1]), self.answer(&words[2..])),
                    _ => None,
                };
            }
            _ => {}
        }
        // `a -o b -a c`: what is in brackets belongs together.
        let mut open = 0;
        let (mut or, mut and) = (None, None);
        for at in 0..words.len() {
            match () {
                () if is(at, "(") => open += 1,
                () if is(at, ")") => open -= 1,
                () if open != 0 => {}
                () if is(at, "-o") || is(at, "||") => or = or.or(Some(at)),
                () if is(at, "-a") || is(at, "&&") => and = and.or(Some(at)),
                () => {}
            }
        }
        let (first, last) = (0, words.len() - 1);
        match (or, and) {
            (Some(at), _) if at > first && at < last => {
                either(self.answer(&words[..at]), self.answer(&words[at + 1..]))
            }
            (None, Some(at)) if at > first && at < last => {
                both(self.answer(&words[..at]), self.answer(&words[at + 1..]))
            }
            _ if is(0, "!") => self.answer(&words[1..]).map(|is| !is),
            _ if is(0, "(") && is(last, ")") => self.answer(&words[1..last]),
            _ => None,
        }
    }
}

/// Whether a word is one that a branch of `case` is for.
pub(super) fn is_one(pattern: &Field, word: &Field) -> Option<bool> {
    if pattern.text == b"*" && !pattern.is_quoted {
        return Some(true);
    }
    let has_a_class = pattern.text.windows(2).any(|two| two == b"[:");
    if has_a_class || !is_known(pattern) || !is_known(word) {
        return None;
    }
    // Among names of files a dot in front is something else than here.
    Some(fits(
        &[b"x", &pattern.text[..]].concat(),
        &[b"x", &word.text[..]].concat(),
    ))
}
