//! Accounts: who there is, and how they get in.

use std::cell::Cell;
use std::collections::BTreeSet;

use super::files::from_the_start;
use super::ranges::with_roots_number;
use super::{finding, Verdict};
use crate::catalogue::Severity;
use crate::facts::access::{Others, State, Who};
use crate::facts::accounts::{Account, Accounts};
use crate::facts::crypt::{kept_in, Kept};
use crate::facts::ssh::{Directive, OpenSsh};
use crate::facts::start_accounts::Asks;
use crate::facts::startup::first_start::{FirstStart, Makes};
use crate::facts::startup::shell::MARK;
use crate::facts::startup::starts::Comes;
use crate::facts::Facts;
use crate::report::{Finding, Outcome};
use crate::system::{Login, SystemDeclaration};
use crate::text::{fits, listed, shown};
use crate::tree::{join, name, split, Found};

/// The accounts, or what a rule about them says without them.
fn accounts<'a>(facts: &'a Facts) -> Result<&'a [Account], Box<Verdict>> {
    match &facts.accounts.accounts {
        Found::There(accounts) if accounts.is_empty() => Err(Box::new(Verdict::not_answered(
            "there is not one account in `/etc/passwd`",
        ))),
        Found::There(accounts) => Ok(accounts),
        Found::Absent => Err(Box::new(without_files())),
        Found::Unread(why) => Err(Box::new(Verdict::not_answered(why))),
    }
}

/// Some systems make the account files, or all of `/etc`, when they start for
/// the first time, and some keep accounts where nobody looked: a disk without
/// them does not say that there are none.
fn without_files() -> Verdict {
    Verdict::not_answered(
        "there is no `/etc/passwd`: the system makes it when it starts, or has its accounts from \
         elsewhere",
    )
}

/// What a rule finds in all states of the accounts, and what it would find in
/// one that is only so when a branch of a script is taken: at the start, and at
/// another time.
struct States {
    findings: Vec<Finding>,
    open: Vec<String>,
    aside: Vec<String>,
}

/// What a rule finds in the accounts as the disk has them, and in what each
/// command of the start makes of them. What is new then has the file that the
/// command stands in for its place.
fn in_every_state(facts: &Facts, look: impl Fn(&Accounts) -> Vec<Finding>) -> States {
    let mut findings = look(&facts.accounts);
    let (mut open, mut aside) = (Vec::new(), Vec::new());
    let of = |one: &Finding| (one.what.clone(), one.why.clone());
    let mut said: BTreeSet<(String, String)> = findings.iter().map(of).collect();
    for after in &facts.accounts.after {
        for one in look(&after.accounts) {
            if !said.insert(of(&one)) {
                continue;
            }
            if after.is_open {
                // Whether it is ever so only the running system knows.
                let says = after.says.trim_end_matches('.');
                let says = format!("{says}: then of `{}` this is so: {}", one.what, one.why);
                match after.is_aside {
                    true => aside.push(says),
                    false => open.push(says),
                }
                continue;
            }
            let what = format!("{}: {}", shown(&after.by), one.what);
            findings.push(finding(what, format!("{} {}", one.why, after.says)));
        }
    }
    States {
        findings,
        open,
        aside,
    }
}

/// What a rule finds in the files holds for all accounts only when all of them
/// are there.
fn of_all(facts: &Facts, what: Asks, states: States) -> Verdict {
    let verdict = Verdict::of(states.findings).without(&facts.accounts.unanswered(what));
    let verdict = verdict.without(&states.open);
    match &states.aside[..] {
        [] => verdict,
        [only] => verdict.noting(only.clone()),
        [first, rest @ ..] => verdict.noting(format!("{first} And {} more like this.", rest.len())),
    }
}

/// The same with the declaration, for the rules that need both.
type Declared<'a> = (&'a [Account], &'a SystemDeclaration);

fn declared<'a>(facts: &'a Facts) -> Result<Declared<'a>, Box<Verdict>> {
    let Some(system) = facts.look.system else {
        return Err(Box::new(Verdict::not_applicable(
            "There is no declaration that says which accounts there should be.",
        )));
    };
    Ok((accounts(facts)?, system))
}

/// Without a finding, and why that is no defect:
/// * an account that is declared with its number: that is what is asked;
/// * one that is declared and not on the disk: nobody gets in by it, and the
///   note names it;
/// * a line no C library takes for an account: it is none, and the note names
///   it.
pub(crate) fn as_declared(facts: &Facts) -> Verdict {
    let (accounts, system) = match declared(facts) {
        Ok(both) => both,
        Err(verdict) => return *verdict,
    };
    let findings = in_every_state(facts, |all| {
        let mut findings = Vec::new();
        let mut seen = BTreeSet::new();
        for account in all.all() {
            let why = match system.accounts.get(&account.name) {
                None => format!(
                    "The declaration does not name this account (number {}).",
                    account.uid
                ),
                // The C library gives the first line of a name to whoever asks by it.
                Some(declared) if declared.uid != account.uid => {
                    let mut others = all.all().iter().take_while(|one| *one != account);
                    let is_first = !others.any(|one| one.name == account.name);
                    let (which, said) = (account.uid, declared.uid);
                    match is_first {
                        true => {
                            format!("It has the number {which}, and the declaration says {said}.")
                        }
                        false => format!(
                            "A second line for this name has the number {which}, and the \
                             declaration says {said}."
                        ),
                    }
                }
                Some(_) => match &account.odd {
                    Some(odd) => format!("Its number is not certain: {odd}."),
                    None => continue,
                },
            };
            if seen.insert((&account.name, account.uid)) {
                findings.push(finding(&account.name, why));
            }
        }
        findings
    });
    let absent: Vec<&String> = system
        .accounts
        .keys()
        .filter(|name| !accounts.iter().any(|account| account.name == **name))
        .collect();
    let mut verdict = of_all(facts, Asks::Who, findings);
    if !absent.is_empty() {
        verdict = verdict.noting(format!(
            "Declared, and not on the disk: {}.",
            listed(&absent, 5)
        ));
    }
    if !facts.accounts.left_out.is_empty() {
        verdict = verdict.noting(format!(
            "Not an account, and left out: {}.",
            listed(&facts.accounts.left_out, 3)
        ));
    }
    verdict
}

/// Without a finding, and why that is no defect:
/// * `root` itself, also when it stands there twice: it is meant to be root;
/// * a line of a directory service or of another source: who that is, nobody
///   can say, and then the rule has no answer;
/// * a range of numbers with 0 in it that is root's, or that no program hands
///   out: nobody gets anything by it, and the note names the second.
pub(crate) fn one_root(facts: &Facts) -> Verdict {
    if let Err(verdict) = accounts(facts) {
        return *verdict;
    }
    let mut states = in_every_state(facts, |all| {
        let mut seen = BTreeSet::new();
        let others = all
            .all()
            .iter()
            .filter(|account| account.uid == 0 && account.name != "root")
            .filter(|account| seen.insert(&account.name));
        let is_root = |account: &Account| account.uid == 0 && account.name == "root";
        let has_root = all.all().iter().any(is_root);
        let one = |account: &Account| {
            let why = match &account.odd {
                Some(odd) => format!("It is root under another name where {odd}."),
                None if has_root => {
                    "It has number 0, so it is root under another name.".to_string()
                }
                None => "It has number 0, and no account is called root: whoever asks for that \
                         name finds nobody."
                    .to_string(),
            };
            finding(&account.name, why)
        };
        others.map(one).collect()
    });
    let ranges = with_roots_number(facts);
    states.findings.extend(ranges.findings);
    let verdict = of_all(facts, Asks::Root, states).without(&ranges.unseen);
    ranges.notes.into_iter().fold(verdict, Verdict::noting)
}

/// Without a finding, and why that is no defect:
/// * a password that is locked or starred out: no login takes an empty one for
///   it;
/// * a field that only leads to the shadow file: what stands there counts.
///
/// One that is a hash can be the hash of the empty password. To know that it has
/// to be tried, which nothing here does: the note says so.
pub(crate) fn no_empty_password(facts: &Facts) -> Verdict {
    if let Err(verdict) = accounts(facts) {
        return *verdict;
    }
    let findings = in_every_state(facts, |all| {
        let mut findings = Vec::new();
        let mut seen = BTreeSet::new();
        for account in all.all() {
            let mut kept = all.passwords(account);
            let empty = kept.find(|(_, kept)| *kept == Kept::Empty);
            if let Some((file, _)) = empty.filter(|_| seen.insert(&account.name)) {
                let mut one = match lets_nobody_stay(facts, account) {
                    true => finding(
                        &account.name,
                        format!(
                            "Its password in `{file}` is empty, and its shell `{}` lets nobody \
                             stay: whoever types its name gets in only where a service asks for \
                             the password and starts no shell.",
                            shown(&account.shell)
                        ),
                    ),
                    false => finding(
                        &account.name,
                        format!(
                            "Its password in `{file}` is empty: where a login takes empty ones, \
                             whoever types its name is in."
                        ),
                    ),
                };
                let is_shut = lets_nobody_stay(facts, account);
                one.severity = is_shut.then_some(Severity::Medium);
                findings.push(one);
            }
        }
        findings
    });
    let all = &facts.accounts;
    let has_one = |account| {
        all.passwords(account)
            .any(|(_, kept)| matches!(kept, Kept::Works(_)))
    };
    let not_tried = match all.all().iter().any(has_one) {
        true => "Whether a hash is that of the empty password was not tried.",
        false => "",
    };
    let verdict = of_all(facts, Asks::Without, findings).noting(who_is_logged_in(facts));
    passwords_read(facts, verdict).noting(not_tried)
}

/// Where something logs somebody in by itself nobody is asked for a password: that
/// is none that is empty, and whoever reads this answer wants to know it.
fn who_is_logged_in(facts: &Facts) -> String {
    let all = &facts.startup.logs_in;
    let Some(first) = all.iter().min_by_key(|one| one.only.is_some()) else {
        return String::new();
    };
    let only = first.only.as_ref().map(|only| format!(", but {only}"));
    let user = match first.user.contains(&MARK) || first.user.contains(&b'$') {
        true => "somebody".to_string(),
        false => format!("`{}`", shown(&first.user)),
    };
    let more = match all.len() {
        1 => String::new(),
        more => format!(" And {} more like this.", more - 1),
    };
    format!(
        "`{}` logs {user} in by itself{}: nobody is asked for a password there, and that is no \
         empty one.{more}",
        shown(&first.by),
        only.unwrap_or_default()
    )
}

/// Whether the shell of an account ends at once, or is not there.
fn lets_nobody_stay(facts: &Facts, account: &Account) -> bool {
    let shell = &account.shell[..];
    let ends = [&b"nologin"[..], b"false", b"true"].contains(&name(shell));
    ends || shell.starts_with(b"/") && facts.tree.stat(shell).is_none()
}

/// Without the shadow file nobody knows the passwords.
fn passwords_read(facts: &Facts, verdict: Verdict) -> Verdict {
    match facts.accounts.passwords_unread() {
        Some(why) => verdict.in_part(why),
        None => verdict,
    }
}

/// Without a finding, and why that is no defect:
/// * an account whose password opens nothing: it lets nobody in, whatever is
///   declared;
/// * one that is declared to log in with a password.
pub(crate) fn password_login(facts: &Facts) -> Verdict {
    let (_, system) = match declared(facts) {
        Ok(both) => both,
        Err(verdict) => return *verdict,
    };
    let findings = in_every_state(facts, |all| {
        let mut findings = Vec::new();
        let mut seen = BTreeSet::new();
        for account in all.all().iter().filter(|account| all.opens(account)) {
            let says = match system.accounts.get(&account.name).map(|a| a.login) {
                Some(Login::Password) => continue,
                Some(Login::Key) => "the declaration lets it in with a key only",
                Some(Login::None) => "the declaration gives it no login",
                None => "the declaration does not name it",
            };
            if seen.insert(&account.name) {
                let mut kept = all.passwords(account);
                let has = match kept.any(|(_, kept)| kept == Kept::Empty) {
                    true => "Its password is empty",
                    false => "It has a password that works",
                };
                findings.push(finding(&account.name, format!("{has}, and {says}.")));
            }
        }
        findings
    });
    passwords_read(facts, of_all(facts, Asks::Login, findings))
}

/// Without a finding, and why that is no defect:
/// * a password that is empty, or a mark or word for "none": another rule is
///   about the first, and there is nothing to try out;
/// * a hash of a slow kind, locked or not.
///
/// Of what is no hash at all nothing is repeated in the answer: it can be the
/// password.
pub(crate) fn slow_hash(facts: &Facts) -> Verdict {
    if let Err(verdict) = accounts(facts) {
        return *verdict;
    }
    let any = Cell::new(false);
    let findings = in_every_state(facts, |all| {
        let mut findings = Vec::new();
        let mut hold = |what: String, kept: &mut dyn Iterator<Item = (&str, Kept)>| {
            for (file, kept) in kept {
                if kept == Kept::NoHash {
                    any.set(true);
                    let why = format!(
                        "What stands for its password in `{file}` is not a hash of any known kind. \
                         If it is the password itself, nobody can log in with it, and whoever \
                         reads the file has it."
                    );
                    findings.push(finding(&what, why));
                    return;
                }
                let Some(hash) = kept.hash() else {
                    continue;
                };
                any.set(true);
                if hash.slow {
                    continue;
                }
                let locked = match kept {
                    Kept::Locked(_) => " It is locked, but the hash is still there.",
                    _ => "",
                };
                findings.push(finding(
                    &what,
                    format!(
                        "Its password is kept in `{file}` with {}: whoever has a copy of the file \
                         can try out guesses quickly.{locked}",
                        hash.made_with
                    ),
                ));
                return;
            }
        };
        let mut seen = BTreeSet::new();
        for account in all.all() {
            if seen.insert(&account.name) {
                hold(account.name.clone(), &mut all.passwords(account));
            }
        }
        // Groups can have one too.
        for group in all.all_groups() {
            let mut kept = all.group_passwords(group);
            hold(format!("group {}", group.name), &mut kept);
        }
        findings
    });
    let none = match any.get() {
        true => "",
        false => "Nothing in the account files has a password.",
    };
    passwords_read(facts, of_all(facts, Asks::Hash, findings)).noting(none)
}

/// The files, and whether hashes are kept in them. The ones with a `-` are the
/// copies the tools make before each change.
const FILES: &[(&str, bool)] = &[
    ("/etc/passwd", false),
    ("/etc/group", false),
    ("/etc/shadow", true),
    ("/etc/gshadow", true),
    ("/etc/passwd-", false),
    ("/etc/group-", false),
    ("/etc/shadow-", true),
    ("/etc/gshadow-", true),
    ("/etc/security/opasswd", true),
    // Which numbers somebody may use besides his own: with 0 among them he is
    // root (`ranges.rs`).
    ("/etc/subuid", false),
    ("/etc/subgid", false),
    ("/etc/subuid-", false),
    ("/etc/subgid-", false),
];

/// Where copies of them are put, by whoever changes them or keeps them safe, and
/// where some systems have a second set.
const COPIES: &[&str] = &["/etc", "/run/userdb", "/var/backups", "/var/lib/extrausers"];

/// Files there that others can read and that have password hashes in them,
/// whatever they are called, but for those that are asked by their names.
fn open_copies(facts: &Facts, asked: &BTreeSet<Vec<u8>>, unsure: &mut Vec<String>) -> Vec<Finding> {
    let mut findings = Vec::new();
    let of_a_place = |path: &[u8]| facts.tree.is_in(path, COPIES);
    for (index, entry) in facts.walk.entries.iter().enumerate() {
        if !entry.meta.is_file() || !of_a_place(&entry.path) || asked.contains(&entry.path) {
            continue;
        }
        let at_start = facts.at_start.of(&entry.path).map(|made| made.state());
        let mut said = String::new();
        for state in [facts.state(index)].into_iter().chain(at_start) {
            let who = facts.others_read_hashes(&state);
            if matches!(who, Others::Nobody) || !state.reachable || !has_hashes(facts, &entry.path)
            {
                continue;
            }
            match who {
                Others::Nobody => {}
                Others::These(who) => {
                    let why = sentence(&[reads_hashes(&who, state.meta.mode)]);
                    if why != said {
                        let what = state.place(shown(&entry.path));
                        findings.push(finding(what, state.since(why.clone())));
                        said = why;
                    }
                }
                Others::CannotTell(why) => unsure.push(why),
            }
        }
    }
    findings
}

/// Whether the text in a file has any. What has a zero byte at its beginning is
/// no text, and nobody has so many accounts.
fn has_hashes(facts: &Facts, path: &[u8]) -> bool {
    const HEAD: usize = 64 * 1024;
    const MOST: u64 = 16 * 1024 * 1024;
    let mut head = vec![0; HEAD];
    let read = facts
        .tree
        .open(path)
        .and_then(|file| file.read_at(&mut head, 0));
    let Ok(length) = read else {
        return false;
    };
    let head = &head[..length];
    if head.contains(&0) {
        return false;
    }
    if length < HEAD {
        return kept_in(head);
    }
    let whole = facts.tree.read(path, MOST);
    whole.there().is_some_and(|text| kept_in(text))
}

/// How many of the account files there are.
pub(crate) fn files_there(facts: &Facts) -> usize {
    let second = facts.accounts.second_files.iter().map(String::as_str);
    let all = FILES.iter().map(|(path, _)| *path).chain(second);
    all.filter(|path| facts.tree.stat(path.as_bytes()).is_some())
        .count()
}

/// Without a finding, and why that is no defect:
/// * a file that is not there: nobody changes or reads it; without any of them
///   the rule has no answer;
/// * a group nobody is in, and the group `shadow`: a right that nobody has
///   opens nothing;
/// * a directory with a sticky bit that is root's: what is there stays what it
///   is;
/// * a directory that is a link to another one: that one is asked;
/// * a copy without a password hash in it: what else is there everybody reads
///   in `/etc/passwd`;
/// * the file of an account's own hash, where each has one (`tcb`).
pub(crate) fn files_protected(facts: &Facts) -> Verdict {
    let mut findings = Vec::new();
    let mut unsure = Vec::new();
    let second = facts.accounts.second_files.iter();
    let second = second.map(|path| (path.as_str(), path.ends_with("shadow")));
    // Whoever can put another file in their place need not write to them.
    let mut directories: BTreeSet<Vec<u8>> = BTreeSet::new();
    let mut asked: BTreeSet<Vec<u8>> = BTreeSet::new();
    for (path, hashes) in FILES.iter().copied().chain(second) {
        let Some((real, _)) = facts.tree.stat(path.as_bytes()) else {
            unsure.extend(facts.tree.dangling(path.as_bytes()));
            continue;
        };
        for path in [path.as_bytes(), &real] {
            let mut above = split(path).0;
            while directories.insert(above.to_vec()) && above.len() > 1 {
                above = split(above).0;
            }
        }
        asked.insert(real.clone());
        // On some systems the passwords are in the file everybody reads.
        let hashes = match hashes || holds_hashes(facts, path) {
            false => Hashes::Elsewhere,
            true if has_hashes(facts, &real) || real.ends_with(b"passwd") => Hashes::There,
            true => Hashes::NotYet,
        };
        let mut said = Vec::new();
        for state in facts.states_at(&real) {
            let wrong = wrong_with(facts, &state, hashes, &mut unsure);
            if !wrong.is_empty() && wrong != said {
                let why = state.since(sentence(&wrong));
                let mut one = finding(state.place(path.to_string()), why);
                let can_write = !matches!(facts.others_can_write(&state), Others::Nobody);
                if hashes == Hashes::NotYet && !can_write || facts.made_once(&real).is_some() {
                    one.severity = Some(Severity::Low);
                }
                findings.push(one);
                said = wrong;
            }
        }
    }
    findings.extend(open_copies(facts, &asked, &mut unsure));
    if directories.is_empty() && unsure.is_empty() && findings.is_empty() {
        return without_files();
    }
    for directory in directories {
        // Where one leads to the other, once is enough.
        if facts.tree.directory(&directory).as_ref() != Some(&directory) {
            continue;
        }
        let mut said = String::new();
        for state in facts.states_at(&directory) {
            // A sticky bit keeps what is there.
            if state.meta.mode & 0o1000 != 0 && state.meta.uid == 0 || is_by_tcb(facts, &state) {
                continue;
            }
            match facts.others_can_write(&state) {
                Others::Nobody => {}
                Others::These(who) => {
                    let what = "put other account files in the place of these";
                    let why = match state.meta.uid {
                        0 => format!(
                            "{} (mode {:04o}).",
                            capital(&who.can(what)),
                            state.meta.mode
                        ),
                        uid => format!("It {}.", facts.belongs_to(uid, what)),
                    };
                    if why != said {
                        let place = state.place(shown(&directory));
                        let mut one = finding(place, state.since(why.clone()));
                        let is_fixed = facts.made_once(&directory).is_some();
                        one.severity = is_fixed.then_some(Severity::Low);
                        findings.push(one);
                        said = why;
                    }
                }
                Others::CannotTell(why) => unsure.push(why),
            }
        }
    }
    unsure.dedup();
    unsure.extend(facts.startup.first_is_unknown());
    from_the_start(facts, Verdict::of(findings).without(&unsure))
}

/// Whether password hashes are in a file.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hashes {
    There,
    /// It is the file for them, and no account has one.
    NotYet,
    Elsewhere,
}

/// Whether something is the account's own by the scheme of `tcb(5)`: each has a
/// file for its hash, `/etc/tcb/dev/shadow`, and can change that itself.
fn is_by_tcb(facts: &Facts, state: &State) -> bool {
    let below = state.path.strip_prefix(b"/etc/tcb/");
    let whose = below.and_then(|below| below.split(|b| *b == b'/').next());
    whose.is_some_and(|whose| {
        let names = facts.accounts.names_of(state.meta.uid);
        names.iter().any(|name| name.as_bytes() == whose)
    })
}

/// What is wrong with an account file in this state.
fn wrong_with(
    facts: &Facts,
    state: &State,
    hashes: Hashes,
    unsure: &mut Vec<String>,
) -> Vec<String> {
    let mut wrong = Vec::new();
    let mode = state.meta.mode;
    match facts.others_can_write(state) {
        Others::Nobody => {}
        Others::These(_) if is_by_tcb(facts, state) => {}
        Others::These(_) if state.meta.uid != 0 => {
            wrong.push(format!(
                "it {}",
                facts.belongs_to(state.meta.uid, "change it")
            ));
        }
        Others::These(who) => wrong.push(format!("{} (mode {mode:04o})", who.can("change it"))),
        Others::CannotTell(why) => unsure.push(why),
    }
    if hashes != Hashes::Elsewhere && state.meta.is_file() {
        match facts.others_read_hashes(state) {
            Others::Nobody => {}
            Others::These(who) if hashes == Hashes::NotYet => wrong.push(format!(
                "{} (mode {mode:04o}), and the hash of the next password comes into it",
                who.can("read it")
            )),
            Others::These(who) => wrong.push(reads_hashes(&who, mode)),
            Others::CannotTell(why) => unsure.push(why),
        }
    }
    wrong
}

fn reads_hashes(who: &Who, mode: u32) -> String {
    let can = who.can("read it");
    format!("{can} (mode {mode:04o}), and password hashes are kept in it")
}

fn holds_hashes(facts: &Facts, path: &str) -> bool {
    let has = |field: &[u8]| Kept::read(field).hash().is_some();
    match path {
        "/etc/passwd" => facts.accounts.all().iter().any(|a| has(&a.password)),
        "/etc/group" => facts.accounts.all_groups().iter().any(|g| has(&g.password)),
        _ => false,
    }
}

/// `dev can …` as `Dev can …`, for the beginning of a sentence.
pub(super) fn capital(text: &str) -> String {
    let mut text = text.to_string();
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

/// `a` and `b` as `A, and b.`
fn sentence(parts: &[String]) -> String {
    format!("{}.", capital(&parts.join(", and ")))
}

/// The lines of a file of authorized keys that have one.
fn lines_with_keys(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let lines = bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
    let lines = lines.filter(|line| !line.is_empty() && line[0] != b'#');
    lines.filter(|line| {
        // The key itself always begins like this, whatever stands before.
        line.split(|b| b.is_ascii_whitespace())
            .any(|word| word.starts_with(b"AAAA") && word.len() > 30)
    })
}

/// How many keys are in a file of authorized ones.
fn keys_in(bytes: &[u8]) -> usize {
    lines_with_keys(bytes).count()
}

/// The command that a line has run for whoever comes with its key, whatever he
/// asks for: `no-pty,command="/usr/bin/backup" ssh-ed25519 AAAA…`, `sshd(8)`.
fn command_of(line: &[u8]) -> Option<String> {
    const OPTION: &[u8] = b"command=\"";
    let options = line.windows(OPTION.len()).position(|part| {
        // The server makes no difference between small letters and capitals.
        part.eq_ignore_ascii_case(OPTION)
    })?;
    let key = line.windows(5).position(|part| part == b" AAAA")?;
    let rest = line.get(options + OPTION.len()..key)?;
    // A quote in it has a stroke before it.
    let end = (0..rest.len()).find(|at| rest[*at] == b'"' && (*at == 0 || rest[at - 1] != b'\\'));
    Some(shown(&rest[..end?]))
}

/// The only command that all keys of a file are for.
fn only_command(bytes: &[u8]) -> Option<String> {
    let mut all = lines_with_keys(bytes).map(command_of);
    let first = all.next()??;
    all.all(|other| other.as_ref() == Some(&first))
        .then_some(first)
}

/// A file with keys that let somebody log in.
struct KeyFile {
    path: Vec<u8>,
    keys: usize,
    whose: Whose,
    /// What whoever comes with one of them has run, and nothing else.
    only: Option<String>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Whose {
    Account(String),
    /// Root's as long as the system is in its initial memory disk, and whether
    /// the server for that is on the disk.
    RootsAtFirst(bool),
    /// A home that belongs to no account.
    Nobodys,
    /// What every home is made from.
    Every,
}

/// Where new homes are copied from.
const SKELETON: &str = "/etc/skel";

/// From where Debian puts keys into the initial memory disk, for the SSH server
/// by which somebody opens the disk of the system from afar
/// (`dropbear-initramfs`; until 2021 it was the second place).
const INTO_THE_MEMORY_DISK: &[&str] = &["/etc/dropbear/initramfs", "/etc/dropbear-initramfs"];

/// From where a module of dracut's does the same, with the system's own OpenSSH:
/// `dracut-sshd`. The first one counts. Without these it takes the file for the
/// running system.
const BY_DRACUT: &[&str] = &[
    "/root/.ssh/dracut_authorized_keys",
    "/etc/dracut-sshd/authorized_keys",
];

/// The files with keys there, one with all of them, or else one for each, and
/// whether there is a server that goes with them.
fn into_the_memory_disk(facts: &Facts) -> Vec<(Vec<u8>, bool)> {
    let mut found = Vec::new();
    for directory in INTO_THE_MEMORY_DISK {
        let all = format!("{directory}/authorized_keys");
        let each = ["dsa", "rsa", "ecdsa", "ed25519"];
        let each = each.map(|kind| format!("{directory}/id_{kind}.pub"));
        match facts.tree.stat(all.as_bytes()) {
            Some(_) => found.push(all.into_bytes()),
            None => found.extend(each.map(String::into_bytes)),
        }
    }
    let dropbear = facts.ssh.dropbear.is_some();
    let mut found: Vec<(Vec<u8>, bool)> = found.into_iter().map(|path| (path, dropbear)).collect();
    let modules = facts.tree.list(b"/usr/lib/dracut/modules.d");
    if modules.iter().any(|module| module.ends_with(b"sshd")) {
        let mut paths = BY_DRACUT.iter().map(|path| path.as_bytes());
        let first = paths.find(|path| facts.tree.stat(path).is_some());
        found.extend(first.map(|path| (path.to_vec(), facts.ssh.open_ssh.is_some())));
    }
    found
}

/// Where servers look for keys: where the settings say, and in the usual places
/// when they do not or when there is a server that does not read them.
fn places_for_keys(facts: &Facts) -> Vec<Vec<u8>> {
    const KEYS: &[&str] = &["authorizedkeysfile"];
    let ssh = facts.ssh.open_ssh.as_ref();
    let told = ssh.is_some_and(|ssh| ssh.first_of(KEYS).is_some());
    let mut patterns: Vec<Vec<u8>> = Vec::new();
    if !told || facts.ssh.dropbear.is_some() || !facts.ssh.others.is_empty() {
        patterns.push(b"%h/.ssh/authorized_keys".to_vec());
        patterns.push(b"%h/.ssh/authorized_keys2".to_vec());
    }
    let lines = ssh.into_iter();
    let lines = lines.flat_map(|ssh| ssh.first_of(KEYS).into_iter().chain(ssh.for_some(KEYS)));
    for path in lines.flat_map(|line| &line.values) {
        if path == b"none" {
            continue;
        }
        let whole = path.starts_with(b"/") || path.starts_with(b"%h");
        patterns.push(if whole {
            path.clone()
        } else {
            join(b"%h", path)
        });
    }
    patterns
}

/// What on the disk keeps a key in this file from letting anybody in as this
/// account now: all of it that is known here.
fn in_the_way(facts: &Facts, account: Option<&str>, file: &[u8]) -> Vec<String> {
    let never_started = || {
        let is_known = !facts.startup.unknown() && facts.startup.another.is_empty();
        is_known.then(|| "that nothing was found that starts the SSH server".to_string())
    };
    let Some(ssh) = &facts.ssh.open_ssh else {
        let Some(dropbear) = &facts.ssh.dropbear else {
            let none = facts.ssh.others.is_empty();
            let none = none.then(|| "that there is no SSH server on the disk".to_string());
            return none.into_iter().collect();
        };
        let started = !dropbear.told.is_empty() || !facts.ssh.others.is_empty();
        let never = (!started).then(never_started).flatten();
        return never.into_iter().collect();
    };
    if facts.ssh.dropbear.is_some() || !facts.ssh.others.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    if ssh.comes == Comes::NotSeen {
        found.extend(never_started());
    }
    let off = |called: &str| {
        let key = called.to_ascii_lowercase();
        let line = ssh.first_of(&[&key]).filter(|line| line.is("no"))?;
        let never = ssh.for_some(&[&key]).all(|line| line.is("no"));
        never.then(|| format!("`{called} no` in `{}`", shown(&line.by)))
    };
    found.extend(off("PubkeyAuthentication"));
    let mut accounts = facts.accounts.all().iter();
    let Some(account) = accounts.find(|one| Some(&one.name[..]) == account) else {
        return found;
    };
    if account.uid == 0 {
        found.extend(off("PermitRootLogin"));
    }
    found.extend(not_let_in(facts, ssh, account));
    let pam = ssh.first_of(&["usepam"]).is_some_and(|line| line.is("yes"));
    let pam = pam || ssh.for_some(&["usepam"]).next().is_some();
    if !pam && facts.accounts.is_locked(account) {
        found.push("that its password is locked, which counts where no PAM is asked".to_string());
    }
    let shell = &account.shell[..];
    let is_missing = shell.starts_with(b"/") && facts.tree.stat(shell).is_none();
    if is_missing && ssh.all("chrootdirectory").next().is_none() {
        found.push(format!("that its shell `{}` is not there", shown(shell)));
    }
    let strict = |line: &Directive| !line.is("no");
    let strict = ssh.first_of(&["strictmodes"]).is_none_or(strict)
        && ssh.for_some(&["strictmodes"]).next().is_none();
    if let Some(open) = strict
        .then(|| open_to_others(facts, account, file))
        .flatten()
    {
        found.push(format!(
            "that `{}` can be changed by others, and the server passes over a key there",
            shown(&open)
        ));
    }
    found
}

/// The list in the settings that keeps an account out: one that it is on, or one
/// that it is not on.
fn not_let_in(facts: &Facts, ssh: &OpenSsh, account: &Account) -> Option<String> {
    let members = |gid: u32| facts.accounts.members(gid);
    let groups = facts.accounts.all_groups().iter();
    let groups = groups.filter(|group| {
        group.gid == account.gid
            || group.members.contains(&account.name)
            || members(group.gid).contains(&&account.name[..])
    });
    let groups: Vec<&[u8]> = groups.map(|group| group.name.as_bytes()).collect();
    let own = [account.name.as_bytes()];
    let lists: [(&str, &[&[u8]], bool); 4] = [
        ("DenyUsers", &own, false),
        ("AllowUsers", &own, true),
        ("DenyGroups", &groups, false),
        ("AllowGroups", &groups, true),
    ];
    let found = lists.into_iter().find_map(|(called, names, lets_in)| {
        let key = called.to_ascii_lowercase();
        // What holds for some connections only, or takes a name out again, nobody
        // can follow for all of them.
        if ssh.for_some(&[&key]).next().is_some() {
            return None;
        }
        let lines: Vec<&Directive> = ssh.all(&key).collect();
        let patterns = || lines.iter().flat_map(|line| &line.values);
        if lines.is_empty() || patterns().any(|pattern| pattern.starts_with(b"!")) {
            return None;
        }
        let is_named = |pattern: &Vec<u8>| {
            // `dev@10.0.0.*`: only from there.
            let from = pattern.iter().rposition(|b| *b == b'@');
            let from = from.filter(|_| called.ends_with("Users"));
            let names = names
                .iter()
                .any(|name| fits(&pattern[..from.unwrap_or(pattern.len())], name));
            names && (lets_in || from.is_none())
        };
        let by = shown(&lines[0].by);
        match patterns().any(is_named) {
            true if !lets_in => Some(format!("`{called}` in `{by}`")),
            false if lets_in => Some(format!("that `{called}` in `{by}` does not name it")),
            _ => None,
        }
    });
    found
}

/// What on the way from an account's home to its keys others can change, or is
/// another account's: `auth_secure_path` of OpenSSH.
fn open_to_others(facts: &Facts, account: &Account, file: &[u8]) -> Option<Vec<u8>> {
    let home = facts.tree.directory(&account.home).unwrap_or_default();
    let mut path = facts.tree.resolve(file).ok()?;
    loop {
        let state = facts.states_at(&path).last()?;
        let is_its = [0, account.uid].contains(&state.meta.uid);
        if !is_its || state.meta.mode & 0o022 != 0 {
            return Some(path);
        }
        if path == home || path.len() <= 1 {
            return None;
        }
        path = split(&path).0.to_vec();
    }
}

/// The command that the server in the initial memory disk has run for everybody
/// who gets in: `-c cryptroot-unlock`, `dropbear(8)`.
fn only_command_at_first(facts: &Facts) -> Option<String> {
    let files = [
        "/etc/dropbear/initramfs/dropbear.conf",
        "/etc/dropbear-initramfs/config",
    ];
    let text = files
        .iter()
        .find_map(|file| match facts.tree.read(file.as_bytes(), 1 << 20) {
            Found::There(text) => Some(text),
            _ => None,
        })?;
    let text = String::from_utf8_lossy(&text).into_owned();
    let mut lines = text.lines().map(str::trim).rev();
    let options = lines.find_map(|line| line.strip_prefix("DROPBEAR_OPTIONS="))?;
    let options = options.trim_matches(['"', '\'']);
    let mut words = options.split_whitespace();
    words.find(|word| *word == "-c")?;
    let command = words.next()?.trim_matches(['"', '\'']);
    Some(command.to_string())
}

/// All of them, and why some could not be read.
fn key_files(facts: &Facts) -> (Vec<KeyFile>, Vec<String>) {
    const FILE_MAX: u64 = 64 * 1024 * 1024;
    let patterns = places_for_keys(facts);
    let accounts = facts.accounts.all();
    let mut paths: Vec<(Vec<u8>, Whose)> = Vec::new();
    for account in accounts {
        let whose = Whose::Account(account.name.clone());
        for pattern in &patterns {
            paths.push((filled_in(pattern, account), whose.clone()));
        }
        if account.uid == 0 {
            // OpenWrt keeps root's there.
            paths.push((b"/etc/dropbear/authorized_keys".to_vec(), whose));
        }
    }
    // A home whose account is gone, or was never made. Which one an account has
    // goes by where it is: `/home/a` and `/var/home/a` can be the same.
    let place = |home: &[u8]| facts.tree.directory(home).unwrap_or_else(|| home.to_vec());
    let homes: BTreeSet<Vec<u8>> = accounts.iter().map(|one| place(&one.home)).collect();
    let mut others: Vec<(Vec<u8>, Whose)> = Vec::new();
    for name in facts.tree.list(b"/home") {
        others.push((join(b"/home", &name), Whose::Nobodys));
    }
    others.push((b"/root".to_vec(), Whose::Nobodys));
    others.push((SKELETON.as_bytes().to_vec(), Whose::Every));
    for (home, whose) in others {
        if !homes.contains(&place(&home)) {
            let inside = patterns.iter().filter_map(|one| one.strip_prefix(b"%h/"));
            let inside = inside.filter(|file| !file.contains(&b'%'));
            paths.extend(inside.map(|file| (join(&home, file), whose.clone())));
        }
    }
    let early = into_the_memory_disk(facts).into_iter();
    paths.extend(early.map(|(path, served)| (path, Whose::RootsAtFirst(served))));
    let mut found = Vec::new();
    let mut unread = Vec::new();
    let mut seen: BTreeSet<(Vec<u8>, Whose)> = BTreeSet::new();
    for (path, whose) in paths {
        let real = facts.tree.resolve(&path).unwrap_or_else(|_| path.clone());
        if !seen.insert((real, whose.clone())) {
            continue;
        }
        if let Some(bytes) = facts.tree.says(&path, FILE_MAX, &mut unread) {
            let keys = keys_in(&bytes);
            if keys > 0 {
                // A home is often called by another name than the directory has,
                // such as `/bin`.
                let path = facts.tree.place(&path).unwrap_or(path);
                let only = only_command(&bytes).or_else(|| match whose {
                    Whose::RootsAtFirst(_) => only_command_at_first(facts),
                    _ => None,
                });
                found.push(KeyFile {
                    path,
                    keys,
                    whose,
                    only,
                });
            }
        }
    }
    (found, unread)
}

/// The accounts that can be logged in to with a key, for the draft of a
/// declaration.
pub(crate) fn with_keys(facts: &Facts) -> BTreeSet<String> {
    let (files, _) = key_files(facts);
    let accounts = files.into_iter().filter_map(|file| match file.whose {
        Whose::Account(name) => Some(name),
        Whose::RootsAtFirst(_) => Some("root".to_string()),
        _ => None,
    });
    accounts.collect()
}

/// Keys that stand in the settings of what sets the system up when it starts
/// for the first time: whose they are, in which file and how many, and what
/// gives them.
fn at_the_first_start<'a>(
    facts: &'a Facts,
) -> impl Iterator<Item = (&'a str, &'a [u8], usize, &'a FirstStart)> {
    let all = facts.startup.first_start.iter().flat_map(|one| {
        let keys: Vec<(&str, &[u8], usize)> = match &one.makes {
            Makes::Account(account) => {
                let of_each = account.keys.iter();
                let of_each = of_each.map(|(file, keys)| (&account.name[..], &file[..], *keys));
                of_each.collect()
            }
            Makes::KeyOf(name) => vec![(name, &one.by, 1)],
            _ => Vec::new(),
        };
        keys.into_iter()
            .map(move |(name, file, keys)| (name, file, keys, one))
    });
    all.filter(|(_, _, keys, _)| *keys > 0)
}

/// Without a finding, and why that is no defect:
/// * a file without a key in it: comments let nobody in;
/// * a key of an account that is declared to log in, by a key or a password.
///   What the initial memory disk has is root's;
/// * a key in a file no server reads: it opens nothing; what a command gives
///   the server is said to be unseen. Without a server that is known here the
///   usual places are asked all the same: another one may look there.
pub(crate) fn login_keys(facts: &Facts) -> Verdict {
    let (_, system) = match declared(facts) {
        Ok(both) => both,
        Err(verdict) => return *verdict,
    };
    let (files, mut unread) = key_files(facts);
    let mut findings = Vec::new();
    let mut allowed: Vec<String> = Vec::new();
    // What the declaration says against it.
    let mut against = |name: &str| match system.accounts.get(name).map(|one| one.login) {
        Some(Login::Key | Login::Password) => {
            allowed.push(name.to_string());
            None
        }
        Some(Login::None) => Some("the declaration gives that account no login"),
        None => Some("the declaration does not name that account"),
    };
    let but = |what: Vec<String>| match &what[..] {
        [] => String::new(),
        [only] => format!(" All that keeps it out is {only}."),
        [first @ .., last] => {
            format!(
                " What keeps it out now is {}, and {last}.",
                first.join(", ")
            )
        }
    };
    let holder = |keys: usize, which: &str| match keys {
        1 => format!("Whoever has the other half of the key {which}"),
        many => format!("Whoever has the other half of one of the {many} keys {which}"),
    };
    for file in files {
        let holder = holder(file.keys, "in it");
        // What a key is for, or how he gets in whose key is for anything.
        let gets_in = match &file.only {
            Some(command) => format!("has `{command}` run over SSH"),
            None => "gets in over SSH".to_string(),
        };
        let account = match &file.whose {
            Whose::Account(name) => Some(&name[..]),
            _ => None,
        };
        // The settings of the system's own server do not count in the memory disk.
        let but = but(match &file.whose {
            Whose::RootsAtFirst(true) => Vec::new(),
            Whose::RootsAtFirst(false) => {
                vec!["that there is no server for it on the disk".to_string()]
            }
            _ => in_the_way(facts, account, &file.path),
        });
        let why = match &file.whose {
            Whose::Account(name) => match against(name) {
                Some(why) => format!("{holder} {gets_in} as `{name}`, and {why}.{but}"),
                None => continue,
            },
            Whose::RootsAtFirst(_) => match against("root") {
                Some(why) => format!(
                    "{holder} {gets_in} as `root` as long as the system is in its initial memory \
                     disk, and {why}.{but}"
                ),
                None => continue,
            },
            Whose::Nobodys => format!(
                "{holder} {gets_in} as whichever account this directory is given to next: now none \
                 has it.{but}"
            ),
            Whose::Every => format!(
                "{holder} {gets_in} as every account whose home is made from now on: that is \
                 copied from here.{but}"
            ),
        };
        findings.push(finding(shown(&file.path), why));
    }
    for (name, file, keys, one) in at_the_first_start(facts) {
        let Some(why) = against(name) else {
            continue;
        };
        let when = match one.perhaps {
            true => ", when it finds data for this machine,",
            false => "",
        };
        let given = format!(
            "in it, which {} gives to `{name}` at the first start{when}",
            one.with
        );
        let holder = holder(keys, &given);
        let but = but(in_the_way(facts, Some(name), b"/"));
        let why = format!("{holder} gets in over SSH, and {why}.{but}");
        findings.push(finding(shown(file), why));
    }
    let ssh = facts.ssh.open_ssh.as_ref();
    // Whoever holds one of these can make a key for any account.
    for line in ssh.iter().flat_map(|ssh| ssh.all("trustedusercakeys")) {
        for path in line.values.iter().filter(|path| *path != b"none") {
            let says = facts.tree.says(path, 64 * 1024 * 1024, &mut unread);
            if says.is_some_and(|bytes| keys_in(&bytes) > 0) {
                findings.push(finding(
                    shown(path),
                    "Whoever has the other half of a key in it can log in as any account that the \
                     server lets in (`TrustedUserCAKeys`).",
                ));
            }
        }
    }
    let mut verdict = Verdict::of(findings);
    if verdict.outcome == Outcome::Pass && allowed.is_empty() {
        verdict =
            verdict.noting("No SSH server finds a key on this disk that lets anybody log in.");
    }
    if !allowed.is_empty() {
        allowed.dedup();
        verdict = verdict.noting(format!("With keys, as declared: {}.", listed(&allowed, 5)));
    }
    // systemd's own program for that has them out of its records of accounts,
    // and of all others it knows none (`userdbctl(1)`).
    let has_none = |line: &&Directive| {
        let first = line.values.first().map(|word| name(word));
        first == Some(b"userdbctl") && facts.accounts.of_systemd == 0
    };
    let command = ssh.and_then(|ssh| ssh.first_of(&["authorizedkeyscommand"]));
    let command = command.filter(|line| !line.is("none") && !has_none(line));
    if let Some(line) = command {
        unread.push(format!(
            "the SSH server also asks `{}` for keys, and which ones it has is not on the disk",
            line.shown()
        ));
    }
    unread.extend(facts.ssh.unseen.iter().cloned());
    unread.extend(facts.accounts.unanswered(Asks::Who));
    verdict.without(&unread)
}

/// `%h` is the home of the account, `%u` its name, `%U` its number.
fn filled_in(pattern: &[u8], account: &Account) -> Vec<u8> {
    let mut out = Vec::new();
    let mut bytes = pattern.iter();
    while let Some(byte) = bytes.next() {
        match (byte, byte == &b'%') {
            (_, true) => match bytes.next() {
                Some(b'h') => out.extend_from_slice(&account.home),
                Some(b'u') => out.extend_from_slice(account.name.as_bytes()),
                Some(b'U') => out.extend_from_slice(account.uid.to_string().as_bytes()),
                Some(other) => out.push(*other),
                None => {}
            },
            (byte, _) => out.push(*byte),
        }
    }
    // The home of some is `/`.
    out.dedup_by(|next, last| (*next, *last) == (b'/', b'/'));
    out
}
