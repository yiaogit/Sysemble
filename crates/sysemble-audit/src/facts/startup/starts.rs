//! Which program a command really starts, and when. Every rule that asks whether
//! a program of some name runs asks here.
//!
//! The name of a program stands in a command for many reasons. The command
//! starts it, by itself or by way of another one: `start-stop-daemon --exec
//! /usr/sbin/x`. It ends it, asks for it or makes a directory for it: `killall
//! x`, `[ -x /usr/sbin/x ]`, `mkdir /run/x`. And a script can be called like the
//! program that it starts: `/etc/init.d/x`. What that one tells the program
//! stands in it, and its commands are among all the others.

use super::systemd::Conditions;
use super::{are_names, is_wrapped, shell, Started, Startup};
use crate::text::{counted, listed, sentence, shown};
use crate::tree::{name, split};

/// Commands that speak of a program without starting it.
const ONLY_SPEAK: &[&str] = &[
    "true",
    "false",
    "echo",
    "printf",
    "logger",
    "kill",
    "killall",
    "killall5",
    "pkill",
    "pidof",
    "pgrep",
    "ps",
    "grep",
    "egrep",
    "sed",
    "awk",
    "test",
    "[",
    "[[",
    "which",
    "type",
    "rm",
    "rmdir",
    "ls",
    "cat",
    "chmod",
    "chown",
    "chgrp",
    "chcon",
    "restorecon",
    "setcap",
    "ln",
    "cp",
    "mv",
    "install",
    "mkdir",
    "touch",
    "stat",
    "readlink",
    ".",
    "source",
    "exit",
    "return",
    "einfo",
    "ebegin",
    "eend",
    "ewarn",
    "eerror",
    "status_of_proc",
    "pidofproc",
    "killproc",
    "systemctl",
    "update-rc.d",
    "chkconfig",
    "start-stop-daemon-stop",
];

/// Whether a command that begins with this word only speaks of others.
pub(crate) fn only_speaks(first: &[u8]) -> bool {
    ONLY_SPEAK.iter().any(|own| own.as_bytes() == name(first))
}

/// `start-stop-daemon --stop --exec /usr/sbin/x`: it is there for both.
pub(crate) fn ends_it(one: &Started) -> bool {
    const ENDS: &[&[u8]] = &[b"--stop", b"-K", b"--signal", b"--status"];
    let before = &one.words[..one.at.unwrap_or(0)];
    let is_for_both = before.iter().any(|word| name(word) == b"start-stop-daemon");
    // What stands behind `--` is for the program.
    let mut own = one.words.iter().take_while(|word| *word != b"--");
    is_for_both && own.any(|word| ENDS.contains(&&word[..]))
}

/// Programs that are many in one, and are told in the next word which of them
/// to be. Systems have them more than once, each with others in it, and call
/// them so: `busybox.nosuid`, `busybox-extras`, `toybox-aarch64`. A script for
/// one of them is another thing: `busybox-cron`.
pub(crate) fn is_many_in_one(called: &[u8]) -> bool {
    const KINDS: &[&[u8]] = &[b"extras", b"static", b"suid", b"nosuid", b"paranoid"];
    let of = |own: &[u8]| {
        called.strip_prefix(own).is_some_and(|rest| match rest {
            [] | [b'.', _, ..] => true,
            // Or the processor that it is for.
            [b'-', kind @ ..] => KINDS.contains(&kind) || kind.iter().any(u8::is_ascii_digit),
            _ => false,
        })
    };
    of(b"busybox") || of(b"toybox")
}

/// A program that somebody asks for: what it is called, and what the scripts and
/// units are called that are there for it.
pub(crate) struct Sought {
    pub called: &'static [&'static str],
    pub scripts: &'static [&'static str],
}

impl Sought {
    pub fn is(&self, called: &[u8]) -> bool {
        self.called.iter().any(|own| own.as_bytes() == called)
    }
}

/// When a program is started, by all commands together that do so.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Comes {
    /// Nothing was found that starts it.
    #[default]
    NotSeen,
    /// A command may do so that nobody can follow here: which one.
    Perhaps(String),
    Always,
    /// `only where …`
    Only(String),
}

impl Comes {
    /// What every sentence about a server needs behind it that does not run each
    /// time.
    pub fn says(&self) -> String {
        match self {
            Comes::Always => String::new(),
            Comes::NotSeen => " Nothing was found that starts this server.".to_string(),
            Comes::Perhaps(by) => {
                format!(" Nothing was found that surely starts this server: {by}.")
            }
            Comes::Only(only) => says_when(only),
        }
    }
}

/// Scripts that start scripts that start scripts.
const DEEP: usize = 8;

/// Behind a sentence about something that is not started each time, why that is
/// so. Not every reason is a condition: `nothing is seen to call the function`.
pub(crate) fn says_when(only: &str) -> String {
    match only.starts_with("only") {
        true => format!(" It is started {only}."),
        false => format!(" {}", sentence(only)),
    }
}

/// What has to be so for a command to be run, from the outermost on. Nothing of
/// it for one that is run each time.
type Chain = Vec<String>;

/// Whether of two conditions one holds each time: both branches of an `if`, or
/// the last two of a `case`.
fn is_the_other(one: &str, other: &str) -> bool {
    let is_its_other = |one: &str, other: &str| {
        let fails = one.strip_suffix("` succeeds").is_some_and(|own| {
            let rest = other.strip_suffix("` fails");
            let rest = rest.and_then(|rest| rest.strip_prefix(own));
            // `a && b || c`: `c` is run where `a && b` fails.
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(" && "))
        });
        // `$(uname -m)` is `x`; what stands in such a word can have an ` is `, too.
        let mut signs = one.match_indices("` is ");
        fails
            || signs.any(|(at, sign)| {
                let (word, rest) = (&one[..at], &one[at + sign.len()..]);
                format!("{word}` is not {rest}") == other
            })
    };
    is_its_other(one, other) || is_its_other(other, one)
}

/// Whether a condition only asks the program itself: `sshd -t || exit 1`. One
/// that does not answer as it should would not run either.
fn asks_itself(condition: &str, sought: &Sought) -> bool {
    let asked = condition.strip_prefix("only where `");
    let asked = asked.and_then(|asked| asked.split_once("` succeeds"));
    let first = asked.and_then(|(asked, _)| {
        let mut words = asked.split_whitespace();
        words.find(|word| !["(", "{"].contains(word))
    });
    let first = first.map(|word| word.trim_matches(['(', '"', '\'']));
    first.is_some_and(|word| sought.is(name(word.as_bytes())))
}

/// What is left of these conditions once all commands are seen together: what
/// is done in each branch does not hang on which one it is.
fn together(chains: &[Chain]) -> Vec<String> {
    if chains.iter().any(Vec::is_empty) {
        return Vec::new();
    }
    let mut firsts: Vec<&String> = Vec::new();
    for chain in chains {
        if !firsts.contains(&&chain[0]) {
            firsts.push(&chain[0]);
        }
    }
    let behind = |first: &String| -> Vec<Chain> {
        let its = chains.iter().filter(|chain| chain[0] == *first);
        its.map(|chain| chain[1..].to_vec()).collect()
    };
    let left: Vec<(&String, Vec<String>)> = firsts
        .iter()
        .map(|first| (*first, together(&behind(first))))
        .collect();
    let whole: Vec<&String> = left
        .iter()
        .filter(|(_, more)| more.is_empty())
        .map(|(first, _)| *first)
        .collect();
    let is_each = |one: &&String| whole.iter().any(|other| is_the_other(one, other));
    if whole.iter().any(is_each) {
        return Vec::new();
    }
    let mut found: Vec<String> = Vec::new();
    for (first, more) in left {
        // The innermost one says most.
        let its = if more.is_empty() {
            vec![first.clone()]
        } else {
            more
        };
        for one in its {
            if !found.contains(&one) {
                found.push(one);
            }
        }
    }
    found
}

/// `only where a, or only where b`
fn in_words(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [one, other] => format!("{one}, or {other}"),
        [one, others @ ..] => format!("{one}, or in {} other cases", others.len()),
    }
}

impl Startup {
    /// What the start comes to and nobody can look at here, in a sentence: commands
    /// of which only the running system knows the program, `"$tool" start`, and
    /// files that a shell is given to go through, `. "$dir/more"`. A program in a
    /// directory that is not known has its name all the same: `$dir/tool`.
    pub fn without_a_name(&self) -> Option<String> {
        const GO_THROUGH: [&str; 8] = [
            ".",
            "source",
            "sh",
            "ash",
            "bash",
            "dash",
            "ksh",
            "run-parts",
        ];
        let is_open = |word: &[u8]| word.contains(&shell::MARK);
        let has_none = |one: &&Started| {
            let words = one.with_marks();
            let named = words.iter().zip(are_names(words));
            // `nice -n 5 x`, `timeout 30 x`
            let is_a_number = |word: &[u8]| word.iter().all(u8::is_ascii_digit);
            let mut own = named
                .filter(|(word, is_a_name)| !is_a_name && !is_wrapped(word) && !is_a_number(word));
            let Some((program, _)) = own.next() else {
                return false;
            };
            // What stands in `sh -c "…"` is among the commands by itself.
            let is_a_text = words
                .iter()
                .any(|word| word.starts_with(b"-") && word.ends_with(b"c"));
            let goes_through = GO_THROUGH.iter().any(|own| own.as_bytes() == name(program));
            let of_a_file = goes_through && !is_a_text;
            let of_none = one.program.is_none() && is_open(name(program));
            of_none || of_a_file && own.next().is_some_and(|(file, _)| is_open(file))
        };
        let on_the_way = self.started.iter().filter(|one| one.when.on_the_way_up());
        let called = on_the_way.filter(|one| !one.uncalled);
        let mut all: Vec<String> = Vec::new();
        for one in called.filter(has_none) {
            let says = format!("{}` in `{}", shown(&one.line()), shown(&one.by));
            if !all.contains(&says) {
                all.push(says);
            }
        }
        let (whose, those) = match all.len() {
            0 => return None,
            1 => ("whose name is", "that starts"),
            _ => ("whose names are", "those start"),
        };
        Some(format!(
            "the start comes to {} {whose} only known once the system runs, and what {those} was \
             not looked at: {}",
            counted(all.len(), "command or file", "commands or files"),
            listed(&all, 3)
        ))
    }

    /// Whether a file that is started is a script which was read, and has the name
    /// of a program only because it starts that one: `/etc/init.d/x`. Where
    /// programs lie a script is one of them.
    pub fn only_has_the_name(&self, program: &[u8]) -> bool {
        let is_among_programs = [&b"bin"[..], b"sbin"].contains(&name(split(program).0));
        self.scripts.contains(program) && !is_among_programs
    }

    /// Whether a command starts one of these programs, by itself or by way of
    /// another one.
    pub fn starts_one(&self, one: &Started, is_one: &dyn Fn(&[u8]) -> bool) -> bool {
        let own = one.at.and_then(|at| one.words.get(at));
        one.program.as_deref().is_some_and(|program| {
            // A link can have the name, and so can what it leads to.
            !self.only_has_the_name(program)
                && !ends_it(one)
                && (is_one(name(program)) || own.is_some_and(|own| is_one(name(own))))
        })
    }

    /// Whether a command may start one of them that nobody can follow here: a
    /// function out of a file that is not on the disk, which is told where the
    /// program is, `loadproc /usr/sbin/x`; or a program that only the running
    /// system knows, in a script or a unit for this one.
    fn may_start_one(&self, one: &Started, sought: &Sought) -> bool {
        let Some(first) = one.with_marks().first() else {
            return false;
        };
        if one.program.is_some() || one.uncalled || only_speaks(first) {
            return false;
        }
        let by = name(&one.by);
        let by = by.strip_suffix(b".service").unwrap_or(by);
        let is_for_it = sought.scripts.iter().any(|own| own.as_bytes() == by);
        let is_told = |word: &Vec<u8>| word.starts_with(b"/") && sought.is(name(word));
        let is_known = shell::is_of_the_shell(first) || is_wrapped(first);
        first.contains(&shell::MARK) && is_for_it
            || !is_known && one.words.iter().skip(1).any(is_told)
    }

    /// What has to be so for a command to be run: its own branch, and what has to
    /// be so for the script that it stands in.
    fn chain(&self, one: &Started, deep: usize) -> Chain {
        let Some(own) = one.only.as_deref() else {
            return Vec::new();
        };
        let is_beside = |other: &&Started| other.by == one.by && other.when == one.when;
        // Something in the same script is done each time: so is the script.
        let mut beside = self.started.iter().filter(is_beside);
        let mut outer: Vec<String> = Vec::new();
        if deep < DEEP && !beside.any(|other| other.only.is_none()) {
            let starts_it = |other: &&Started| {
                other.program.as_ref() == Some(&one.by) && other.when == one.when && !other.uncalled
            };
            let all = self.started.iter().filter(starts_it);
            let all: Vec<Chain> = all.map(|other| self.chain(other, deep + 1)).collect();
            if !all.is_empty() {
                outer = together(&all);
            }
        }
        // Where it hangs on one of several things, that is one more word.
        let outer = (!outer.is_empty()).then(|| in_words(&outer));
        // What has no branch of its own has the one of its script.
        let own = (outer.as_deref() != Some(own)).then(|| own.to_string());
        let around = one.around.iter().map(|only| only.to_string());
        outer.into_iter().chain(around).chain(own).collect()
    }

    /// Why what these commands start is not started each time: `only where …`.
    /// `None` where it is, by one of them or by all together. What asks the
    /// program itself that is sought is no reason.
    pub fn only_together(&self, all: &[&Started], sought: Option<&Sought>) -> Option<String> {
        // One in a function that nobody calls is no reason where there are
        // others.
        let called = all.iter().filter(|one| !one.uncalled);
        let called = called.map(|one| {
            let mut chain = self.chain(one, 0);
            chain.retain(|one| !sought.is_some_and(|sought| asks_itself(one, sought)));
            chain
        });
        let called: Vec<Chain> = called.collect();
        if !called.is_empty() {
            let left = together(&called);
            return (!left.is_empty()).then(|| in_words(&left));
        }
        let one = all.first()?;
        let function = one.function.as_deref();
        let function = function.map_or_else(String::new, |function| {
            format!(" `{}` of `{}`", shown(function), shown(&one.by))
        });
        Some(format!(
            "only by a function{function} that nothing is seen to call"
        ))
    }

    /// Whether the unit that a command stands in, or the one that starts its
    /// script, asks for something first.
    pub fn conditions_of(&self, one: &Started) -> Conditions {
        self.conditions_at(&one.by, 0)
    }

    fn conditions_at(&self, by: &Vec<u8>, deep: usize) -> Conditions {
        if let Some(asks) = self.conditions.get(by) {
            return asks.clone();
        }
        let mut found = None;
        if deep < DEEP {
            let starts_it =
                |other: &&Started| other.program.as_ref() == Some(by) && other.by != *by;
            for other in self.started.iter().filter(starts_it) {
                // One that starts it in any case is enough.
                match self.conditions_at(&other.by, deep + 1) {
                    Conditions::Met => return Conditions::Met,
                    Conditions::Open => found = Some(Conditions::Open),
                    asks => found = found.or(Some(asks)),
                }
            }
        }
        found.unwrap_or(Conditions::Met)
    }

    /// When one of these programs is started. `counts` says which of the commands
    /// do so: some only ask a program something, or end it.
    pub fn comes(&self, sought: &Sought, counts: &dyn Fn(&Started) -> bool) -> Comes {
        let at_a_start = || {
            let all = self.started.iter();
            all.filter(|one| one.when.is_of_the_start())
        };
        let all: Vec<&Started> = at_a_start()
            .filter(|one| self.starts_one(one, &|called| sought.is(called)) && counts(one))
            .collect();
        if all.is_empty() {
            let mut open = at_a_start().filter(|one| self.may_start_one(one, sought));
            return open.next().map_or(Comes::NotSeen, |one| {
                let (line, by) = (shown(&one.line()), shown(&one.by));
                Comes::Perhaps(format!("what `{line}` in `{by}` does is not known here"))
            });
        }
        // Of several units one is enough that asks for nothing, or whose
        // conditions are met.
        let asks = |one: &&&Started| self.conditions_of(one);
        let is_passed_over = |one: &&&Started| matches!(asks(one), Conditions::NotMet(_));
        let left: Vec<&Started> = all
            .iter()
            .filter(|one| !is_passed_over(one))
            .copied()
            .collect();
        if let (true, Some(one)) = (left.is_empty(), all.first()) {
            let only = self.conditions_of(one).says();
            return only.map_or(Comes::Always, Comes::Only);
        }
        match self.only_together(&left, Some(sought)) {
            Some(only) => Comes::Only(only),
            None if left.iter().all(|one| asks(&one) == Conditions::Open) => {
                Conditions::Open.says().map_or(Comes::Always, Comes::Only)
            }
            None => Comes::Always,
        }
    }
}

impl Conditions {
    /// Behind "It is started"; `None` where there is nothing to say.
    pub fn says(&self) -> Option<String> {
        const IF_MET: &str = "only if the conditions in its unit are met";
        match self {
            Conditions::Met => None,
            Conditions::Open => Some(IF_MET.to_string()),
            Conditions::NotMet(which) => Some(format!("{IF_MET}, and now they are not: {which}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_many_in_one_goes_by_several_names() {
        for called in [
            "busybox",
            "toybox",
            "busybox.nosuid",
            "busybox.suid",
            "busybox-extras",
            "busybox.static",
            "toybox-x86_64",
            "busybox-armv7l",
        ] {
            assert!(is_many_in_one(called.as_bytes()), "{called}");
        }
        for called in ["busybox-cron", "busyboxd", "box", "toyboxes", "sh", ""] {
            assert!(!is_many_in_one(called.as_bytes()), "{called}");
        }
    }

    #[test]
    fn of_all_branches_together_none_is_a_condition() {
        let left = |chains: &[&[&str]]| {
            let chain = |chain: &&[&str]| chain.iter().map(|one| one.to_string()).collect();
            let chains: Vec<Chain> = chains.iter().map(chain).collect();
            in_words(&together(&chains))
        };
        let (a, b) = ("only where `a` succeeds", "only where `a` fails");
        assert_eq!(left(&[&[a]]), a);
        assert_eq!(left(&[&[a], &[b]]), "");
        assert_eq!(left(&[&[a], &[]]), "");
        // `a && x || y`, and `x && y || z`, where nothing is done if `x` fails.
        let more = "only where `a && x` fails";
        assert_eq!(left(&[&[a], &[more]]), "");
        assert_eq!(
            left(&[&["only where `x` succeeds"], &[more]])
                .matches("only")
                .count(),
            2
        );
        // Both hang on what is around them.
        let (x, y) = ("only where `x` succeeds", "only where `y` succeeds");
        assert_eq!(left(&[&[x, a], &[x, b]]), x);
        assert_eq!(left(&[&[x, a], &[y, b]]), format!("{a}, or {b}"));
        assert_eq!(left(&[&[x, a]]), a);
        // A `case` with three branches: what is in the last two is not done in the
        // first.
        let one = "only where `$(uname -m)` is `armv6l`";
        let not = "only where `$(uname -m)` is not `armv6l`";
        let other = "only where `$(uname -m)` is `armv7l`";
        let rest = "only where `$(uname -m)` is not `armv7l`";
        assert_eq!(left(&[&[one], &[not, other], &[not, rest]]), "");
        assert_eq!(left(&[&[not, other], &[not, rest]]), not);
        assert_eq!(left(&[&[one], &[not, other]]), format!("{one}, or {other}"));
        let (none, some) = ("only where `$x` is empty", "only where `$x` is not empty");
        assert_eq!(left(&[&[none], &[some]]), "");
        assert_eq!(left(&[&[some]]), some);
        assert_eq!(
            left(&[&[a], &[x], &[y]]),
            format!("{a}, or in 2 other cases")
        );
    }
}
