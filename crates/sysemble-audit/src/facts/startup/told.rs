//! What the words on the kernel's line change about what is started.
//!
//! systemd reads the line itself, and three of its generators do:
//! `kernel-command-line(7)`, `systemd-run-generator(8)`,
//! `systemd-debug-generator(8)` and `systemd-getty-generator(8)`, here as they
//! are in systemd 255.

use super::first::First;
use super::systemd::{is_a_unit, with_kind, written, Units};
use super::{Happens, How, Reader, DOWN};
use crate::facts::kernel_line::{KernelLines, Word};
use crate::text::shown;
use crate::tree::tell;

/// What systemd starts as when one of these words stands alone on the line.
const LEVELS: &[(&[&str], &str)] = &[
    (&["emergency", "-b"], "emergency.target"),
    (&["rescue", "single", "-s", "s", "S", "1"], "rescue.target"),
    (&["2", "3", "4"], "multi-user.target"),
    (&["5"], "graphical.target"),
];

/// Values that systemd itself or udev makes units and rules of. Those for
/// services are looked at where these ask for them.
const WRITTEN: &[&str] = &[
    "systemd.extra-unit.",
    "systemd.unit-dropin.",
    "udev.conf.",
    "udev.rules.",
];

const NO: &[&str] = &["0", "no", "n", "false", "f", "off"];

/// What a word asks for.
enum Does {
    Target(String),
    /// Only this command is started, and nothing else.
    Run(String),
    Wants(String),
    Masks(String),
    /// It says that this start is the first one.
    FirstStart,
    /// The kernel's own messages go there, and somebody can log in there.
    Console(String),
    NoConsole,
    /// It is not followed here, and what it does instead.
    Other(&'static str),
}

impl Does {
    fn of(word: &str) -> Option<Does> {
        let (key, value) = match word.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => (word, None),
        };
        if value.is_none() {
            let level = LEVELS.iter().find(|(words, _)| words.contains(&word));
            if let Some((_, target)) = level {
                return Some(Does::Target(target.to_string()));
            }
        }
        let on = !value.is_some_and(|value| NO.contains(&value));
        let text = || value.unwrap_or_default().to_string();
        // The two signs are the same one here.
        Some(match key.replace('-', "_").as_str() {
            "systemd.unit" if is_a_unit(text().as_bytes()) => Does::Target(text()),
            "systemd.run" if value.is_some() => Does::Run(text()),
            "systemd.wants" if value.is_some() => Does::Wants(text()),
            "systemd.mask" if value.is_some() => Does::Masks(text()),
            "systemd.debug_shell" if on => Does::Wants("debug-shell.service".to_string()),
            "systemd.condition_first_boot" if on => Does::FirstStart,
            "systemd.getty_auto" if !on => Does::NoConsole,
            "console" => {
                // `ttyS0,115200`; `tty0` is the screen, which has its own.
                let tty = text().split(',').next().unwrap_or_default().to_string();
                let screen = tty.strip_prefix("tty").is_some_and(|rest| {
                    rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_digit())
                });
                if screen || tty.is_empty() || tty == "null" || tty.contains('/') {
                    return None;
                }
                Does::Console(tty)
            }
            "systemd.set_credential" | "systemd.set_credential_binary" => {
                let known = WRITTEN.iter().any(|name| text().starts_with(name));
                return known.then_some(Does::Other(
                    "gives systemd a text to make a unit or a rule of, which was not read",
                ));
            }
            _ => return None,
        })
    }

    /// Whether more may be started by it than is without it.
    fn adds(&self) -> bool {
        !matches!(self, Does::Masks(_) | Does::NoConsole | Does::Console(_))
    }

    /// The generator that reads this word; for the others it is systemd itself.
    fn read_by(&self) -> Option<&'static str> {
        match self {
            Does::Run(_) => Some("systemd-run-generator"),
            Does::Wants(_) | Does::Masks(_) => Some("systemd-debug-generator"),
            Does::Console(_) | Does::NoConsole => Some("systemd-getty-generator"),
            _ => None,
        }
    }
}

/// Words that make the initial memory disk stop, or start something else there:
/// of dracut, of initramfs-tools and of the kernel.
fn is_before_the_system(word: &str) -> bool {
    let key = word.split_once('=').map_or(word, |(key, _)| key);
    ["rd.break", "break", "rdinit"].contains(&key)
}

/// Whether a script asks which words the kernel is told, and knows none of them:
/// what it does then it does not do on this system. `fips=1` can also be asked
/// for by a setting of the running kernel.
pub(crate) fn waits_for_a_word(script: &[u8], lines: &KernelLines) -> bool {
    let has = |text: &[u8]| script.windows(text.len()).any(|window| window == text);
    let fips = has(b"fips_enabled");
    if !fips && !has(b"/proc/cmdline") {
        return false;
    }
    // Words every line has, which nobody waits for.
    const COMMON: &[&str] = &[
        "root",
        "rootflags",
        "rootfstype",
        "ro",
        "rw",
        "quiet",
        "splash",
        "console",
        "initrd",
    ];
    let part = |b: &u8| b.is_ascii_alphanumeric() || b"._-".contains(b);
    let known: Vec<&[u8]> = script
        .split(|b| !part(b))
        .filter(|w| !w.is_empty())
        .collect();
    !lines.words().iter().any(|word| {
        let key = word.text.split('=').next().unwrap_or_default();
        let asked = known.contains(&key.as_bytes()) || (fips && word.text == "fips=1");
        asked && !COMMON.contains(&key)
    })
}

impl Reader<'_> {
    /// The words the kernel is told, when that is known.
    pub(super) fn words_for_sure(&self) -> Option<Vec<String>> {
        let lines = &self.found.kernel_line;
        let words = lines.words();
        let known = lines.nothing_is_known().is_none() && words.iter().all(|word| word.sure);
        known.then(|| words.into_iter().map(|word| word.text).collect())
    }

    /// `init=/bin/sh -- -c 'x'`: what stands behind the two dashes is for the
    /// first program.
    pub(super) fn told_to_a_shell(&mut self, first: &First) {
        let words = self.found.kernel_line.words();
        let own = words.iter().filter(|word| word.handed_on);
        let own: Vec<Vec<u8>> = own.map(|word| word.text.clone().into_bytes()).collect();
        if let (Some(by), Some(path), false) = (&first.told_by, &first.path, own.is_empty()) {
            let words = [vec![path.clone()], own].concat();
            self.words(by, words, 0, How::root());
        }
    }

    /// What happens before this disk has its turn.
    pub(super) fn told_before(&mut self) {
        for (file, by) in self.found.kernel_line.memory_disks() {
            let says = format!(
                "`{by}` gives the kernel the initial memory disk `{file}`: what is started in \
                 there before the first program was not looked at"
            );
            tell(&mut self.found.elsewhere, says);
        }
        for word in self.found.kernel_line.words() {
            if is_before_the_system(&word.text) {
                let says = format!(
                    "`{}` tells the kernel `{}`: something else is started in the initial memory \
                     disk before the first program, and that disk was not looked at.",
                    word.by,
                    shown(word.text.as_bytes())
                );
                tell(&mut self.found.before, says);
            }
        }
    }

    fn has_generator(&self, name: &str) -> bool {
        let places = ["/etc", "/usr/local/lib", "/usr/lib", "/lib"];
        let paths = places.map(|place| format!("{place}/systemd/system-generators/{name}"));
        // The first one counts, and it may be a link to nothing.
        let first = paths.iter().find(|path| {
            let place = self.tree.place(path.as_bytes());
            place.is_ok_and(|place| self.tree.entry(&place).is_ok())
        });
        let meta = first.and_then(|path| self.tree.stat(path.as_bytes()));
        meta.is_some_and(|(_, meta)| meta.starts())
    }

    fn of_word(&mut self, word: &Word, says: &str) {
        let text = shown(word.text.as_bytes());
        let says = format!("`{}` tells the kernel `{text}`{says}", word.by);
        tell(&mut self.found.unseen, says);
    }

    /// `systemd.early_core_pattern=|/usr/bin/x`: a setting of the kernel that
    /// systemd makes before it reads the others.
    fn told_to_the_kernel(&mut self) {
        let key = ["systemd.early_core_pattern", "systemd.early-core-pattern"];
        let told = key.iter().find_map(|key| self.found.kernel_line.last(key));
        if let Some(word) = told {
            let (by, value) = (word.by.as_bytes(), word.text.as_bytes());
            self.kernel_setting(by, b"kernel/core_pattern", value, How::root());
        }
    }

    /// Asks for the units systemd starts with this line. Gives back the
    /// commands that stand on it, with the file that says so.
    pub(super) fn told_to_systemd(&mut self, units: &mut Units) -> Vec<(String, String)> {
        let (mut target, mut run): (Option<Word>, Vec<(String, String)>) = (None, Vec::new());
        let (mut consoles, mut with_consoles) = (Vec::new(), true);
        self.told_to_the_kernel();
        for word in self.found.kernel_line.words() {
            let Some(does) = Does::of(&word.text) else {
                continue;
            };
            if does.read_by().is_some_and(|name| !self.has_generator(name)) {
                continue;
            }
            if !word.sure {
                if does.adds() {
                    let says = ", and whether that entry is the one that starts is not known";
                    self.of_word(&word, says);
                }
                continue;
            }
            match does {
                Does::Target(unit) => target = Some(Word { text: unit, ..word }),
                Does::Run(command) => run.push((word.by, command)),
                Does::Wants(unit) => {
                    let unit = with_kind(unit.as_bytes());
                    self.found.units.ask(unit, Happens::default());
                }
                Does::Masks(unit) => units.mask(unit.as_bytes()),
                Does::FirstStart => units.switch_on(),
                Does::Console(tty) => consoles.push(tty),
                Does::NoConsole => with_consoles = false,
                Does::Other(what) => self.of_word(&word, &format!(", which {what}")),
            }
        }
        let getty = with_consoles && self.has_generator("systemd-getty-generator");
        if getty && consoles.is_empty() {
            // The kernel then takes the one the firmware names, if it names one.
            for tty in ["ttyS0", "ttyAMA0", "hvc0"] {
                let unit = format!("serial-getty@{tty}.service");
                let when = Happens::when("the firmware names this terminal");
                self.found.units.ask(unit.into_bytes(), when);
            }
        }
        for tty in consoles.into_iter().filter(|_| getty) {
            let unit = format!("serial-getty@{tty}.service");
            self.found.units.ask(unit.into_bytes(), Happens::default());
        }
        // In place of what is usual: a target, or the command alone.
        let command = run
            .first()
            .map(|(by, _)| (by.clone(), "kernel-command-line.service"));
        let instead = match &target {
            Some(told) => Some((told.by.clone(), told.text.as_str())),
            None => command,
        };
        if let Some((by, unit)) = instead {
            self.found.instead = Some(format!(
                "`{by}` makes systemd start `{unit}` instead of what is usual: only what comes \
                 with it was looked at."
            ));
        }
        match target {
            Some(told) => self
                .found
                .units
                .ask(told.text.into_bytes(), Happens::default()),
            None if !run.is_empty() => {}
            None => {
                self.found
                    .units
                    .ask(units.first_target(), Happens::default());
                self.an_update_that_waits();
            }
        }
        for target in [
            "poweroff",
            "reboot",
            "halt",
            "kexec",
            "soft-reboot",
            "exit",
            "shutdown",
            "final",
            "sleep",
            "suspend",
            "hibernate",
            "hybrid-sleep",
            "suspend-then-hibernate",
        ] {
            let when = Happens::when(DOWN);
            self.found
                .units
                .ask(format!("{target}.target").into_bytes(), when);
        }
        run
    }

    /// With this link the next start is there to bring something up to date;
    /// the one after it is as usual.
    fn an_update_that_waits(&mut self) {
        let there = |link: &&[u8]| self.tree.link(link).is_some() || self.tree.entry(link).is_ok();
        if [&b"/system-update"[..], b"/etc/system-update"]
            .iter()
            .any(there)
        {
            let target = b"system-update.target".to_vec();
            self.found.units.ask(target, Happens::default());
        }
    }

    /// The service that is made of the commands on the line.
    pub(super) fn run_from_the_line(&mut self, units: &Units, run: &[(String, String)]) {
        let Some((by, _)) = run.first() else {
            return;
        };
        let mut text = "[Service]\nType=oneshot\n".to_string();
        for (_, command) in run {
            // A percent sign means nothing on the line.
            text.push_str(&format!("ExecStart={}\n", command.replace('%', "%%")));
        }
        let unit = written(
            b"kernel-command-line.service",
            by.as_bytes(),
            text.as_bytes(),
        );
        self.found
            .units
            .ask(b"sysinit.target".to_vec(), Happens::default());
        self.unit(units, &unit, None, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_that_change_what_is_started() {
        let of = |word: &str| match Does::of(word) {
            Some(Does::Target(unit)) => format!("target {unit}"),
            Some(Does::Run(command)) => format!("run {command}"),
            Some(Does::Wants(unit)) => format!("wants {unit}"),
            Some(Does::Masks(unit)) => format!("masks {unit}"),
            Some(Does::Console(tty)) => format!("console {tty}"),
            Some(Does::NoConsole) => "no console".to_string(),
            Some(Does::FirstStart) => "first".to_string(),
            Some(Does::Other(_)) => "other".to_string(),
            None => String::new(),
        };
        for (word, wanted) in [
            ("single", "target rescue.target"),
            ("-b", "target emergency.target"),
            ("3", "target multi-user.target"),
            ("single=x", ""),
            ("systemd.unit=a.target", "target a.target"),
            ("systemd.unit=a", ""),
            ("rd.systemd.unit=a.target", ""),
            ("systemd.run=/bin/a b", "run /bin/a b"),
            ("systemd.wants=a", "wants a"),
            ("systemd.mask=a.service", "masks a.service"),
            ("systemd.debug-shell", "wants debug-shell.service"),
            ("systemd.debug_shell=ttyS1", "wants debug-shell.service"),
            ("systemd.debug_shell=no", ""),
            ("systemd.condition-first-boot=1", "first"),
            ("console=ttyS0,115200n8", "console ttyS0"),
            ("console=hvc0", "console hvc0"),
            ("console=tty0", ""),
            ("console=null", ""),
            ("systemd.getty_auto=no", "no console"),
            // Another root, or something mounted: these are looked at elsewhere.
            ("systemd.volatile=yes", ""),
            (
                "systemd.set_credential_binary=systemd.extra-unit.x.service:W1VuaXRd",
                "other",
            ),
            ("systemd.set_credential=tmpfiles.extra:f /x", ""),
            ("systemd.set_credential=passwd.hashed-password.root:x", ""),
            ("quiet", ""),
        ] {
            assert_eq!(of(word), wanted, "{word}");
        }
    }
}
