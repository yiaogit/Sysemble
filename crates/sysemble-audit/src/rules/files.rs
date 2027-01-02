//! Files: whose they are, who can change them, and what should not be there.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};

use super::accounts::capital;
use super::as_told::AsTold;
use super::origin::compiled_from;
use super::{finding, Verdict};
use crate::catalogue::Severity;
use crate::facts::access::{self, Others, Person, State, START, WRITE};
use crate::facts::contents::Content;
use crate::facts::loader::{command, FirstLine};
use crate::facts::packages::Rights;
use crate::facts::secrets::{self, is_history};
use crate::facts::start_files::taken_away;
use crate::facts::startup::decides::Decides;
use crate::facts::startup::shell::whole;
use crate::facts::startup::systemd::{words, Unit};
use crate::facts::startup::Started;
use crate::facts::Facts;
use crate::report::Finding;
use crate::text::{counted, listed, meant, shown};
use crate::tree::{join, made_later, name, split, tell, within, Entry, Found, Kind, Meta};

/// What was found by going through all files is all there is only when all were
/// seen.
pub(crate) fn seen_whole(facts: &Facts, verdict: Verdict) -> Verdict {
    let verdict = verdict.without(&facts.walk.unseen);
    verdict.without(&facts.at_start.laid_over)
}

/// The same for a rule about what is in the files.
pub(crate) fn read_whole(facts: &Facts, verdict: Verdict) -> Verdict {
    let unread = &facts.contents.unread;
    let verdict = match unread.first() {
        Some(first) => verdict.in_part(&format!(
            "{} could not be read; the first one is `{}`",
            counted(unread.len(), "file", "files"),
            shown(&facts.walk.entries[*first].path)
        )),
        None => verdict,
    };
    seen_whole(facts, verdict)
}

/// The same for a rule about who may do what with these entries: whom a list
/// names that could not be read nobody knows.
fn lists_whole(facts: &Facts, verdict: Verdict, about: impl Fn(&Entry) -> bool) -> Verdict {
    let unread: Vec<String> = facts
        .contents
        .lists_unread
        .iter()
        .map(|(index, why)| (&facts.walk.entries[*index], why))
        .filter(|(entry, _)| about(entry))
        .map(|(entry, why)| access::unread(&entry.path, why))
        .collect();
    from_the_start(facts, seen_whole(facts, verdict.without(&unread)))
}

/// The same for whoever has to know what is made of the files at every start.
pub(crate) fn from_the_start(facts: &Facts, verdict: Verdict) -> Verdict {
    verdict.without(&facts.at_start.unseen)
}

/// What `judge` says of every entry, as it is on the disk and in each way it is
/// from the start on: the same of several is said once.
fn judged<'a, T: PartialEq>(
    facts: &'a Facts,
    judge: impl Fn(&State<'a>) -> Option<T>,
) -> Vec<(State<'a>, T)> {
    let mut found: Vec<(State, T)> = Vec::new();
    for state in facts.states() {
        let Some(says) = judge(&state) else {
            continue;
        };
        let on_disk = state.by.and(state.index).map(|index| facts.state(index));
        let before = on_disk.and_then(|on_disk| judge(&on_disk));
        let mut of_it = found
            .iter()
            .rev()
            .take_while(|(one, _)| one.by.is_some() && one.path == state.path);
        let known = before.as_ref() == Some(&says) || of_it.any(|(_, one)| *one == says);
        if !known {
            found.push((state, says));
        }
    }
    found
}

/// What a program is marked to give to whoever starts it.
#[derive(PartialEq)]
struct Marks {
    /// `run as root (setuid)`
    gives: String,
    /// Why nobody gets anything by them.
    ignored: Option<String>,
    /// Who gets to it, where not everybody does.
    only: Option<String>,
    /// What everybody has who can have it do whatever he wants, when that is as
    /// good as all.
    all: Option<&'static str>,
    /// Some of it by capabilities, which are a mark of their own.
    is_capable: bool,
}

/// The marks on a program that is there to be started, and what the kernel
/// makes of them.
fn marks(facts: &Facts, state: &State, script: bool) -> Result<Option<Marks>, String> {
    let mode = state.meta.mode;
    let mut gives = Vec::new();
    let mut all = None;
    if mode & 0o2010 == 0o2010 && state.meta.gid == 0 {
        all = Some("whoever starts it can do all that root's group may");
    }
    if mode & 0o4000 != 0 {
        gives.push(match state.meta.uid {
            0 => "as root (setuid)".to_string(),
            uid => format!("as {} (setuid)", facts.accounts.call_user(uid)),
        });
    }
    // Without the group's own right to start it, the bit means something else.
    if mode & 0o2010 == 0o2010 {
        let group = facts.accounts.call_group(state.meta.gid);
        gives.push(format!("with the group {group} (setgid)"));
    }
    let by_mode = gives.len();
    let mut of_a_container = None;
    let value = match state.index {
        Some(_) => facts.tree.capabilities(state.path)?,
        None => None,
    };
    if let Some(value) = value {
        if let Some((names, root)) = capabilities(&value) {
            of_a_container = root.filter(|root| *root != 0);
            if of_a_container.is_none() && LEAD_TO_ALL.iter().any(|one| names.contains(one)) {
                all = Some("whoever starts it is as good as root");
            }
            gives.push(format!("with {names}"));
        }
    }
    if mode & 0o4000 != 0 && state.meta.uid == 0 {
        all = Some("whoever starts it is root");
    }
    if gives.is_empty() {
        return Ok(None);
    }
    let started = state.given(START);
    let by_others = started.everybody
        || started.group
        || !started.listed_users.is_empty()
        || !started.listed_groups.is_empty();
    let (only, ways) = who_gets_there(facts, state);
    let mount = facts.mounts.over(state.path);
    let refused = mount.and_then(|mount| {
        let (option, then) = [
            ("exec", "starts nothing from there"),
            ("suid", "ignores such marks there"),
        ]
        .into_iter()
        .find(|(what, _)| mount.forbids(what))?;
        let at = shown(&mount.at);
        Some(format!(
            "the system mounts `{at}` with `no{option}`, so the kernel {then}"
        ))
    });
    // To become itself is nothing new for an account, and root has all the rest.
    // Another right is new to an owner who is not root.
    let has_it_all = state.meta.uid == 0 || gives.len() == 1 && mode & 0o4000 != 0;
    let only = match by_others || has_it_all {
        true => only,
        false => Some(format!(
            "only {}, whose it is, may",
            facts.accounts.call_user(state.meta.uid)
        )),
    };
    let ignored = if script {
        Some("the kernel ignores that mark on a script: it runs as whoever starts it".to_string())
    } else if !by_others && has_it_all {
        Some("nobody but its owner may start it, who can do that anyway".to_string())
    } else if let Some(nobody) = ways {
        Some(nobody)
    } else if by_mode == 0 && ONLY_START_OTHERS.contains(&name(state.path)) {
        Some("it only starts other programs, and these do not get that from it".to_string())
    } else if refused.is_some() {
        refused
    } else {
        of_a_container
            .filter(|_| by_mode == 0)
            .map(|root| format!("that counts only in a container in which number {root} is root"))
    };
    Ok(Some(Marks {
        gives: format!("run {}", gives.join(" and ")),
        ignored,
        only,
        all,
        is_capable: gives.len() > by_mode,
    }))
}

/// Programs that do nothing else than to start another one. What a program has by
/// capabilities ends where it starts the next, unlike what it has by becoming
/// root: `cap_bprm_creds_from_file` in the kernel.
const ONLY_START_OTHERS: &[&[u8]] = &[
    b"chrt", b"env", b"ionice", b"nice", b"setarch", b"setsid", b"stdbuf", b"taskset", b"timeout",
];

/// Who gets to a program in a directory that is closed to everybody: in words
/// for who does, or for nobody but root doing so.
fn who_gets_there(facts: &Facts, state: &State) -> (Option<String>, Option<String>) {
    if state.reachable {
        return (None, None);
    }
    let mut only = None;
    let mut above = state.path;
    while above.len() > 1 {
        above = split(above).0;
        let there = facts.states_at(above);
        // As it is then, where the start changes it.
        let Some(directory) = there.last().filter(|one| !one.given(START).everybody) else {
            continue;
        };
        match facts.others_can_enter(&directory) {
            Others::Nobody => {
                let nobody = format!("nobody but root gets into `{}`", shown(above));
                return (None, Some(nobody));
            }
            Others::These(who) => only = Some(format!("only {} gets there", who.name)),
            Others::CannotTell(_) => {}
        }
    }
    (only, None)
}

#[rustfmt::skip]
const CAPABILITIES: &[&str] = &[
    "chown", "dac_override", "dac_read_search", "fowner", "fsetid", "kill", "setgid", "setuid",
    "setpcap", "linux_immutable", "net_bind_service", "net_broadcast", "net_admin", "net_raw",
    "ipc_lock", "ipc_owner", "sys_module", "sys_rawio", "sys_chroot", "sys_ptrace", "sys_pacct",
    "sys_admin", "sys_boot", "sys_nice", "sys_resource", "sys_time", "sys_tty_config", "mknod",
    "lease", "audit_write", "audit_control", "setfcap", "mac_override", "mac_admin", "syslog",
    "wake_alarm", "block_suspend", "audit_read", "perfmon", "bpf", "checkpoint_restore",
];

/// Those by which a program that does what it is told gets all the others, or
/// reads and changes everything: it becomes another account, passes over who may
/// open a file or whose it is, gets into other programs, or into the kernel.
const LEAD_TO_ALL: &[&str] = &[
    "all of root's rights",
    "cap_chown",
    "cap_dac_override",
    "cap_dac_read_search",
    "cap_fowner",
    "cap_mknod",
    "cap_setfcap",
    "cap_setgid",
    "cap_setuid",
    "cap_sys_admin",
    "cap_sys_module",
    "cap_sys_ptrace",
    "cap_sys_rawio",
];

/// The names of the capabilities a file gives, from the form the kernel keeps
/// them in: a version, then what is permitted and what is inherited, 32 at a
/// time, and in the third version the number of the account that is root where
/// they count. `None` when it gives none: what may only be inherited is
/// nothing to anybody who has nothing to pass on.
fn capabilities(value: &[u8]) -> Option<(String, Option<u32>)> {
    let word = |at: usize| -> Option<u32> {
        let four = value.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(four.try_into().ok()?))
    };
    let half = |at: usize| u64::from(word(at).unwrap_or(0));
    let version = half(0) >> 24;
    // The first version has only the first 32.
    let permitted = half(4) | if version >= 2 { half(12) << 32 } else { 0 };
    let names: Vec<String> = CAPABILITIES
        .iter()
        .enumerate()
        .filter(|(bit, _)| (permitted >> bit) & 1 == 1)
        .map(|(_, name)| format!("cap_{name}"))
        .collect();
    let root = if version >= 3 { word(20) } else { None };
    match names.len() {
        0 => None,
        all if all == CAPABILITIES.len() => Some(("all of root's rights".to_string(), root)),
        _ => Some((names.join(", "), root)),
    }
}

/// Everything with such marks, and why some could not be read.
fn marked<'a>(facts: &'a Facts) -> (Vec<(State<'a>, Marks)>, Vec<String>) {
    let scripts: HashSet<usize> = facts
        .contents
        .programs
        .iter()
        .filter(|(_, content)| matches!(content, Content::Script(_)))
        .map(|(index, _)| *index)
        .collect();
    let unread = RefCell::new(Vec::new());
    let found = judged(facts, |state| {
        if !state.meta.starts() {
            return None;
        }
        let script = state.index.is_some_and(|index| scripts.contains(&index));
        marks(facts, state, script).unwrap_or_else(|why| {
            tell(
                &mut unread.borrow_mut(),
                format!(
                    "the capabilities of `{}` cannot be read ({why})",
                    shown(state.path)
                ),
            );
            None
        })
    });
    (found, unread.into_inner())
}

/// Where a program of this name is that gives whoever starts it, and is not
/// root, all of these capabilities, or all there are.
pub(super) fn gives(facts: &Facts, called: &str, capabilities: &[&str]) -> Option<String> {
    let (marked, _) = marked(facts);
    let fits = |state: &State, marks: &Marks| {
        let has = |what: &str| marks.gives.contains(what);
        let all = has("as root (setuid)") || has("all of root's rights");
        name(state.path) == called.as_bytes()
            && marks.ignored.is_none()
            && (all || capabilities.iter().all(|one| has(one)))
    };
    let one = marked.iter().find(|(state, marks)| fits(state, marks));
    one.map(|(state, _)| shown(state.path))
}

/// What a package gave to a program otherwise than it is now, behind whoever
/// says so.
fn brought(facts: &Facts, state: &State, is_capable: bool) -> Option<String> {
    let its = facts.packages.rights(state.path)?;
    let now = &state.meta;
    let how = given_otherwise(&its, now, is_capable)?;
    Some(match its.said_by {
        Some(file) => format!("`{file}` has it {how}"),
        None => format!("its package brought it {how}"),
    })
}

fn given_otherwise(its: &Rights, now: &Meta, is_capable: bool) -> Option<String> {
    if is_capable && its.is_capable == Some(false) {
        return Some("without any capability".to_string());
    }
    if its.mode & 0o6000 != now.mode & 0o6000 {
        return Some(format!("with mode {:04o}", its.mode));
    }
    let owner = its
        .uid
        .filter(|uid| now.mode & 0o4000 != 0 && *uid != now.uid);
    let group = its
        .gid
        .filter(|gid| now.mode & 0o2000 != 0 && *gid != now.gid);
    match (owner, group) {
        (Some(uid), _) => Some(format!("belonging to number {uid}")),
        (_, Some(gid)) => Some(format!("with the group number {gid}")),
        _ => None,
    }
}

/// Without a finding, and why that is no defect:
/// * a program that is declared, or that a package brought with these marks:
///   that is what is asked, and the note says how many are only registered. A
///   database that has only names does not say that of a program which does
///   whatever it is told (`as_told.rs`);
/// * a file nobody may start, or a mark without a right to start: the kernel
///   gives nothing for it;
/// * a capability that may only be inherited: whoever starts it has none to
///   pass on;
/// * a program of another system inside of this one: that has a database of its
///   own, and the note says how many there are.
pub(crate) fn privileged(facts: &Facts) -> Verdict {
    let system = facts.look.system;
    let known = system.is_some() || !facts.packages.read.is_empty();
    let declared: HashSet<Vec<u8>> = system
        .into_iter()
        .flat_map(|system| &system.privileged)
        .map(|path| {
            let path = meant(path);
            facts.tree.placed(&path).unwrap_or(path)
        })
        .collect();
    let mut findings = Vec::new();
    let mut registered = Vec::new();
    let mut unsure = Vec::new();
    let mut given_away = false;
    let mut inside = Inside::default();
    let as_told = AsTold::of(facts);
    let (marked, mut unread) = marked(facts);
    let any = !marked.is_empty();
    for (state, marks) in marked {
        let Marks {
            gives,
            ignored,
            all,
            is_capable,
            ..
        } = marks;
        if declared.contains(state.path) {
            continue;
        }
        if inside.has(facts, state.path) {
            continue;
        }
        let path = state.place(shown(state.path));
        let marked = match marks.only {
            None => format!("Whoever starts it, it is marked to {gives}"),
            Some(only) => format!("Whoever starts it ({only}), it is marked to {gives}"),
        };
        let other = brought(facts, &state, is_capable);
        let owned = facts.packages.owns(state.path);
        let its = facts.packages.rights(state.path);
        let unsaid = its.is_none_or(|its| is_capable && its.is_capable.is_none());
        let unsaid = unsaid && (owned || !known);
        let as_told = all
            .filter(|_| unsaid)
            .and_then(|all| Some((as_told.does(state.path)?, all)));
        if owned && other.is_none() && as_told.is_none() {
            registered.push(path);
            continue;
        }
        given_away |= as_told.is_some();
        // The mark gives nobody anything now. That somebody set it is still
        // worth a look: he believed something else, and it counts as soon as
        // another program is put into the file or the file somewhere else.
        if let Some(why) = ignored {
            let mut one = finding(path, state.since(format!("{marked}, but {why}.")));
            one.severity = Some(Severity::Low);
            findings.push(one);
        } else if let Some((does, all)) = as_told {
            let says = match owned {
                true => "the package database has only its name, not with which rights it came",
                false => "nothing on the disk says who wants it so",
            };
            let why = format!(
                "{marked}, and {does}: {all}. No package brings such a program so, and {says}."
            );
            findings.push(finding(path, state.since(why)));
        } else if let Some(brought) = other {
            let why = format!("{marked}, and {brought}.");
            findings.push(finding(path, state.since(why)));
        } else if !known || !facts.packages.unread.is_empty() {
            unsure.push(path);
        } else {
            let who = match (system.is_some(), facts.packages.read.is_empty()) {
                (true, true) => "the declaration does not name it",
                (true, false) => "neither the declaration nor a package accounts for it",
                _ => "it belongs to no package",
            };
            findings.push(finding(path, state.since(format!("{marked}, and {who}."))));
        }
    }
    if !known && facts.packages.unread.is_empty() {
        let nobody = format!(
            "There is no declaration that says which programs may have such rights, and {}.",
            facts.packages.not_found()
        );
        let there = match unsure.len() {
            0 => String::new(),
            _ => format!("There are: {}.", listed(&unsure, 5)),
        };
        // Nobody has to say it of those that give everything away.
        let verdict = match given_away {
            true => Verdict::of(findings).noting(nobody),
            false => Verdict::not_applicable(nobody),
        };
        return verdict.noting(there).noting(inside.marked());
    }
    if let (false, Some((_, why))) = (unsure.is_empty(), facts.packages.unread.first()) {
        unread.push(format!(
            "whether a package brought {} cannot be said: {why}",
            listed(&unsure, 5)
        ));
    }
    let none = match any {
        true => "",
        false => "No program on the disk gives its caller more rights.",
    };
    // dpkg writes down only what somebody has changed on this machine.
    let is_silent = |path: &[u8]| facts.packages.rights(path).is_none();
    let of_dpkg = facts.packages.read.iter().any(|(name, _)| *name == "dpkg");
    let silent = match of_dpkg && registered.iter().any(|path| is_silent(&meant(path))) {
        true => "dpkg does not say with which rights a program came.",
        false => "",
    };
    from_the_start(
        facts,
        read_whole(facts, Verdict::of(findings).without(&unread)),
    )
    .noting(none)
    .noting(silent)
    .noting(inside.marked())
    .noting(only_registered(
        facts,
        counted(
            registered.len(),
            "program with more rights than whoever starts it is",
            "programs with more rights than whoever starts them are",
        ),
        &registered,
    ))
}

/// What was passed over because it belongs to a system inside of this one, and
/// where these are.
#[derive(Default)]
struct Inside {
    count: usize,
    places: BTreeSet<String>,
}

impl Inside {
    /// Whether this is one of them; it is counted then.
    fn has(&mut self, facts: &Facts, path: &[u8]) -> bool {
        let place = facts.system_of(path).map(shown);
        self.count += usize::from(place.is_some());
        let is_one = place.is_some();
        self.places.extend(place);
        is_one
    }

    fn note(&self, one: &str, many: &str, more: &str) -> String {
        let places: Vec<&String> = self.places.iter().collect();
        match self.count {
            0 => String::new(),
            count => format!(
                "{}{more}: {}.",
                counted(count, one, many),
                listed(&places, 3)
            ),
        }
    }

    /// The same of programs that are marked.
    fn marked(&self) -> String {
        let more = " in systems inside of this one, and whether the packages of those brought \
                    them was not asked";
        self.note("more lies", "more lie", more)
    }
}

/// A package database is on the same disk as what it speaks for: that
/// something is in it does not say that anybody wanted it there.
pub(crate) fn only_registered(facts: &Facts, how_many: String, names: &[String]) -> String {
    if names.is_empty() {
        return String::new();
    }
    let managers: Vec<&str> = facts.packages.read.iter().map(|(name, _)| *name).collect();
    format!(
        "{how_many} only registered in the package database ({}), and whoever can write to the \
         disk can write there too: {}.",
        managers.join(", "),
        listed(names, 20)
    )
}

/// The programs a declaration has to name, for the draft of one.
pub(crate) fn privileged_programs(facts: &Facts) -> BTreeSet<String> {
    let (marked, _) = marked(facts);
    marked
        .into_iter()
        .map(|(state, _)| state.path)
        .filter(|path| !facts.packages.owns(path))
        .map(shown)
        .collect()
}

/// The entries everybody can write to that `about` speaks of: those everybody
/// gets to, and how many others there are.
fn open_to_all<'a>(facts: &'a Facts, about: impl Fn(&State) -> bool) -> (Vec<State<'a>>, usize) {
    let open = judged(facts, |state| {
        // Nobody puts anything into a directory he cannot go through.
        let open = about(state)
            && state.given(WRITE).everybody
            && (state.meta.is_file() || state.given(START).everybody);
        open.then_some((state.meta.mode, state.reachable))
    });
    let (reachable, others): (Vec<_>, Vec<_>) = open
        .into_iter()
        .map(|(state, _)| state)
        .partition(|state| state.reachable);
    (reachable, others.len())
}

/// The directories it has to name.
pub(crate) fn open_directories(facts: &Facts) -> BTreeSet<String> {
    let (reachable, _) = open_to_all(facts, |state| state.meta.is_directory());
    let on_the_disk = reachable
        .iter()
        .filter(|state| !is_only_then(state.path, state.by.is_some()));
    on_the_disk.map(|state| shown(state.path)).collect()
}

/// What a system makes in `/run` or `/tmp` for as long as it runs: a
/// declaration speaks of the disk, and need not name it.
fn is_only_then(path: &[u8], at_start: bool) -> bool {
    at_start && made_later(path)
}

/// Without a finding, and why that is no defect:
/// * a file in a directory not everybody gets into: nobody gets to it, and the
///   note counts them;
/// * a link, a pipe, a socket or a device: what a link's own mode says nobody
///   asks, and the others are other rules' or no content;
/// * one that only its group or a list of names may change: the table about
///   files that are not everybody's is about them.
pub(crate) fn open_files(facts: &Facts) -> Verdict {
    let (reachable, others) = open_to_all(facts, |state| state.meta.is_file());
    let findings = reachable
        .iter()
        .map(|state| {
            let mode = state.meta.mode;
            let why = format!("Its mode lets every program on the system change it ({mode:04o}).");
            as_far_as(facts, state, why, |then| then.given(WRITE).everybody)
        })
        .collect();
    lists_whole(facts, Verdict::of(findings), |entry| entry.meta.is_file())
        .noting(not_reached(others, "file", "files"))
}

/// A finding about what `state` gives to others, with what there is to add where
/// nobody has anything of that as the system runs: then it weighs little.
/// `still` says whether it is so in another state of the same entry.
fn as_far_as(facts: &Facts, state: &State, why: String, still: impl Fn(&State) -> bool) -> Finding {
    let but = not_written_to(facts, state.path).or_else(|| only_before(facts, state, still));
    let place = state.place(shown(state.path));
    let severity = but.as_ref().map(|_| Severity::Low);
    let why = format!("{why}{}", but.unwrap_or_default());
    let mut one = finding(place, state.since(why));
    one.severity = severity;
    one
}

/// Nobody writes to a file system that is made once, whatever the modes in it
/// say; but some systems lay another one over it.
fn not_written_to(facts: &Facts, path: &[u8]) -> Option<String> {
    let (at, kind) = facts.made_once(path)?;
    Some(format!(
        " That counts only where something else is laid over `{at}`: it is a {kind}, which nobody \
         writes to."
    ))
}

/// What the disk has is not there any more once the system has started: a file
/// system in memory lies over it, or something makes it otherwise.
fn only_before(facts: &Facts, state: &State, still: impl Fn(&State) -> bool) -> Option<String> {
    if state.by.is_some() {
        return None;
    }
    let over = facts.mounts.over(state.path);
    let in_memory = over.filter(|mount| {
        let kind = [&b"tmpfs"[..], b"ramfs"].contains(&&mount.kind[..]);
        let is_sure = mount.hangs_on().is_none() && !mount.can_be_absent();
        kind && is_sure && mount.at != b"/"
    });
    if let Some(mount) = in_memory {
        return Some(format!(
            " That counts only until the system has started: then `{}` mounts a {} over `{}`.",
            shown(&mount.by),
            shown(&mount.kind),
            shown(&mount.at)
        ));
    }
    let then = facts.at_start.of(state.path).map(|made| made.state());
    let then = then
        .last()
        .filter(|then| then.says.is_none() && !still(then))?;
    Some(format!(
        " That counts only until the system has started: then `{}` makes it otherwise.",
        then.by.unwrap_or_default()
    ))
}

/// What is open to everybody in a directory nobody else gets into.
fn not_reached(count: usize, one: &str, many: &str) -> String {
    if count == 0 {
        return String::new();
    }
    format!(
        "{} open to everybody {} in directories not everybody gets into, and left out.",
        counted(count, one, many),
        if count == 1 { "is" } else { "are" }
    )
}

/// Without a finding, and why that is no defect:
/// * one with a sticky bit that is declared, or when there is no declaration;
/// * one everybody may write to and not go through: nobody puts anything into
///   it;
/// * one below a directory not everybody gets into; the note counts them;
/// * one in `/run` or `/tmp` that is made at every start with a sticky bit: a
///   declaration speaks of the disk.
pub(crate) fn shared_directories(facts: &Facts) -> Verdict {
    let system = facts.look.system;
    let (reachable, others) = open_to_all(facts, |state| state.meta.is_directory());
    let whole = |verdict: Verdict| {
        lists_whole(facts, verdict, |entry| entry.meta.is_directory()).noting(not_reached(
            others,
            "directory",
            "directories",
        ))
    };
    if reachable.is_empty() {
        let none = "No directory that everybody gets to is open to everybody.";
        return whole(Verdict::of(Vec::new()).noting(none));
    }
    let declared: BTreeSet<Vec<u8>> = system
        .into_iter()
        .flat_map(|system| &system.shared_directories)
        .map(|path| {
            let path = meant(path);
            facts.tree.directory(&path).unwrap_or(path)
        })
        .collect();
    let mut findings = Vec::new();
    for state in reachable {
        let mode = state.meta.mode;
        let named = system.is_none()
            || declared.contains(state.path)
            || is_only_then(state.path, state.by.is_some());
        let why = match (mode & 0o1000 != 0, named) {
            (true, true) => continue,
            (false, true) => format!(
                "Its mode lets everybody write here and remove what others put here: it has no \
                 sticky bit ({mode:04o})."
            ),
            (true, false) => format!(
                "Its mode lets everybody write here ({mode:04o}), and the declaration does not \
                 name it."
            ),
            (false, false) => format!(
                "Its mode lets everybody write here and remove what others put here (no sticky \
                 bit, {mode:04o}), and the declaration does not name it."
            ),
        };
        let is_open = |then: &State| {
            let sticky = then.meta.mode & 0o1000 != 0;
            then.given(WRITE).everybody && !(sticky && named)
        };
        findings.push(as_far_as(facts, &state, why, is_open));
    }
    let verdict = whole(Verdict::of(findings));
    match system {
        Some(_) => verdict,
        None => verdict.noting("Without a declaration only the sticky bit was looked at."),
    }
}

/// Where programs, libraries and settings are.
const SYSTEM: &[&str] = &[
    "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/usr", "/etc", "/boot", "/efi", "/opt",
];
/// Where people and services keep what is theirs.
const THEIRS: &[&str] = &[
    "/home",
    "/root",
    "/tmp",
    "/var",
    "/srv",
    "/run",
    "/mnt",
    "/media",
    "/data",
    "/lost+found",
];

/// Whether something is where the system keeps its own.
pub(crate) fn is_the_systems_own(tree: &crate::tree::Tree, path: &[u8]) -> bool {
    path == b"/" || tree.is_in(path, SYSTEM)
}

/// When root starts something. The first of them says the most.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Time<'a> {
    AtBoot,
    /// Where the conditions in this file are met.
    AtBootIf(&'a [u8]),
    /// When this happens.
    When(&'static str),
    NotKnown,
}

impl Time<'_> {
    /// Behind "Root starts it": of the file `path`.
    fn text(self, path: &[u8]) -> String {
        match self {
            Time::AtBoot => " at boot".to_string(),
            Time::AtBootIf(file) if file == path => {
                " at boot if the conditions in it are met".to_string()
            }
            Time::AtBootIf(file) => {
                format!(" at boot if the conditions in `{}` are met", shown(file))
            }
            Time::When(what) => format!(" when {what}"),
            Time::NotKnown => String::new(),
        }
    }
}

/// Whether a unit asks for something before it starts: `ConditionPathExists=`
/// and its like, `systemd.unit(5)`. Without that it is passed over.
pub(super) fn has_conditions(unit: &Unit) -> bool {
    const ABOUT: &[&str] = &[
        "ACPower",
        "Architecture",
        "CPUFeature",
        "CPUPressure",
        "CPUs",
        "Capability",
        "ControlGroupController",
        "Credential",
        "DirectoryNotEmpty",
        "Environment",
        "FileIsExecutable",
        "FileNotEmpty",
        "Firmware",
        "FirstBoot",
        "Group",
        "Host",
        "IOPressure",
        "KernelCommandLine",
        "KernelModuleLoaded",
        "KernelVersion",
        "Memory",
        "MemoryPressure",
        "NeedsUpdate",
        "OSRelease",
        "PathExists",
        "PathExistsGlob",
        "PathIsDirectory",
        "PathIsEncrypted",
        "PathIsMountPoint",
        "PathIsReadWrite",
        "PathIsSocket",
        "PathIsSymbolicLink",
        "Security",
        "User",
        "Version",
        "Virtualization",
    ];
    let has = |kind: &str| {
        let mut keys = ABOUT.iter().map(|about| format!("{kind}{about}"));
        keys.any(|key| !unit.all("Unit", &key).is_empty())
    };
    has("Condition") || has("Assert")
}

/// When root starts each thing it starts, and what follows each file that says
/// so.
struct Times<'a> {
    facts: &'a Facts<'a>,
    /// The units that ask for something first, by each of their files.
    conditional: HashSet<&'a [u8]>,
    of: HashMap<Vec<u8>, Time<'a>>,
}

impl<'a> Times<'a> {
    fn of(facts: &'a Facts<'a>) -> Times<'a> {
        let units = facts.startup.units.found.values();
        let conditional = units.filter(|unit| has_conditions(unit));
        let mut times = Times {
            facts,
            conditional: conditional.flat_map(Unit::files).collect(),
            of: HashMap::new(),
        };
        let units = facts.startup.units.found.values();
        let begins_in = units.map(|unit| (&unit.path[..], unit.started_in()));
        let begins_in: HashMap<&[u8], Vec<u8>> = begins_in.collect();
        // What an interpreter is given to run stands among its words, seen from
        // where it is started.
        let by_root = facts.startup.by_root.iter();
        let names: HashSet<&[u8]> = by_root.map(|path| name(path)).collect();
        let given = |one: &Started| -> Vec<Vec<u8>> {
            let from = one.went.as_ref().or(begins_in.get(&one.by[..]));
            let words = one.words.iter().filter(|word| names.contains(name(word)));
            let paths = words.filter_map(|word| whole(word, from.map(Vec::as_slice)));
            paths
                .filter_map(|path| facts.tree.resolve(&path).ok())
                .collect()
        };
        let mut places: HashMap<&[u8], Option<Vec<u8>>> = HashMap::new();
        for one in facts.startup.started.iter().filter(|one| one.as_root) {
            let time = times.when(one);
            let by = places.entry(&one.by);
            let by = by.or_insert_with(|| facts.tree.resolve(&one.by).ok());
            for path in by.iter().chain(&one.program).chain(&given(one)) {
                times.is_at(path, time);
            }
        }
        if let Some(path) = &facts.startup.first.runs {
            times.is_at(path, Time::AtBoot);
        }
        for unit in facts.startup.units.found.values() {
            let time = times.of_unit(unit);
            for pattern in unit.files_of_settings() {
                for path in facts.tree.glob(&pattern, &mut Vec::new()) {
                    let path = facts.tree.resolve(&path).unwrap_or(path);
                    times.is_at(&path, time);
                }
            }
        }
        times
    }

    fn when(&self, one: &'a Started) -> Time<'a> {
        match one.when.text() {
            Some(what) => Time::When(what),
            None if one.only.is_some() || self.conditional.contains(&one.by[..]) => {
                Time::AtBootIf(&one.by)
            }
            None => Time::AtBoot,
        }
    }

    fn of_unit(&self, unit: &'a Unit) -> Time<'a> {
        match unit.when.text() {
            Some(what) => Time::When(what),
            None if self.conditional.contains(&unit.path[..]) => Time::AtBootIf(&unit.path),
            None => Time::AtBoot,
        }
    }

    /// Something is started at this time, too.
    fn is_at(&mut self, path: &[u8], time: Time<'a>) {
        match self.of.get_mut(path) {
            Some(known) => *known = time.min(*known),
            None => _ = self.of.insert(path.to_vec(), time),
        }
    }

    fn at(&self, path: &[u8]) -> Time<'a> {
        self.of.get(path).copied().unwrap_or(Time::NotKnown)
    }

    /// What root starts, with the programs that read the scripts among it: the
    /// kernel starts the one in the first line, and that can be a script too.
    fn started(&mut self) -> BTreeSet<Vec<u8>> {
        let facts = self.facts;
        let scripts = facts.contents.programs.iter();
        let scripts: HashMap<&[u8], &[u8]> = scripts
            .filter_map(|(index, content)| match content {
                Content::Script(first) => Some((&facts.walk.entries[*index].path[..], &first[..])),
                _ => None,
            })
            .collect();
        // `env` looks where its service says, when that says something.
        let units = facts.startup.units.found.values();
        let paths = units.filter_map(|unit| {
            let all = unit.all("Service", "Environment").into_iter();
            let all = all.flat_map(words);
            let mut path = all.filter_map(|word| word.strip_prefix(b"PATH=").map(<[u8]>::to_vec));
            Some((&unit.path[..], path.next_back()?))
        });
        let paths: HashMap<&[u8], Vec<u8>> = paths.collect();
        let mut found = facts.startup.by_root.clone();
        let mut ahead: Vec<(Vec<u8>, Option<&[u8]>)> =
            found.iter().map(|path| (path.clone(), None)).collect();
        let started = facts.startup.started.iter().filter(|one| one.as_root);
        ahead.extend(started.filter_map(|one| {
            let path = paths.get(&one.by[..])?;
            Some((one.program.clone()?, Some(&path[..])))
        }));
        let mut seen: HashSet<(Vec<u8>, Option<&[u8]>)> = ahead.iter().cloned().collect();
        while let Some((script, path)) = ahead.pop() {
            let Some(first) = scripts.get(&script[..]) else {
                continue;
            };
            let first = FirstLine::read(first);
            let by_env = first.by_env.and_then(|called| match path {
                _ if called.starts_with(b"/") => facts.tree.resolve(called).ok(),
                Some(path) => path.split(|b| *b == b':').find_map(|directory| {
                    let (real, meta) = facts.tree.stat(&join(directory, called))?;
                    (directory.starts_with(b"/") && meta.starts()).then_some(real)
                }),
                None => command(facts.tree, called),
            });
            let reader = Some(first.interpreter).filter(|reader| reader.starts_with(b"/"));
            let reader = reader.and_then(|reader| facts.tree.resolve(reader).ok());
            let time = self.at(&script);
            for program in reader.into_iter().chain(by_env) {
                self.is_at(&program, time);
                found.insert(program.clone());
                let next = (program, path);
                if seen.insert(next.clone()) {
                    ahead.push(next);
                }
            }
        }
        found
    }
}

/// Who reads what lies at a place, and passes over a file there that is not
/// root's, or that others than its owner can write to: by the sources of these
/// programs.
const PASS_OVER: &[(&[&str], &[&str], &str)] = &[
    (
        &[
            "/etc/crontab",
            "/etc/cron.d",
            "/etc/crontabs",
            "/var/spool/cron",
        ],
        &["cron", "crond"],
        "cron",
    ),
    (
        &["/etc/logrotate.conf", "/etc/logrotate.d"],
        &["logrotate"],
        "logrotate",
    ),
    (
        &[
            "/etc/NetworkManager/dispatcher.d",
            "/usr/lib/NetworkManager/dispatcher.d",
        ],
        &["NetworkManager"],
        "NetworkManager",
    ),
    (
        &["/etc/networkd-dispatcher", "/usr/lib/networkd-dispatcher"],
        &["networkd-dispatcher"],
        "networkd-dispatcher",
    ),
];

/// Who passes over this file because of whose it is, or because of who else can
/// write to it.
fn passed_over(facts: &Facts, state: &State) -> Option<&'static str> {
    let (is_others, is_open) = (state.meta.uid != 0, state.meta.mode & 0o022 != 0);
    let one = PASS_OVER.iter().find(|(places, programs, _)| {
        let mut programs = programs.iter();
        let its = programs.find_map(|program| command(facts.tree, program.as_bytes()));
        // BusyBox's cron looks at the owner, and not at the mode.
        let by_mode = !its
            .as_deref()
            .map(name)
            .unwrap_or_default()
            .starts_with(b"busybox");
        its.is_some() && (is_others || by_mode && is_open) && facts.tree.is_in(state.path, places)
    });
    one.map(|(_, _, reader)| *reader)
        .filter(|_| state.meta.is_file())
}

/// Directories of a system that are an account's own: they are called like it,
/// and it keeps there what it needs. `/etc/munge/munge.key` has to be munge's.
fn is_its_own(facts: &Facts, path: &[u8], uid: u32) -> bool {
    let places = ["/etc", "/opt", "/usr/local", "/usr/lib", "/usr/share"];
    let path = &facts.tree.called(path)[..];
    let place = places.iter().find(|place| within(path, place.as_bytes()));
    let Some(below) = place.and_then(|place| path.get(place.len() + 1..)) else {
        return false;
    };
    let first = below.split(|b| *b == b'/').next().unwrap_or_default();
    let names = facts.accounts.names_of(uid);
    // Until its version 122 polkit gave its own account the rules it reads.
    let of_polkit = below.starts_with(b"polkit-1/rules.d") && names.contains(&"polkitd");
    of_polkit || names.iter().any(|name| name.as_bytes() == first)
}

/// Without a finding, and why that is no defect:
/// * what is in a home, in `/var`, `/srv` and the like: it is somebody's by
///   right, unless root starts it at boot;
/// * a link: whoever has its directory decides about it, and that is asked;
/// * what everybody can change: another rule says it already.
pub(crate) fn owned_by_root(facts: &Facts) -> Verdict {
    let programs: HashSet<usize> = facts
        .contents
        .programs
        .iter()
        .filter(|(_, content)| !matches!(content, Content::Damaged(_)))
        .map(|(index, _)| *index)
        .collect();
    let system = SYSTEM;
    #[cfg(test)]
    let system = &facts.tree.given.shortened(system)[..];
    // What root starts at boot is the system's, wherever it is, and so is what
    // decides on that.
    let mut times = Times::of(facts);
    let (started, decides) = (&times.started(), &facts.startup.decides);
    let does = |path: &[u8]| {
        let time = times.at(path).text(path);
        match decides.get(path) {
            _ if started.contains(path) => Some(format!("Root starts it{time}")),
            Some(Decides::Says) => Some(format!("It says what root starts{time}")),
            Some(Decides::Sets) => Some(format!(
                "Root starts a service with the settings in it{time}"
            )),
            None => None,
        }
    };
    let low = Some(Severity::Low);
    // The same few directories, for thousands of files: by which one, and by
    // whom, the way there is shut.
    type Stops<'a> = HashMap<(&'a [u8], u32), Option<&'a [u8]>>;
    let stops: RefCell<Stops> = RefCell::default();
    let above_what_is_led_to = above_what_is_led_to(facts, system);
    let wrong = judged(facts, |state| {
        // Who owns a link does not matter: its directory's owner decides.
        let (uid, directory) = (state.meta.uid, state.meta.is_directory());
        if uid == 0 || !(state.meta.is_file() || directory) {
            return None;
        }
        let at_boot = does(state.path);
        let program = state.index.is_some_and(|index| programs.contains(&index));
        let of_the_system = facts.tree.is_in(state.path, system)
            || state.path == b"/"
            || (program && !facts.tree.is_in(state.path, THEIRS));
        let led = above_what_is_led_to.get(state.path);
        let led = led.filter(|_| directory && at_boot.is_none() && !of_the_system);
        if at_boot.is_none() && !of_the_system && led.is_none() {
            return None;
        }
        let owner = facts.accounts.call_user(uid);
        if let Some(reader) = passed_over(facts, state) {
            let why = format!(
                "It belongs to {owner}, so {reader} passes over it: nothing that stands in it is \
                 started."
            );
            return Some((why, low));
        }
        let begin = match &at_boot {
            Some(does) => format!("{does}, and it"),
            None => "It".to_string(),
        };
        let above = split(state.path).0;
        let stop = || {
            let mut stops = stops.borrow_mut();
            let known = stops.entry((above, uid));
            *known.or_insert_with(|| facts.stops(Person::Number(uid), state.path))
        };
        if let Some(stop) = (!state.reachable).then(stop).flatten() {
            let why = format!(
                "{begin} belongs to {owner}, which does not get into `{}`: nobody changes anything \
                 by that now.",
                shown(stop)
            );
            return Some((why, low));
        }
        let can = match (led, directory) {
            (Some(where_to), _) => &where_to[..],
            (_, true) => "put anything in the place of what is in it",
            (_, false) => "put anything in it",
        };
        let but = not_written_to(facts, state.path);
        let own = at_boot.is_none() && is_its_own(facts, state.path, uid);
        let why = format!("{begin} {}.", facts.belongs_to(uid, can));
        let more = match own {
            true => " This place is called like that account, and is its own.",
            false => "",
        };
        let severity = low.filter(|_| but.is_some() || own);
        Some((format!("{why}{more}{}", but.unwrap_or_default()), severity))
    });
    let mut trees = Trees::default();
    for (state, (why, severity)) in wrong {
        trees.add(&state, (state.meta.uid, 0), why, severity);
    }
    let mut findings = trees.findings();
    let mut unsure = Vec::new();
    let others = decides.keys().filter(|path| !started.contains(*path));
    for path in started.iter().chain(others) {
        let does = does(path).unwrap_or_default();
        let low = low.filter(|_| facts.made_once(path).is_some());
        let mut found = Others::Nobody;
        for state in facts.states_at(path) {
            // That it is somebody else's, or open to everybody, is said already.
            if state.meta.uid != 0 || (state.meta.is_file() && state.meta.mode & 0o002 != 0) {
                continue;
            }
            found = match facts.others_can_write(&state) {
                Others::Nobody => continue,
                // He would have to get there first.
                Others::These(who) if facts.stops(who.person, path).is_some() => {
                    found = Others::Nobody;
                    continue;
                }
                other => other,
            };
            if let Others::These(who) = &found {
                let can = who.can("put anything in it");
                let (why, severity) = match passed_over(facts, &state) {
                    Some(reader) => (
                        format!(
                            "{}, so {reader} passes over it: nothing that stands in it is started.",
                            capital(&can)
                        ),
                        Some(Severity::Low),
                    ),
                    None => (format!("{does}, and {can}."), low),
                };
                let mut one = finding(state.place(shown(path)), state.since(why));
                one.severity = severity;
                findings.push(one);
                break;
            }
        }
        if found == Others::Nobody && facts.tree.entry(path).is_ok_and(|meta| meta.uid == 0) {
            found = facts.others_can_replace(path);
            if let Others::These(who) = &found {
                let can = who.can("put something else in its place");
                let mut one = finding(shown(path), format!("{does}, and {can}."));
                one.severity = low;
                findings.push(one);
            }
        }
        if let Others::CannotTell(why) = found {
            tell(&mut unsure, why);
        }
    }
    let verdict = Verdict::of(findings).without(&unsure);
    let verdict = from_the_start(facts, read_whole(facts, verdict));
    let mut verdict = verdict.without(&facts.startup.unseen);
    let mut entries = facts.walk.entries.iter();
    if !entries.any(|entry| facts.tree.is_in(&entry.path, SYSTEM)) {
        verdict = verdict.in_part(&format!(
            "none of the system's directories is on the disk: {}",
            listed(SYSTEM, SYSTEM.len())
        ));
    }
    if !facts.startup.unknown() {
        return verdict;
    }
    // Nothing is started that others can change where they can change nothing.
    let first = shown(facts.startup.first.path.as_deref().unwrap_or_default());
    match somebody_elses(facts) {
        Some(path) => verdict.in_part(&format!(
            "what `{first}` starts is not known here, and others than root can change files it \
             could start, such as `{}`",
            shown(&path)
        )),
        None => verdict.noting(format!(
            "What `{first}` starts is not known here; nobody but root can change a file on the \
             disk."
        )),
    }
}

/// The directories that something of the system lies below which is somewhere
/// else, and what whoever has one of them can do: what root owns there is gone when
/// he puts another one in its place.
fn above_what_is_led_to(facts: &Facts, system: &[&str]) -> HashMap<Vec<u8>, String> {
    let mut found = HashMap::new();
    for real in facts.tree.led_to_from(b"/") {
        let is_roots = facts.tree.entry(&real).is_ok_and(|meta| meta.uid == 0);
        if !is_roots || !facts.tree.is_in(&real, system) {
            continue;
        }
        let can = format!(
            "put something else in the place of `{}`, which `{}` leads to",
            shown(&real),
            shown(&facts.tree.called(&real))
        );
        let mut above = split(&real).0;
        while above.len() > 1 {
            found.entry(above.to_vec()).or_insert(can.clone());
            above = split(above).0;
        }
    }
    found
}

/// A file that somebody else than root can change, or put another one in the
/// place of. A number that no account has is nobody yet.
fn somebody_elses(facts: &Facts) -> Option<Vec<u8>> {
    let mut replaced: HashMap<Vec<u8>, bool> = HashMap::new();
    let is_somebody = |who: Others| match who {
        Others::Nobody => false,
        Others::These(who) => match who.person {
            Person::Number(uid) => facts.accounts.is_somebody(uid),
            _ => true,
        },
        Others::CannotTell(_) => true,
    };
    let found = facts.states().find(|state| {
        let directory = split(state.path).0;
        state.meta.is_file()
            && facts.made_once(state.path).is_none()
            && (is_somebody(facts.others_can_write(state))
                || *replaced
                    .entry(directory.to_vec())
                    .or_insert_with(|| is_somebody(facts.others_can_replace(state.path))))
    });
    found.map(|state| state.path.to_vec())
}

/// Findings about owners. A directory stands for everything below it that has
/// the same owner: somebody's tree copied into a system is one mistake.
#[derive(Default)]
struct Trees<'a> {
    found: Vec<Tree>,
    /// The directories that stand for others: number in `found`, and owner.
    open: Vec<(&'a [u8], usize, (u32, u32))>,
    /// What makes them so, for those that are not so on the disk.
    by: Option<&'a str>,
}

struct Tree {
    place: String,
    why: String,
    severity: Option<Severity>,
    /// How many are below it that it stands for, and the first of them.
    below: usize,
    first: Vec<String>,
}

impl<'a> Trees<'a> {
    fn add(
        &mut self,
        state: &State<'a>,
        owner: (u32, u32),
        why: String,
        severity: Option<Severity>,
    ) {
        // Two lists are two mistakes, also about the same files.
        if self.by != state.by {
            self.open.clear();
            self.by = state.by;
        }
        // The walk goes from a directory into what is below it.
        while let Some((directory, ..)) = self.open.last() {
            if within(state.path, directory) {
                break;
            }
            self.open.pop();
        }
        if let Some((directory, above, its)) = self.open.last() {
            if *its == owner {
                let above = &mut self.found[*above];
                above.below += 1;
                if above.first.len() < NAMED {
                    let below = state.path[directory.len()..].iter();
                    let below: Vec<u8> = below.skip_while(|b| **b == b'/').copied().collect();
                    above.first.push(shown(&below));
                }
                return;
            }
        }
        if state.meta.is_directory() {
            self.open.push((state.path, self.found.len(), owner));
        }
        self.found.push(Tree {
            place: state.place(shown(state.path)),
            why: state.since(why),
            severity,
            below: 0,
            first: Vec::new(),
        });
    }

    fn findings(self) -> Vec<Finding> {
        let one = |tree: Tree| {
            let more = match tree.below {
                0 => String::new(),
                1 => format!(" So does one entry below it: {}.", first_of(&tree.first, 1)),
                many => format!(
                    " So do {many} entries below it: {}.",
                    first_of(&tree.first, many)
                ),
            };
            Finding {
                below: tree.below as u64,
                severity: tree.severity,
                ..finding(tree.place, format!("{}{more}", tree.why))
            }
        };
        self.found.into_iter().map(one).collect()
    }
}

/// So many names stand for all that one finding is about.
pub(crate) const NAMED: usize = 3;

/// `a`, `b` and 12 more: the first names of `count`.
pub(crate) fn first_of(names: &[String], count: usize) -> String {
    let more = count - names.len().min(count);
    match more {
        0 => listed(names, NAMED),
        _ => {
            let names: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
            format!("{} and {more} more", names.join(", "))
        }
    }
}

/// The numbers systemd gives out itself, where it is the first program: to homes
/// that come and go, to services and to who asks for a password while they run,
/// to containers, and to files that come from another system. `UIDS-GIDS.md` in
/// its sources.
const OF_SYSTEMD: &[std::ops::RangeInclusive<u32>] = &[
    60_001..=60_513,
    60_578..=60_705,
    61_184..=65_519,
    524_288..=1_879_048_191,
    2_147_352_576..=2_147_418_111,
];

/// What containers keep outside of their own files is data of this system, and so
/// is what lies beside their files: its numbers are held against the accounts
/// here.
fn is_data_of_a_container(facts: &Facts, path: &[u8]) -> bool {
    const VOLUMES: [&[u8]; 2] = [
        b"/var/lib/docker/volumes",
        b"/var/lib/containers/storage/volumes",
    ];
    let path = &facts.tree.called(path)[..];
    VOLUMES.iter().any(|place| within(path, place)) || split(path).0 == b"/var/lib/docker"
}

/// Without a finding, and why that is no defect:
/// * number 0: the kernel knows it without a name;
/// * a number systemd gives out itself, where that is the first program;
/// * a number of an account that is made at the next start;
/// * one of those that somebody may use besides his own: what his containers
///   leave behind is his;
/// * what is another system's inside of this one: that has accounts of its own,
///   and the note says so.
pub(crate) fn owners_exist(facts: &Facts) -> Verdict {
    let (accounts, groups) = match (&facts.accounts.accounts, &facts.accounts.groups) {
        (Found::There(accounts), Found::There(groups)) => (accounts, groups),
        (Found::Unread(why), _) | (_, Found::Unread(why)) => {
            return Verdict::not_answered(why);
        }
        (Found::Absent, _) => {
            return Verdict::not_answered("there is no `/etc/passwd`, so nobody knows the owners");
        }
        (_, Found::Absent) => {
            return Verdict::not_answered("there is no `/etc/group`, so nobody knows the groups");
        }
    };
    let (later_users, later_groups) = &facts.accounts.made_later;
    let mut uids: HashSet<u32> = accounts.iter().map(|account| account.uid).collect();
    let mut gids: HashSet<u32> = groups.iter().map(|group| group.gid).collect();
    // The kernel itself knows number 0.
    uids.extend(later_users.iter().chain([&0]));
    gids.extend(later_groups.iter().chain([&0]));
    let systemd = facts.startup.first.is_called(b"systemd");
    let handed_out =
        |number: &u32| systemd && OF_SYSTEMD.iter().any(|range| range.contains(number));
    let lent = |number: &u32| facts.accounts.lent_to(*number).is_some();
    let user = |number: &u32| uids.contains(number) || handed_out(number) || lent(number);
    let group = |number: &u32| {
        let lent = facts.accounts.group_is_lent(*number);
        gids.contains(number) || handed_out(number) || lent
    };
    let mut inside = Inside::default();
    let wrong = judged(facts, |state| {
        let (uid, gid) = (state.meta.uid, state.meta.gid);
        let unknown = match (user(&uid), group(&gid)) {
            (true, true) => {
                let list = state.list.as_ref()?;
                // Whoever gets the number later gets what the list gives him.
                let unknown = match (
                    list.users().find(|number| !user(number)),
                    list.groups().find(|number| !group(number)),
                ) {
                    (Some(number), _) => format!("number {number}, and no account"),
                    (_, Some(number)) => format!("the group number {number}, and no group"),
                    _ => return None,
                };
                format!("Its access list names {unknown} has that number.")
            }
            (false, true) => format!("It belongs to number {uid}, and no account has that number."),
            (true, false) => format!("Its group is number {gid}, and no group has that number."),
            (false, false) => format!(
                "It belongs to number {uid} and to group {gid}, and there is neither such an \
                 account nor such a group."
            ),
        };
        Some(unknown)
    });
    let mut trees = Trees::default();
    for (state, why) in wrong {
        if is_data_of_a_container(facts, state.path) || !inside.has(facts, state.path) {
            trees.add(&state, (state.meta.uid, state.meta.gid), why, None);
        }
    }
    let mut findings = trees.findings();
    let verdict_of = |findings| lists_whole(facts, Verdict::of(findings), |_| true);
    // Then such a number can be somebody's whom this disk does not know.
    let strangers = &facts.accounts.strangers;
    let verdict = if strangers.is_empty() || findings.is_empty() {
        verdict_of(findings)
    } else {
        let places = findings.drain(..).map(|one| one.what);
        let places: Vec<String> = places.collect();
        verdict_of(findings).without(strangers).noting(format!(
            "Of a number that no account or group on this disk has: {}.",
            listed(&places, 3)
        ))
    };
    verdict.noting(inside.note(
        "such entry lies",
        "such entries lie",
        " in systems inside of this one, which have accounts of their own, and left out",
    ))
}

/// Without a finding, and why that is no defect:
/// * the character device 0:0: it stands for no device, containers mark with it
///   what was deleted;
/// * what is below `/dev`: the kernel makes it anew at every start;
/// * what leads to no disk and to no memory in the `/dev` of a system inside of
///   this one: there it belongs, and the note counts it.
pub(crate) fn device_files(facts: &Facts) -> Verdict {
    let devices = judged(facts, |state| match state.meta.kind {
        Kind::Character => Some(("character", numbers(state.meta.stands_for))),
        Kind::Block => Some(("block", numbers(state.meta.stands_for))),
        _ => None,
    });
    let mut findings = Vec::new();
    let mut inside = Inside::default();
    for (state, (kind, (major, minor))) in devices {
        // The mark of a file that was deleted in a layer above, as containers
        // keep them: it stands for no device.
        if kind == "character" && (major, minor) == (0, 0) {
            continue;
        }
        // Every system has these, and services that are shut into a directory
        // are given some of them: whoever opens one gets nothing of the system.
        let is_harmless =
            kind == "character" && matches!((major, minor), (1, 3 | 5 | 7..=9) | (5, 0..=2));
        let mut on_the_way = split(state.path).0.split(|b| *b == b'/');
        let is_in_place = is_harmless && on_the_way.any(|part| part == b"dev");
        if is_in_place && inside.has(facts, state.path) {
            continue;
        }
        let known = match (kind, major, minor) {
            ("character", 1, 1 | 2) => " (the memory)",
            ("character", 1, 3) => " (null)",
            ("character", 1, 5) => " (zero)",
            ("character", 1, 7) => " (full)",
            ("character", 1, 8) => " (random)",
            ("character", 1, 9) => " (urandom)",
            ("character", 5, 0) => " (tty)",
            ("character", 5, 1) => " (console)",
            ("character", 5, 2) => " (ptmx)",
            ("block", 7, _) => " (a loop device)",
            ("block", 8 | 179 | 252..=254 | 259, _) => " (a disk)",
            _ => "",
        };
        // Somebody put it there for nothing, and it works as soon as it is
        // somewhere else.
        let refused = facts.mounts.over(state.path);
        let refused = refused.filter(|mount| mount.forbids("dev")).map(|mount| {
            let at = shown(&mount.at);
            format!(" The system mounts `{at}` with `nodev`, so it cannot be opened there.")
        });
        let harmless = match is_harmless {
            true => " It leads to no disk and to no memory.",
            false => "",
        };
        let why = format!(
            "It is the {kind} device {major}:{minor}{known}, outside of `/dev`.{harmless}{}",
            refused.as_deref().unwrap_or_default()
        );
        let mut one = finding(state.place(shown(state.path)), state.since(why));
        one.severity = (is_harmless || refused.is_some()).then_some(Severity::Low);
        findings.push(one);
    }
    from_the_start(facts, seen_whole(facts, Verdict::of(findings))).noting(inside.note(
        "device file is",
        "device files are",
        " in the `/dev` of systems inside of this one, and left out",
    ))
}

/// The two halves of a device's number, as Linux puts them together.
fn numbers(device: u64) -> (u64, u64) {
    let major = ((device >> 8) & 0xfff) | ((device >> 32) & !0xfff);
    let minor = (device & 0xff) | ((device >> 12) & 0xffff_ff00);
    (major, minor)
}

/// Without a finding, and why that is no defect:
/// * what is declared as a secret;
/// * a certificate or a public key: it is there to be given away;
/// * an empty file, an empty history, a machine number that is still to be
///   made: nothing is in it;
/// * a compressed file or a picture: not searched, and the note says how many.
pub(crate) fn secrets(facts: &Facts) -> Verdict {
    let declared: HashSet<Vec<u8>> = facts
        .look
        .system
        .into_iter()
        .flat_map(|system| &system.secrets)
        .map(|path| {
            let path = meant(path);
            facts.tree.placed(&path).unwrap_or(path)
        })
        .collect();
    let mut findings: Vec<Finding> = Vec::new();
    let mut unread = Vec::new();
    // One that the first start takes away is only there until then.
    let until_then = |one: &mut Finding, path: &[u8]| {
        let Some(by) = taken_away(&facts.startup.started, path) else {
            return;
        };
        let only = by.only.as_ref().map(|only| format!(", but {only}"));
        one.why.push_str(&format!(
            " When the system starts, `{}` takes it away{}: what is said here is so until then.",
            shown(&by.by),
            only.unwrap_or_default()
        ));
        if by.only.is_none() {
            one.severity = Some(Severity::Low);
        }
    };
    let programs = facts.contents.programs.iter();
    let compiled = programs.filter(|(_, content)| matches!(content, Content::Elf(_)));
    let compiled: HashSet<usize> = compiled.map(|(index, _)| *index).collect();
    // What Python made of a text with a key has that key as well: one finding.
    let with_a_key = facts.contents.keys.iter();
    let with_a_key = with_a_key.map(|(index, _)| &facts.walk.entries[*index].path);
    let with_a_key: BTreeSet<&Vec<u8>> = with_a_key
        .filter(|path| !declared.contains(*path))
        .collect();
    let mut made_of_it: HashMap<Vec<u8>, Vec<String>> = HashMap::new();
    for path in &with_a_key {
        let source = compiled_from(path).filter(|source| with_a_key.contains(source));
        if let Some(source) = source {
            made_of_it.entry(source).or_default().push(shown(path));
        }
    }
    for (index, kind) in &facts.contents.keys {
        let path = &facts.walk.entries[*index].path;
        let is_said = compiled_from(path).is_some_and(|source| made_of_it.contains_key(&source));
        if declared.contains(path) || is_said {
            continue;
        }
        let mut kind = kind.to_string();
        kind[..1].make_ascii_uppercase();
        // Only the sentence goes by the package database, never how grave it
        // is: whoever writes to the disk writes there too. A file that rpm only
        // keeps the name of was made on this machine, and settings are changed
        // here.
        let is_of_one = |path: &[u8]| {
            let is_made_here = facts.tree.is_in(path, &["/etc", "/var"])
                || facts.packages.names_owners() && facts.packages.rights(path).is_none();
            facts.packages.owns(path) && !is_made_here
        };
        let locked = ["behind a password", "PKCS #12", "store of Java"];
        let locked = locked.iter().any(|how| kind.contains(how));
        // What Python makes of a file of a package is the same everywhere, too.
        let source = compiled_from(path);
        let is_packaged = is_of_one(path) || source.is_some_and(|source| is_of_one(&source));
        let who = match is_packaged {
            true => {
                let managers: Vec<&str> =
                    facts.packages.read.iter().map(|(name, _)| *name).collect();
                format!(
                    "every system with this package ({}) has the same one, and whoever gets the \
                     package has it",
                    managers.join(", ")
                )
            }
            false => "whoever has a copy of the image has it".to_string(),
        };
        let who = match locked {
            true => format!("{who}, and can use it once he knows or guesses its password"),
            false => who,
        };
        let (severity, why) = if secrets::is_documentation(&facts.tree.called(path)) {
            let example = "an example for people to read: nothing uses it from there, but \
                           whoever copies it has a key that others have too";
            (Some(Severity::Low), format!("{kind}, {example}."))
        } else if is_packaged && secrets::is_for_tests(&facts.tree.called(path)) {
            let test = "by the name of its place one to try something out with";
            (Some(Severity::Low), format!("{kind}, {test}: {who}."))
        } else if compiled.contains(index) {
            // From outside nobody can tell one from the other.
            let program = "in a program, which may use it or only test itself with it";
            (Some(Severity::Medium), format!("{kind} {program}: {who}."))
        } else {
            (None, format!("{kind}: {who}."))
        };
        let mut one = finding(shown(path), why);
        one.severity = severity;
        if let Some(all) = made_of_it.get_mut(path) {
            all.sort_unstable();
            let made = listed(all, 3);
            one.why
                .push_str(&format!(" So has what was made of it: {made}."));
        }
        until_then(&mut one, path);
        findings.push(one);
    }
    let mut add = |path: &[u8], why: String| {
        if !declared.contains(path) {
            let mut one = finding(shown(path), why);
            until_then(&mut one, path);
            findings.push(one);
        }
    };
    for (path, why, is_one) in secrets::IDENTITIES {
        let Ok(place) = facts.tree.place(path.as_bytes()) else {
            continue;
        };
        // A link to the other one is not a second copy.
        if !facts.tree.entry(&place).is_ok_and(|meta| meta.is_file()) {
            continue;
        }
        let says = facts.tree.says(&place, 64 * 1024, &mut unread);
        if says.is_some_and(|says| is_one(&says)) {
            add(&place, why.to_string());
        }
    }
    for entry in &facts.walk.entries {
        if is_history(&entry.path, &entry.meta) {
            add(
                &entry.path,
                "What somebody typed is kept in it: often names, addresses and passwords."
                    .to_string(),
            );
        }
    }
    let contents = &facts.contents;
    unread.extend(contents.not_searched.iter().cloned());
    let mut verdict = read_whole(facts, Verdict::of(findings).without(&unread));
    if !contents.packed.is_empty() {
        verdict = verdict.noting(format!(
            "{} not searched for keys: compressed, or a picture.",
            counted(contents.packed.len(), "file was", "files were")
        ));
    }
    if !contents.archives.is_empty() {
        verdict = verdict.noting(format!(
            "What is compressed or encrypted inside of a file was not searched either: {} \
             something in it that looks so, such as an archive, an initial memory disk or the \
             image of a file system, and in others it may not show.",
            counted(contents.archives.len(), "file has", "files have")
        ));
    }
    verdict.noting("Passwords and tokens that stand in files were not looked for.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_are_named() {
        let value = |permitted: u32, version: u32| {
            let mut bytes = ((version << 24) | 1).to_le_bytes().to_vec();
            bytes.extend(permitted.to_le_bytes());
            bytes.resize(if version >= 2 { 20 } else { 12 }, 0);
            bytes
        };
        let names = |value: &[u8]| capabilities(value).unwrap().0;
        assert_eq!(names(&value(1 << 13, 2)), "cap_net_raw");
        assert_eq!(
            names(&value((1 << 7) | (1 << 6), 1)),
            "cap_setgid, cap_setuid"
        );
        assert_eq!(capabilities(&value(0, 2)), None);
        assert_eq!(capabilities(&[1, 2]), None);
        let mut all = value(u32::MAX, 2);
        all[12..16].copy_from_slice(&0x1ffu32.to_le_bytes());
        assert_eq!(names(&all), "all of root's rights");
        // The third version says whose root it is.
        let mut contained = value(1 << 13, 3);
        contained.extend(100_000u32.to_le_bytes());
        assert_eq!(capabilities(&contained).unwrap().1, Some(100_000));
    }

    #[test]
    fn a_devices_number_falls_into_two() {
        use crate::facts::tmpfiles::device;

        assert_eq!(numbers(0x0103), (1, 3));
        assert_eq!(numbers(0x0800), (8, 0));
        // Many disks have more than 255 parts.
        assert_eq!(numbers(0xfff1_03ff), (259, 0xf_ffff));
        for (major, minor) in [(1, 3), (259, 0xf_ffff), (0xf_ffff, 0x123)] {
            let number = device(format!("{major}:{minor}").as_bytes());
            assert_eq!(numbers(number), (major, minor));
            #[cfg(target_os = "linux")]
            assert_eq!(number, libc::makedev(major as u32, minor as u32));
        }
    }
}
