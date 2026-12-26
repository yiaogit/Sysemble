//! What starts a machine again whose kernel has stopped, whatever that kernel
//! was told to do then: a watchdog that somebody keeps, or a second kernel that
//! writes down what the first one left.

use super::startup::first::Init;
use super::startup::systemd::environment;
use super::{conf, Facts};
use crate::text::shown;
use crate::tree::{name, Found};

const FILE_MAX: u64 = 1024 * 1024;

/// By what the machine is started again, for a sentence; `None` when nothing
/// that does is known here.
pub(crate) fn by_another(facts: &Facts) -> Option<String> {
    kept_by_the_first(facts)
        .or_else(|| kept_by_a_program(facts))
        .or_else(|| by_a_second_kernel(facts))
}

/// Only while somebody tells it that all is well does a watchdog leave the
/// machine alone, and a kernel that has stopped lets nobody tell it.
fn kept_by_the_first(facts: &Facts) -> Option<String> {
    match facts.startup.first.init? {
        // By itself, wherever there is one.
        Init::Procd => Some("`procd` keeps the machine's watchdog".to_string()),
        Init::Systemd => {
            // What stands on the kernel's line comes before all files.
            const KEY: &str = "systemd.watchdog_sec=";
            let words = facts.kernel_line.words();
            let mut words = words.into_iter().filter(|word| word.sure).rev();
            let told = words.find(|word| word.text.starts_with(KEY));
            let told = told.map(|word| (word.text[KEY.len()..].to_string(), word.by));
            let of_its_own = || conf::last(facts.tree, "system.conf", "RuntimeWatchdogSec");
            let (value, file) = told.or_else(of_its_own)?;
            // `default` keeps it as well, with the time the device has by itself.
            let is_on = !matches!(&value[..], "" | "0" | "off");
            is_on.then(|| format!("`{file}` has systemd keep the watchdog: `{value}`"))
        }
        _ => None,
    }
}

fn kept_by_a_program(facts: &Facts) -> Option<String> {
    const KEEPERS: [&[u8]; 3] = [b"watchdog", b"watchdogd", b"wd_keepalive"];
    let keeps = |word: &Vec<u8>| KEEPERS.contains(&name(word));
    let mut started = facts.startup.started.iter();
    // `busybox watchdog /dev/watchdog`, and what starts either of them.
    let one = started.find(|one| one.only.is_none() && one.words.iter().take(3).any(keeps))?;
    Some(format!(
        "`{}` starts a program that keeps the machine's watchdog",
        shown(&one.by)
    ))
}

/// It has room only where the first one was told to leave it some, and comes in
/// where something loads it at the start. What it does last is to start the
/// machine again, unless its settings say otherwise.
fn by_a_second_kernel(facts: &Facts) -> Option<String> {
    let words = facts.kernel_line.words();
    let mut words = words.iter().filter(|word| word.sure);
    let room = words.find(|word| {
        let size = word.text.strip_prefix("crashkernel=");
        size.is_some_and(|size| !matches!(size, "" | "0" | "0M" | "no"))
    })?;
    let mut started = facts.startup.started.iter();
    let loads = |word: &Vec<u8>| name(word).starts_with(b"kdump");
    let one =
        started.find(|one| name(&one.by).starts_with(b"kdump") || one.words.iter().any(loads))?;
    (!is_told_otherwise(facts)).then(|| {
        format!(
            "`{}` loads a second kernel, for which `{}` leaves room",
            shown(&one.by),
            room.text
        )
    })
}

/// The settings of Debian's program for it, and of Red Hat's.
const OF_DEBIAN: &[u8] = b"/etc/default/kdump-tools";
const OF_RED_HAT: &[u8] = b"/etc/kdump.conf";

/// Whether its settings switch it off, or have it do something else at the end
/// than start the machine again.
fn is_told_otherwise(facts: &Facts) -> bool {
    let read = |path: &[u8]| {
        let bytes = facts.tree.says(path, FILE_MAX, &mut Vec::new());
        bytes.unwrap_or_default()
    };
    let is_off = environment(&read(OF_DEBIAN))
        .iter()
        .rfind(|(key, _)| key == b"USE_KDUMP")
        .is_some_and(|(_, value)| value != b"1");
    let stops = |line: &str| {
        let mut words = line.split_ascii_whitespace();
        // `default` is the older name of the second.
        let about_the_end = matches!(
            words.next(),
            Some("final_action" | "failure_action" | "default")
        );
        about_the_end && !matches!(words.next(), Some("reboot" | "dump_to_rootfs"))
    };
    let settings = read(OF_RED_HAT);
    is_off || String::from_utf8_lossy(&settings).lines().any(stops)
}

/// Debian's program for the second kernel tells the first one to stop after a
/// mistake of its own as soon as the second is loaded, unless its settings name
/// something else.
pub(crate) fn stops_after_a_mistake(facts: &Facts) -> bool {
    let Found::There(bytes) = facts.tree.read(OF_DEBIAN, FILE_MAX) else {
        return false;
    };
    let settings = environment(&bytes);
    let mut told = settings.iter().rev();
    let told = told.find(|(key, _)| key == b"KDUMP_SYSCTL");
    let says = |value: &[u8]| {
        shown(value)
            .replace(' ', "")
            .contains("kernel.panic_on_oops=1")
    };
    by_a_second_kernel(facts).is_some() && told.is_none_or(|(_, value)| says(value))
}
