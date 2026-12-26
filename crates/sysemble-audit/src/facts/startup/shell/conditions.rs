//! What a script asks before it does something, as far as the answer is known:
//! `[ "$1" = start ]`, `case x in y)`, `$((a + 1))`.

use super::run::{Disk, Field};
use super::MARK;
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

/// Of a file: `[ -x path ]`. A path that does not begin at the root is below
/// `went`.
fn of_a_file(disk: Option<&dyn Disk>, went: Option<&[u8]>, sign: u8, path: &Field) -> Option<bool> {
    let path = Some(path).filter(|path| is_known(path) && !path.text.is_empty())?;
    let whole = super::whole(&path.text, went)?;
    disk?.is(sign, &whole)
}

/// What is asked with `[`, `test` or `[[`, without these words.
pub(super) fn answer(
    words: &[Field],
    disk: Option<&dyn Disk>,
    went: Option<&[u8]>,
) -> Option<bool> {
    let is = |at: usize, text: &str| {
        let own = words.get(at);
        own.is_some_and(|own| !own.is_quoted && own.text == text.as_bytes())
    };
    let again = |words: &[Field]| answer(words, disk, went);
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
        [_, one] if is(0, "!") => return again(std::slice::from_ref(one)).map(|is| !is),
        [sign, one] => {
            return match &sign.text[..] {
                b"-n" => again(std::slice::from_ref(one)),
                b"-z" => again(std::slice::from_ref(one)).map(|is| !is),
                [b'-', letter] => of_a_file(disk, went, *letter, one),
                _ => None,
            };
        }
        [one, sign, other] if !is(0, "!") && !is(0, "(") => {
            let known = is_known(one) && is_known(other);
            return match &sign.text[..] {
                // Between `[[` and `]]` it is a pattern.
                b"=" | b"==" | b"!=" if has_pattern(&other.text) && !other.is_quoted => None,
                b"=" | b"==" => known.then(|| one.text == other.text),
                b"!=" => known.then(|| one.text != other.text),
                b"-eq" => Some(number(one)? == number(other)?),
                b"-ne" => Some(number(one)? != number(other)?),
                b"-lt" => Some(number(one)? < number(other)?),
                b"-le" => Some(number(one)? <= number(other)?),
                b"-gt" => Some(number(one)? > number(other)?),
                b"-ge" => Some(number(one)? >= number(other)?),
                b"-a" | b"&&" => both(again(&words[..1]), again(&words[2..])),
                b"-o" | b"||" => either(again(&words[..1]), again(&words[2..])),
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
            either(again(&words[..at]), again(&words[at + 1..]))
        }
        (None, Some(at)) if at > first && at < last => {
            both(again(&words[..at]), again(&words[at + 1..]))
        }
        _ if is(0, "!") => again(&words[1..]).map(|is| !is),
        _ if is(0, "(") && is(last, ")") => again(&words[1..last]),
        _ => None,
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
