//! The kernel on the disk, and its modules.

use std::collections::BTreeMap;

use super::{finding, Verdict};
use crate::catalogue::Severity;
use crate::facts::kernel::{Modules, NO_KERNEL};
use crate::facts::mounts::upwards;
use crate::facts::Facts;
use crate::text::{counted, listed, shown};
use crate::tree::{join, name, split};

/// The modules in one directory that say for which kernel they are: how many,
/// and those for another one than their directory.
#[derive(Default)]
struct Asked<'a> {
    all: usize,
    others: Vec<(&'a [u8], &'a str)>,
}

/// Whether a kernel is the one for the case that nothing else starts, with the
/// initial memory disk that has its modules: it is made once, and those on the
/// disk go with the first few updates (`51-dracut-rescue.install`).
fn is_a_rescue(facts: &Facts, path: &[u8]) -> bool {
    let (directory, called) = split(path);
    let Some(number) = called.strip_prefix(b"vmlinuz-0-rescue-") else {
        return false;
    };
    let disk = [&b"initramfs-0-rescue-"[..], number, b".img"].concat();
    facts.tree.stat(&join(directory, &disk)).is_some()
}

/// Whether a boot loader starts this like a kernel and it is none of Linux: the
/// test of the memory begins like one for x86, and has no version where each of
/// Linux says its own.
fn is_no_linux(facts: &Facts, path: &[u8]) -> bool {
    let called = name(path).to_ascii_lowercase();
    if called.windows(7).any(|part| part == b"memtest") {
        return true;
    }
    let mut head = [0; 0x210];
    let read = facts
        .tree
        .open(path)
        .and_then(|file| file.read_at(&mut head, 0));
    read.is_ok_and(|length| length == head.len())
        && head[0x202..0x206] == *b"HdrS"
        && head[0x20e..] == [0, 0]
}

/// What a rule about the kernel says of a system that has none.
pub(super) fn without_a_kernel(facts: &Facts, more: &str) -> Verdict {
    match facts.kernels.no_kernels.first() {
        Some(says) => Verdict::not_answered(says),
        None => Verdict::not_applicable(format!("{NO_KERNEL}{more}")),
    }
}

/// Without a finding, and why that is no defect:
/// * a kernel without modules, when its configuration names none or is not
///   there, and no modules are on the disk: it does without, and the note names
///   it;
/// * one that was built to take no modules;
/// * the one for the case that nothing else starts: its modules are in its own
///   initial memory disk, and the note names it;
/// * a compressed module: it does not say what it is for, and the note counts
///   them.
pub(crate) fn has_its_modules(facts: &Facts) -> Verdict {
    let kernels = &facts.kernels;
    let modules = &kernels.modules;
    if kernels.kernels.is_empty() {
        let more = " There are modules: their kernel comes from elsewhere.";
        return without_a_kernel(facts, if modules.is_empty() { "" } else { more });
    }
    let mut findings = Vec::new();
    // By what they are packed with, where that is not read here.
    let mut unknown: BTreeMap<Option<&str>, Vec<String>> = BTreeMap::new();
    let mut alone = Vec::new();
    let (mut rescue, mut no_linux) = (Vec::new(), Vec::new());
    let versions: Vec<String> = modules.iter().map(|one| one.version.clone()).collect();
    for kernel in &kernels.kernels {
        let what = shown(&kernel.path);
        let version = match &kernel.version {
            Some(version) if !kernel.by_the_modules => version,
            _ => {
                match is_no_linux(facts, &kernel.path) {
                    true => no_linux.push(what),
                    false => unknown.entry(kernel.packed_with).or_default().push(what),
                }
                continue;
            }
        };
        if versions.contains(version) {
            continue;
        }
        if is_a_rescue(facts, &kernel.path) {
            rescue.push(what);
            continue;
        }
        let mut configs = kernels.configs.iter();
        let config = configs.find(|config| config.version.as_ref() == Some(version));
        if config.is_some_and(|config| config.is_off("CONFIG_MODULES")) {
            continue;
        }
        // Built as modules, and nowhere to be found.
        let missing = config.map_or(0, |config| config.modules());
        if missing > 0 {
            let others = match versions.len() {
                0 => "there are none".to_string(),
                _ => format!("there are only those for {}", listed(&versions, 3)),
            };
            findings.push(finding(
                what,
                format!(
                    "It is {version}, and its configuration makes {missing} parts of it modules; \
                     {others}."
                ),
            ));
        } else if versions.is_empty() {
            alone.push(what);
        } else {
            findings.push(finding(
                what,
                format!(
                    "It is {version}, and the modules on the disk are for {}.",
                    listed(&versions, 3)
                ),
            ));
        }
    }
    // What each module says itself, by the directory it is in.
    let places: BTreeMap<&[u8], &Modules> = modules
        .iter()
        .map(|one| (&one.directory[..], one))
        .collect();
    let mut asked: BTreeMap<&[u8], Asked> = BTreeMap::new();
    for (index, version) in &facts.contents.modules {
        let path = &facts.walk.entries[*index].path;
        if let Some(one) = upwards(path).find_map(|above| places.get(above)) {
            let asked = asked.entry(&one.directory).or_default();
            asked.all += 1;
            if *version != one.version {
                asked.others.push((path, version));
            }
        }
    }
    let mut silent = 0;
    for one in modules {
        let Asked { all, others } = asked.remove(&one.directory[..]).unwrap_or_default();
        silent += one.names.len().saturating_sub(all);
        if let Some((module, version)) = others.first() {
            // Then the kernel holds the sums of what each uses against its own, and
            // not the versions.
            let mut configs = kernels.configs.iter();
            let its = configs.find(|config| config.version.as_ref() == Some(&one.version));
            let sums = its.is_some_and(|config| config.is("CONFIG_MODVERSIONS", "y"));
            let but = match sums {
                true => {
                    " With `CONFIG_MODVERSIONS` the kernel takes one all the same where the \
                         check sums fit."
                }
                false => "",
            };
            let mut one = finding(
                shown(&one.directory),
                format!(
                    "{} of {all} modules in it {} for another kernel than {}: `{}` says itself \
                     that it is for {version}.{but}",
                    others.len(),
                    if others.len() == 1 { "is" } else { "are" },
                    one.version,
                    shown(module)
                ),
            );
            one.severity = sums.then_some(Severity::Low);
            findings.push(one);
        }
    }
    let mut verdict = Verdict::of(findings).without(&kernels.unseen);
    if modules.is_empty() {
        unknown.clear();
    }
    for (packed_with, its) in unknown {
        let why = match packed_with {
            None => "does not say which version it is".to_string(),
            Some(how) => {
                format!("is packed with {how}, and which version it is cannot be read here")
            }
        };
        verdict = verdict.in_part(&format!(
            "{} {why}, so whether the modules for {} are its own is not known; put it into its \
             name, as `vmlinuz-<version>`",
            listed(&its, 3),
            listed(&versions, 3)
        ));
    }
    if silent > 0 {
        let all: usize = modules.iter().map(|one| one.names.len()).sum();
        let silent = match all - silent {
            0 => format!("None of the {all} modules was asked for which kernel it is"),
            _ => {
                counted(silent, "module was", "modules were")
                    + " not asked for which kernel they are"
            }
        };
        verdict = verdict.noting(format!("{silent}: compressed, or without a word about it."));
    }
    if !alone.is_empty() {
        verdict = verdict.noting(format!(
            "No modules were found in `/lib/modules`; whether {} finds some elsewhere was not \
             asked.",
            listed(&alone, 3)
        ));
    }
    if !rescue.is_empty() {
        verdict = verdict.noting(format!(
            "No modules for {} are on the disk: it is for the case that nothing else starts, and \
             has an initial memory disk of its own.",
            listed(&rescue, 3)
        ));
    }
    if !no_linux.is_empty() {
        verdict = verdict.noting(format!(
            "A boot loader starts {} like a kernel, and it is none of Linux.",
            listed(&no_linux, 3)
        ));
    }
    verdict
}
