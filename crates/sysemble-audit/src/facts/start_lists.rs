//! What stands behind a word of a start script that only the running system
//! seems to know, where it comes from a list on this disk: the lines that `while
//! read x` goes through, and the words that `$(cat list)` puts out.

use super::start_accounts::{All, Work};
use super::startup::shell::MARK;
use super::startup::Started;
use crate::tree::name;

/// A list with more in it is taken for one that nobody knows.
const MOST: usize = 256;

/// Each thing that a word with marks can be when its command runs. `None` where
/// nobody can tell.
pub(super) fn each(
    word: &[u8],
    started: &[Started],
    all: &All,
    index: usize,
    work: &Work,
) -> Option<Vec<Vec<u8>>> {
    let mut parts = word.split(|b| *b == MARK);
    let (before, what, behind) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let what = std::str::from_utf8(what).ok()?;
    let only = started[index].only.as_deref().unwrap_or_default();
    let in_a_list = only.strip_prefix("only for what is in `");
    let in_a_list = in_a_list.and_then(|rest| rest.strip_suffix("` then"));
    let asked = only.strip_prefix("only while `");
    let asked = asked.and_then(|rest| rest.strip_suffix("` succeeds"));
    let found = match (question(what), in_a_list, asked) {
        (Some(question), ..) => put_out(question, started, all, index, work)?,
        (None, Some(list), _) => put_out(question(list)?, started, all, index, work)?,
        (None, None, Some(asked)) => {
            let called = what.trim_matches(['$', '{', '}']);
            lines_read(called, asked, started, all, index, work)?
        }
        _ => return None,
    };
    let whole = |own: Vec<u8>| [before, &own, behind].concat();
    (found.len() <= MOST).then(|| found.into_iter().map(whole).collect())
}

/// The command in `$(…)`, or in the older form of it.
fn question(text: &str) -> Option<&str> {
    let inside = text.strip_prefix("$(").and_then(|it| it.strip_suffix(')'));
    inside.or_else(|| text.strip_prefix('`')?.strip_suffix('`'))
}

/// The words that a command in a `$(…)` puts out: it stands in front of the one
/// that has them.
fn put_out(
    question: &str,
    started: &[Started],
    all: &All,
    index: usize,
    work: &Work,
) -> Option<Vec<Vec<u8>>> {
    let last = question.rsplit('|').next()?;
    let last: Vec<&str> = last.split_whitespace().collect();
    let is_it = |one: &Started| {
        let line = String::from_utf8_lossy(&one.line()).into_owned();
        // Written with quotes there, and without them here.
        let bare = |word: &str| word.replace(['"', '\''], "");
        let line = line.split_whitespace().map(bare);
        line.eq(last.iter().map(|word| bare(word)))
    };
    let at = before(started, index, is_it)?;
    let text = work.output(all, at, 0)?;
    let words = text.split(u8::is_ascii_whitespace);
    let words = words.filter(|word| !word.is_empty()).map(<[u8]>::to_vec);
    (!text.contains(&MARK)).then(|| words.collect())
}

/// What `read` takes for one of its names, line by line. A line that is only for
/// people begins with `#` in every list that scripts go through.
fn lines_read(
    called: &str,
    asked: &str,
    started: &[Started],
    all: &All,
    index: usize,
    work: &Work,
) -> Option<Vec<Vec<u8>>> {
    let mut words = asked.split_whitespace();
    // With `IFS=:` the fields are others.
    if words.next()? != "read" {
        return None;
    }
    let names: Vec<&str> = words.filter(|word| *word != "-r").collect();
    let own = names.iter().position(|name| *name == called)?;
    let is_it = |one: &Started| {
        let first = one.words.first().is_some_and(|word| name(word) == b"read");
        first
            && names
                .iter()
                .all(|name| one.words.iter().any(|word| word == name.as_bytes()))
    };
    let text = work.input(all, before(started, index, is_it)?, 0)?;
    if text.contains(&MARK) {
        return None;
    }
    let lines = text.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
    let lines = lines.filter(|line| !line.is_empty() && !line.starts_with(b"#"));
    let field = |line: &[u8]| {
        let mut rest = line;
        for _ in 0..own {
            let end = rest.iter().position(u8::is_ascii_whitespace)?;
            rest = rest[end..].trim_ascii_start();
        }
        let end = rest.iter().position(u8::is_ascii_whitespace);
        // The last name gets all that is left.
        Some(match end.filter(|_| own + 1 < names.len()) {
            Some(end) => rest[..end].to_vec(),
            None => rest.to_vec(),
        })
    };
    Some(lines.filter_map(field).collect())
}

/// The last command of the same script in front of this one that is it.
fn before(started: &[Started], index: usize, is_it: impl Fn(&Started) -> bool) -> Option<usize> {
    let text = started[index].text;
    let mut all = (0..index).rev();
    all.find(|at| started[*at].text == text && is_it(&started[*at]))
}
