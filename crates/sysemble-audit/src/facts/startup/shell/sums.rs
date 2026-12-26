//! What is counted: `$((a + 1))`, `((a > 1))`, `let a=1`, and which variables
//! get another value by that. "Shell Arithmetic" in the manual of bash.

use std::collections::BTreeMap;

use super::syntax::{closing, is_name};
use super::MARK;

/// Brackets in brackets. Nobody writes more than a few.
const DEEP: usize = 20;
/// Letters of `x[…]` that are looked at to find its end.
const INDEX_MAX: usize = 256;

/// A sum, as far as it is known, and the variables that it sets on the way;
/// `None` where only the running system knows which value one gets, or whether
/// it gets one.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Sum {
    pub value: Option<i64>,
    pub set: BTreeMap<Vec<u8>, Option<i64>>,
}

/// `value` says what stands for a name.
pub(super) fn sum(text: &[u8], value: &mut dyn FnMut(&[u8]) -> Option<i64>) -> Sum {
    let mut count = Count {
        rest: text,
        value,
        set: BTreeMap::new(),
        runs: Some(true),
        deep: 0,
        is_lost: false,
    };
    let found = count.all();
    if count.next().is_none() && !count.is_lost {
        return Sum {
            value: found,
            set: count.set,
        };
    }
    let all = names(text).into_iter().filter(|(_, is_set)| *is_set);
    Sum {
        value: None,
        set: all.map(|(name, _)| (name.to_vec(), None)).collect(),
    }
}

/// `10`, `0x1f`, and `010`, which is eight. What is empty counts as nothing.
pub(super) fn number(text: &[u8]) -> Option<i64> {
    let text = std::str::from_utf8(text).ok()?.trim();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text),
    };
    let is_number = |digits: &str| digits.starts_with(|c: char| c.is_ascii_digit());
    let found = match digits.strip_prefix('0') {
        _ if digits.is_empty() && sign == 1 => Ok(0),
        _ if !is_number(digits) => return None,
        Some("") => Ok(0),
        Some(rest) => match rest.strip_prefix(['x', 'X']) {
            Some(rest) => i64::from_str_radix(rest, 16),
            None => i64::from_str_radix(rest, 8),
        },
        None => digits.parse(),
    };
    found.ok()?.checked_mul(sign)
}

const SETS: &[&[u8]] = &[
    b"<<=", b">>=", b"+=", b"-=", b"*=", b"/=", b"%=", b"&=", b"^=", b"|=", b"=",
];

/// The sign that gives a name another value, when one stands here.
fn sets(rest: &[u8]) -> Option<&'static [u8]> {
    let is_equal = rest.starts_with(b"==");
    let mut all = SETS.iter().filter(|_| !is_equal);
    all.find(|sign| rest.starts_with(sign)).copied()
}

/// The names in such a text, and whether each may get another value by it.
pub(super) fn names(text: &[u8]) -> Vec<(&[u8], bool)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        // `$#`, `$1`
        let of_the_words = |b: &u8| b.is_ascii_digit() || b"#@*".contains(b);
        if text[at] == b'$' && text.get(at + 1).is_some_and(of_the_words) {
            found.push((&text[at + 1..at + 2], false));
            at += 2;
            continue;
        }
        let length = text[at..].iter().take_while(|b| is_name(**b)).count();
        let name = &text[at..at + length];
        if length > 0 && !name[0].is_ascii_digit() {
            let mut rest = text[at + length..].trim_ascii_start();
            if rest.starts_with(b"[") {
                let near = &rest[1..rest.len().min(INDEX_MAX)];
                let end = closing(near, b'[', b']') + 2;
                rest = rest[end.min(rest.len())..].trim_ascii_start();
            }
            let before = text[..at].trim_ascii_end();
            let counts = |text: &[u8], ends: bool| {
                [&b"++"[..], b"--"].iter().any(|sign| match ends {
                    true => text.ends_with(sign),
                    false => text.starts_with(sign),
                })
            };
            let is_set = sets(rest).is_some() || counts(rest, false) || counts(before, true);
            found.push((name, is_set));
        }
        at += length.max(1);
    }
    found
}

/// The signs between two parts. The higher ones bind closer; of two with the
/// same beginning the longer one stands first.
const SIGNS: &[(&[u8], u8)] = &[
    (b"**", 11),
    (b"<<", 8),
    (b">>", 8),
    (b"<=", 7),
    (b">=", 7),
    (b"==", 6),
    (b"!=", 6),
    (b"&&", 2),
    (b"||", 1),
    (b"*", 10),
    (b"/", 10),
    (b"%", 10),
    (b"+", 9),
    (b"-", 9),
    (b"<", 7),
    (b">", 7),
    (b"&", 5),
    (b"^", 4),
    (b"|", 3),
];

/// `one sign other`, where both are known or one is enough.
fn of_both(one: Option<i64>, sign: &[u8], other: Option<i64>) -> Option<i64> {
    let is_nothing = |side: Option<i64>| side == Some(0);
    let is_something = |side: Option<i64>| side.is_some_and(|value| value != 0);
    match sign {
        b"&&" if is_nothing(one) || is_nothing(other) => return Some(0),
        b"||" if is_something(one) || is_something(other) => return Some(1),
        _ => {}
    }
    let (one, other) = (one?, other?);
    let by = u32::try_from(other).ok();
    match sign {
        b"**" => one.checked_pow(by?),
        b"*" => one.checked_mul(other),
        b"/" => one.checked_div(other),
        b"%" => one.checked_rem(other),
        b"+" => one.checked_add(other),
        b"-" => one.checked_sub(other),
        b"<<" => one.checked_shl(by?),
        b">>" => one.checked_shr(by?),
        b"<=" => Some((one <= other).into()),
        b">=" => Some((one >= other).into()),
        b"<" => Some((one < other).into()),
        b">" => Some((one > other).into()),
        b"==" => Some((one == other).into()),
        b"!=" => Some((one != other).into()),
        b"&" => Some(one & other),
        b"^" => Some(one ^ other),
        b"|" => Some(one | other),
        b"&&" => Some(1),
        _ => Some(0),
    }
}

struct Count<'t, 'v> {
    rest: &'t [u8],
    value: &'v mut dyn FnMut(&[u8]) -> Option<i64>,
    set: BTreeMap<Vec<u8>, Option<i64>>,
    /// Whether this part is counted at all: `a && b` does not come to `b` where
    /// `a` is nothing.
    runs: Option<bool>,
    deep: usize,
    /// Something stands there that is not read here.
    is_lost: bool,
}

impl<'t> Count<'t, '_> {
    fn next(&mut self) -> Option<u8> {
        // Quotes are no part of a sum.
        let is_blank = |b: &u8| b.is_ascii_whitespace() || *b == b'"';
        while let [first, rest @ ..] = self.rest {
            if !is_blank(first) {
                return Some(*first);
            }
            self.rest = rest;
        }
        None
    }

    fn takes(&mut self, sign: &[u8]) -> bool {
        self.next();
        let rest = self.rest.strip_prefix(sign);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn has_to_be(&mut self, sign: &[u8]) {
        let is_there = self.takes(sign);
        self.is_lost |= !is_there;
    }

    /// The first letters, and go on behind them.
    fn letters(&mut self, count: usize) -> &'t [u8] {
        let (first, rest) = self.rest.split_at(count.min(self.rest.len()));
        self.rest = rest;
        first
    }

    fn name(&mut self) -> &'t [u8] {
        self.letters(self.rest.iter().take_while(|b| is_name(**b)).count())
    }

    fn of(&mut self, name: &[u8]) -> Option<i64> {
        let own = self.set.get(name).copied();
        own.unwrap_or_else(|| (self.value)(name))
    }

    fn is_now(&mut self, name: &[u8], value: Option<i64>) {
        match self.runs {
            Some(true) => _ = self.set.insert(name.to_vec(), value),
            None => _ = self.set.insert(name.to_vec(), None),
            Some(false) => {}
        }
    }

    fn where_it_is<T>(&mut self, is: Option<bool>, look: impl FnOnce(&mut Self) -> T) -> T {
        let runs = match (self.runs, is) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        };
        let before = std::mem::replace(&mut self.runs, runs);
        let found = look(self);
        self.runs = before;
        found
    }

    /// `a, b`: the last one counts.
    fn all(&mut self) -> Option<i64> {
        loop {
            let one = self.one();
            if self.is_lost || !self.takes(b",") {
                return one;
            }
        }
    }

    /// `a = b`, or `a ? b : c`.
    fn one(&mut self) -> Option<i64> {
        if self.is_too_deep() {
            return None;
        }
        self.next();
        let from = self.rest;
        let name = self.name();
        let is_a_name = name.first().is_some_and(|b| !b.is_ascii_digit());
        let has_an_index = is_a_name && self.has_an_index();
        self.next();
        let found = match sets(self.rest).filter(|_| is_a_name) {
            Some(sign) => {
                self.letters(sign.len());
                let other = self.one();
                let value = match sign {
                    b"=" => other,
                    _ => of_both(self.of(name), &sign[..sign.len() - 1], other),
                };
                let value = value.filter(|_| !has_an_index);
                self.is_now(name, value);
                value
            }
            None => {
                self.rest = from;
                self.choice()
            }
        };
        self.deep -= 1;
        found
    }

    fn is_too_deep(&mut self) -> bool {
        self.is_lost |= self.deep >= DEEP;
        self.deep += usize::from(!self.is_lost);
        self.is_lost
    }

    /// `x[…]`: only the running system knows which of them it is.
    fn has_an_index(&mut self) -> bool {
        let is_there = self.rest.starts_with(b"[");
        if is_there {
            self.letters(closing(&self.rest[1..], b'[', b']') + 2);
        }
        is_there
    }

    fn choice(&mut self) -> Option<i64> {
        let first = self.both(1);
        if !self.takes(b"?") {
            return first;
        }
        let is = first.map(|value| value != 0);
        let one = self.where_it_is(is, |it| it.one());
        self.has_to_be(b":");
        let other = self.where_it_is(is.map(|is| !is), |it| it.one());
        match is {
            Some(true) => one,
            Some(false) => other,
            None => one.filter(|_| one == other),
        }
    }

    /// `a sign b`, for the signs that bind at least so close.
    fn both(&mut self, least: u8) -> Option<i64> {
        let mut one = self.alone();
        while !self.is_lost && self.next().is_some() && sets(self.rest).is_none() {
            let mut all = SIGNS.iter().filter(|(_, level)| *level >= least);
            let sign = all.find(|(sign, _)| self.rest.starts_with(sign));
            // One that is part of a longer one is none.
            let longest = SIGNS.iter().find(|(sign, _)| self.rest.starts_with(sign));
            let Some((sign, level)) = sign.filter(|_| sign == longest) else {
                break;
            };
            self.letters(sign.len());
            let is = one.map(|value| (value != 0) == (*sign == b"&&"));
            let other = match *sign {
                b"&&" | b"||" => self.where_it_is(is, |it| it.both(level + 1)),
                b"**" => self.both(*level),
                _ => self.both(level + 1),
            };
            one = of_both(one, sign, other);
        }
        one
    }

    fn alone(&mut self) -> Option<i64> {
        if self.is_too_deep() {
            return None;
        }
        let found = self.a_part();
        self.deep -= 1;
        found
    }

    fn a_part(&mut self) -> Option<i64> {
        for (sign, by) in [(&b"++"[..], 1), (b"--", -1)] {
            let from = self.rest;
            if self.takes(sign) {
                self.next();
                let name = self.name();
                if name.first().is_none_or(u8::is_ascii_digit) {
                    // `--1`
                    self.rest = from;
                    break;
                }
                let is_one = !self.has_an_index();
                let value = self.of(name).filter(|_| is_one);
                let value = value.and_then(|value| value.checked_add(by));
                self.is_now(name, value);
                return value;
            }
        }
        match self.next() {
            Some(sign @ (b'!' | b'~' | b'-' | b'+')) => {
                self.letters(1);
                let value = self.alone()?;
                match sign {
                    b'!' => Some((value == 0).into()),
                    b'~' => Some(!value),
                    b'-' => value.checked_neg(),
                    _ => Some(value),
                }
            }
            Some(b'(') => {
                self.letters(1);
                let value = self.all();
                self.has_to_be(b")");
                value
            }
            Some(b'$') => self.a_value(),
            Some(MARK) => {
                self.letters(1);
                let end = self.rest.iter().position(|b| *b == MARK);
                self.letters(end.unwrap_or(self.rest.len()) + 1);
                None
            }
            Some(b'`') => {
                self.letters(1);
                let end = self.rest.iter().position(|b| *b == b'`');
                self.letters(end.unwrap_or(self.rest.len()) + 1);
                None
            }
            Some(first) if first.is_ascii_digit() => {
                let digits = self.name();
                // `2#101`
                if self.rest.starts_with(b"#") {
                    let is_digit = |b: &&u8| is_name(**b) || b"#@".contains(b);
                    self.letters(self.rest.iter().take_while(is_digit).count());
                    return None;
                }
                number(digits)
            }
            Some(first) if is_name(first) => {
                let name = self.name();
                let is_one = !self.has_an_index();
                let value = self.of(name).filter(|_| is_one);
                for (sign, by) in [(&b"++"[..], 1), (b"--", -1)] {
                    if self.takes(sign) {
                        self.is_now(name, value.and_then(|value| value.checked_add(by)));
                        break;
                    }
                }
                value
            }
            _ => {
                self.is_lost = true;
                None
            }
        }
    }

    /// `$x`, `${x}`, `$(x)`
    fn a_value(&mut self) -> Option<i64> {
        self.letters(1);
        match self.rest.first() {
            Some(b'(') => {
                self.letters(closing(&self.rest[1..], b'(', b')') + 2);
                None
            }
            Some(b'{') => {
                let inner = closing(&self.rest[1..], b'{', b'}');
                let says = self.letters(inner + 2);
                let name = says.get(1..inner + 1).unwrap_or_default();
                let is_one = !name.is_empty() && name.iter().all(|b| is_name(*b));
                is_one.then(|| self.of(name)).flatten()
            }
            Some(b'#' | b'?' | b'!' | b'$') => {
                let name = self.letters(1);
                self.of(name)
            }
            Some(first) if first.is_ascii_digit() => {
                let name = self.letters(1);
                self.of(name)
            }
            Some(first) if is_name(*first) => {
                let name = self.name();
                self.of(name)
            }
            _ => {
                self.is_lost = true;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sum with `x` 3, `y` empty and all others not known, and what it sets.
    fn told(text: &str) -> String {
        let mut value = |name: &[u8]| match name {
            b"x" | b"1" | b"#" => Some(3),
            b"y" => Some(0),
            _ => None,
        };
        let shown = |value: Option<i64>| value.map_or("?".to_string(), |value| value.to_string());
        let Sum { value, set } = sum(text.as_bytes(), &mut value);
        let set = set.iter();
        let set = set
            .map(|(name, value)| format!(" {}={}", String::from_utf8_lossy(name), shown(*value)));
        [shown(value)].into_iter().chain(set).collect()
    }

    #[test]
    fn a_sum_is_what_a_shell_makes_of_it() {
        for (text, wanted) in [
            ("1 + 2 * 3 - 4 / 2", "5"),
            ("(1 + 2) * 3 % 5", "4"),
            ("2 ** 3 ** 2 - -1", "513"),
            ("$x + ${x} + x + $1 + $#", "15"),
            ("0x1f + 010", "39"),
            ("x > 2 && y == 0 || z", "1"),
            ("!x", "0"),
            ("~0 - 1", "-2"),
            ("x << 2 | 1 ^ 1 & 3", "12"),
            ("x >= 3 != 0", "1"),
            ("x == 3 ? 5 : z", "5"),
            ("x == 4 ? z : 6", "6"),
            ("z ? 1 : 1", "1"),
            ("z && 0", "0"),
            ("z + 1", "?"),
            ("\"x\" + 1", "4"),
            ("5 / y", "?"),
            ("9223372036854775807 + 1", "?"),
            ("2#101", "?"),
            ("$(a (b) \")\") + 1", "?"),
            // What it sets, in the order in which it does.
            ("x = 1", "1 x=1"),
            ("x += 2, x++, ++x", "7 x=7"),
            ("x--", "3 x=2"),
            ("a = b = 4", "4 a=4 b=4"),
            ("a = x == 3", "1 a=1"),
            ("y = x + 1, x = 5", "5 x=5 y=4"),
            ("z = z + 1", "? z=?"),
            // Not come to, or nobody knows whether.
            ("x || (a = 1)", "1"),
            ("y || (a = 1)", "1 a=1"),
            ("z || (a = 1)", "1 a=?"),
            ("y ? (a = 1) : (b = 1)", "1 b=1"),
            ("x[2] = 1", "? x=?"),
            ("a[x] + 1", "?"),
            // Something else: then every name in it that may be set counts.
            ("x = 1 1", "? x=?"),
            ("a = {", "? a=?"),
            ("b @ 1", "?"),
            ("", "?"),
        ] {
            assert_eq!(told(text), wanted, "{text}");
        }
        // Brackets without an end cost no more than others.
        assert_eq!(told(&"(".repeat(100_000)), "?");
        assert_eq!(told(&"a = ".repeat(10_000)), "? a=?");
    }

    #[test]
    fn names_that_are_set_are_told_from_others() {
        let told = |text: &str| -> String {
            let all = names(text.as_bytes()).into_iter();
            let one = |(name, is_set): (&[u8], bool)| {
                let sign = if is_set { "=" } else { "" };
                format!("{}{sign} ", String::from_utf8_lossy(name))
            };
            all.map(one).collect()
        };
        assert_eq!(told("i=0"), "i= ");
        assert_eq!(told("i == n && j <= k"), "i n j k ");
        assert_eq!(told("a[i] += 2, --b, c ++"), "a= i b= c= ");
        assert_eq!(told("a <<= 1"), "a= ");
        assert_eq!(told("$# > 0 + $1"), "# 1 ");
    }
}
