//! What may be used where the system mounts something: programs with more
//! rights, device files, programs at all. Only where it does mount something:
//! on one file system for everything these options would stop the system.

use super::table::{row, verdict, Answer, Row};
use super::Verdict;
use crate::catalogue::Severity;
use crate::facts::mounts::{real_place, Mount};
use crate::facts::Facts;
use crate::text::{sentence, shown};

pub(crate) struct Place {
    pub row: Row,
    at: &'static str,
    /// `suid`, `dev`, `exec`: what is of no use there.
    forbidden: &'static [&'static str],
}

const fn place(row: Row, at: &'static str, forbidden: &'static [&'static str]) -> Place {
    Place { row, at, forbidden }
}

const ALL: &[&str] = &["dev", "suid", "exec"];
const DATA: &[&str] = &["dev", "suid"];
const RIGHTS: &[&str] = &["suid"];

#[rustfmt::skip]
pub(crate) const TABLE: &[Place] = &[
    place(row!("boot", Medium,
        "What the system mounts at /boot has no use for device files, setuid programs or programs",
        "Nothing in `/boot` is meant to be started by the running system: anything to be started from it is somebody else's.",
        [nist "CM-7(2)", nist "AC-6", cis "3.3", cra "(2)(j)"],
        ["mount_option_boot_nodev", "mount_option_boot_nosuid", "mount_option_boot_noexec"]),
        "/boot", ALL),
    place(row!("boot-efi", Low,
        "What the system mounts at /boot/efi has no use for setuid programs",
        "The file system that the firmware reads keeps no owners: a program with more rights there is a mistake or a trick.",
        [nist "AC-6", cis "3.3", cra "(2)(j)"], ["mount_option_boot_efi_nosuid"]),
        "/boot/efi", RIGHTS),
    place(row!("dev-shm", Medium,
        "What the system mounts at /dev/shm has no use for device files, setuid programs or programs",
        "Everybody can write to `/dev/shm`, so that is where somebody puts what he wants to start.",
        [nist "CM-7(2)", nist "AC-6", cis "3.3", cra "(2)(j)"],
        ["mount_option_dev_shm_nodev", "mount_option_dev_shm_nosuid", "mount_option_dev_shm_noexec"]),
        "/dev/shm", ALL),
    place(row!("home", Medium,
        "What the system mounts at /home has no use for device files or setuid programs",
        "People write what they like to their homes: a program with more rights is none they need.",
        [nist "AC-6", cis "3.3", cra "(2)(j)"], ["mount_option_home_nodev", "mount_option_home_nosuid"]),
        "/home", DATA),
    place(row!("opt", Low,
        "What the system mounts at /opt has no use for setuid programs",
        "What is added to `/opt` later can bring rights the system did not come with.",
        [nist "AC-6", cis "3.3", cra "(2)(j)"], ["mount_option_opt_nosuid"]),
        "/opt", RIGHTS),
    place(row!("srv", Medium,
        "What the system mounts at /srv has no use for setuid programs",
        "Services keep data in `/srv`, some of it from others.",
        [nist "AC-6", cis "3.3", cra "(2)(j)"], ["mount_option_srv_nosuid"]),
        "/srv", RIGHTS),
    place(row!("tmp", Medium,
        "What the system mounts at /tmp has no use for device files, setuid programs or programs",
        "Everybody can write to `/tmp`, so that is where somebody puts what he wants to start.",
        [nist "CM-7(2)", nist "AC-6", cis "3.3", cra "(2)(j)"],
        ["mount_option_tmp_nodev", "mount_option_tmp_nosuid", "mount_option_tmp_noexec"]),
        "/tmp", ALL),
    place(row!("var", Medium,
        "What the system mounts at /var has no use for device files or setuid programs",
        "Services write to `/var`, and what they write is not to give anybody more rights.",
        [nist "AC-6", cis "3.3", cra "(2)(j)"], ["mount_option_var_nodev", "mount_option_var_nosuid"]),
        "/var", DATA),
    place(row!("var-log", Medium,
        "What the system mounts at /var/log has no use for device files, setuid programs or programs",
        "Nothing in a log is to be started.",
        [nist "CM-7(2)", nist "AC-6", cis "3.3", cra "(2)(j)"],
        ["mount_option_var_log_nodev", "mount_option_var_log_nosuid", "mount_option_var_log_noexec"]),
        "/var/log", ALL),
    place(row!("var-log-audit", Medium,
        "What the system mounts at /var/log/audit has no use for device files, setuid programs or programs",
        "Nothing in a log is to be started.",
        [nist "CM-7(2)", nist "AC-6", cis "3.3", cra "(2)(j)"],
        ["mount_option_var_log_audit_nodev", "mount_option_var_log_audit_nosuid", "mount_option_var_log_audit_noexec"]),
        "/var/log/audit", ALL),
    place(row!("var-tmp", Medium,
        "What the system mounts at /var/tmp has no use for device files, setuid programs or programs",
        "Everybody can write to `/var/tmp`, and unless it lies in memory, what is put there stays when the system starts again.",
        [nist "CM-7(2)", nist "AC-6", cis "3.3", cra "(2)(j)"],
        ["mount_option_var_tmp_nodev", "mount_option_var_tmp_nosuid", "mount_option_var_tmp_noexec"]),
        "/var/tmp", ALL),
];

/// What follows for the places everybody can write to, where this is not so of
/// one of them.
const NOT_FOR_ALL: &str =
    "Not everybody can write to this place, and whoever can needs no more than a place for data.";

/// File systems that nobody can write to: they are made once, and nothing comes
/// to what is in them.
const MADE_ONCE: &[&str] = &["cramfs", "erofs", "iso9660", "romfs", "squashfs"];

/// Without a finding, and why that is no defect:
/// * a place where nothing of its own is mounted: the options of what is above
///   it cannot be asked for, for the system would not start;
/// * one of those that are made once: nobody adds a program to it, and the
///   options say nothing about those it came with;
/// * a directory that is shown in another place, where all that is asked for is
///   refused where it lies.
///
/// Without an answer: what a script mounts there, or mounts otherwise, only where
/// something is so that is not known here, when it makes a difference; and options
/// that only the running system knows.
pub(crate) fn restricted(facts: &Facts) -> Verdict {
    let nothing =
        "The system mounts nothing of its own at `/boot`, `/home`, `/tmp`, `/var` or the other \
                   places of the table, by `/etc/fstab`, a unit or a command at boot.";
    let mut open = Vec::new();
    let answers = TABLE.iter();
    let answers: Vec<(&Row, Answer)> = answers
        .map(|place| (&place.row, answer(facts, place, &mut open)))
        .collect();
    let verdict = verdict(answers, Severity::Medium, nothing);
    let verdict = open
        .iter()
        .fold(verdict, |all, why| all.noting(sentence(why)));
    verdict.without(&facts.mounts.unseen)
}

/// `open` gets the reasons why nobody can say it of a row.
fn answer(facts: &Facts, place: &Place, open: &mut Vec<String>) -> Answer {
    let real = |path: &[u8]| real_place(facts.tree, path);
    let at = real(place.at.as_bytes());
    let all = facts.mounts.each_at(facts.tree, &at);
    let Some(mount) = all.first() else {
        return Answer::NotHere;
    };
    if MADE_ONCE.contains(&&shown(&mount.kind)[..]) {
        return Answer::NotHere;
    }
    // Refused or not, whatever the start comes to. That one of them does not
    // refuse it stays true where nobody knows what a script makes of it.
    let refused = |what: &str| {
        let mut each = all.iter().map(|mount| facts.mounts.refuses(mount, what));
        let first = each.next().flatten()?;
        each.all(|other| other == Some(first) || !first && other.is_none())
            .then_some(first)
    };
    let those = |wanted: Option<bool>| -> Vec<&str> {
        let forbidden = place.forbidden.iter().copied();
        forbidden.filter(|what| refused(what) == wanted).collect()
    };
    let named = |those: &[&str]| {
        let each: Vec<String> = those.iter().map(|what| format!("`no{what}`")).collect();
        each.join(" and ")
    };
    let (missing, unsure) = (those(Some(false)), those(None));
    if !missing.is_empty() {
        let is_open = !["dev-shm", "tmp", "var-tmp"].contains(&place.row.id)
            || facts.mounts.is_for_everybody(mount);
        let only = mount.only.as_deref();
        let only = only.map(|only| format!(", and {only}")).unwrap_or_default();
        let why = format!(
            "`{}` mounts it without {}{only}. {}",
            shown(&mount.by),
            named(&missing),
            if is_open { place.row.why } else { NOT_FOR_ALL }
        );
        return Answer::fails(place.at, why);
    }
    let Some(what) = unsure.first() else {
        return Answer::Holds;
    };
    open.push(undecided(facts, place.at, &all, what, &named(&unsure)));
    Answer::CannotTell
}

/// Why nobody can say whether something is refused at a place: the first one
/// that decides it.
fn undecided(facts: &Facts, at: &str, all: &[&Mount], what: &str, those: &str) -> String {
    let answers = all.iter().map(|mount| facts.mounts.refuses(mount, what));
    let mut answers = answers.zip(all);
    let unknown = answers.clone().find(|(answer, _)| answer.is_none());
    if let Some((_, mount)) = unknown {
        let by = shown(&mount.by);
        return match mount.unknown() {
            Some(option) => format!(
                "`{by}` mounts something at `{at}` with options that are not known here \
                 (`{}`), and whether {those} counts there goes by them",
                shown(option)
            ),
            None => format!(
                "`{by}` shows `{}` at `{at}` with options of its own, and whether {those} still \
                 counts there as well goes by the program that mounts it",
                shown(&mount.source)
            ),
        };
    }
    // They differ, so one of them is mounted only where something is so.
    let first = answers.next().and_then(|(answer, _)| answer);
    let other = answers.find(|(answer, _)| *answer != first);
    let (has, mount) = match other {
        Some((answer, mount)) => (answer == Some(true), *mount),
        None => (false, all[0]),
    };
    format!(
        "whether {those} counts at `{at}` is only known once the system has started: `{}` mounts \
         it {} that, but {}",
        shown(&mount.by),
        if has { "with" } else { "without" },
        mount.only.as_deref().unwrap_or("not each time"),
    )
}
