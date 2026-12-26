//! Whether the system that runs is the one that is on the disk as it stands.
//!
//! The first program can be a script that goes on in another root, and a word
//! on the kernel's line can make the initial memory disk put one together that
//! is not here. Then nothing that was looked at says how the system is.

use std::collections::BTreeSet;

use super::{Init, Reader, Started, Startup};
use crate::facts::kernel_line::Word;
use crate::facts::mounts::BootMount;
use crate::facts::startup::is_wrapped;
use crate::facts::startup::shell::{whole, Variables};
use crate::text::shown;
use crate::tree::{name, tell};

/// Words that belong to systemd and to the initial memory disks of dracut, by
/// how they begin.
const DECIDE: &[&str] = &["systemd.", "mount.", "usr", "rd."];

/// Those among them that leave the files and what is started as they are, or
/// that are followed elsewhere here. One that ends with a dot stands for all
/// that begin like it. From `kernel-command-line(7)`, `systemd(1)`,
/// `systemd-fstab-generator(8)`, `systemd-veritysetup-generator(8)` and
/// `dracut.cmdline(7)`, with `_` for `-`.
const KNOWN: &[&str] = &[
    // ---- What is started: told.rs, credentials.rs, libraries.rs.
    "systemd.unit",
    "systemd.run",
    "systemd.wants",
    "systemd.mask",
    "systemd.debug_shell",
    "systemd.default_debug_tty",
    "systemd.condition_first_boot",
    "systemd.getty_auto",
    "systemd.set_credential",
    "systemd.set_credential_binary",
    "systemd.import_credentials",
    "systemd.setenv",
    "systemd.early_core_pattern",
    // ---- What is mounted: mounts.rs.
    "mount.usr",
    "mount.usrfstype",
    "mount.usrflags",
    "usr",
    "usrfstype",
    "usrflags",
    "usrhash",
    "systemd.mount_extra",
    "systemd.swap_extra",
    "systemd.swap",
    "rd.systemd.mount_extra",
    "rd.systemd.swap_extra",
    "systemd.verity",
    "systemd.verity_root_data",
    "systemd.verity_root_hash",
    "systemd.verity_root_options",
    "systemd.verity_usr_data",
    "systemd.verity_usr_hash",
    "systemd.verity_usr_options",
    "systemd.allow_userspace_verity",
    "systemd.gpt_auto",
    "systemd.image_policy",
    // ---- How systemd goes about it.
    "systemd.battery_check",
    "systemd.clock_usec",
    "systemd.condition_needs_update",
    "systemd.confirm_spawn",
    "systemd.cpu_affinity",
    "systemd.crash_action",
    "systemd.crash_chvt",
    "systemd.crash_reboot",
    "systemd.crash_shell",
    "systemd.default_device_timeout_sec",
    "systemd.default_standard_error",
    "systemd.default_standard_output",
    "systemd.default_timeout_start_sec",
    "systemd.dump_core",
    "systemd.firstboot",
    "systemd.hostname",
    "systemd.journald.",
    "systemd.legacy_systemd_cgroup_controller",
    "systemd.log_color",
    "systemd.log_level",
    "systemd.log_location",
    "systemd.log_ratelimit_kmsg",
    "systemd.log_target",
    "systemd.log_tid",
    "systemd.log_time",
    "systemd.machine_id",
    "systemd.random_seed",
    "systemd.reload_limit_burst",
    "systemd.reload_limit_interval_sec",
    "systemd.restore_state",
    "systemd.run_failure_action",
    "systemd.run_success_action",
    "systemd.service_watchdogs",
    "systemd.show_status",
    "systemd.status_unit_format",
    "systemd.tpm2_allow_clear",
    "systemd.tpm2_measured_os",
    "systemd.tpm2_software_fallback",
    "systemd.tpm2_wait",
    "systemd.tty.",
    "systemd.unified_cgroup_hierarchy",
    "systemd.watchdog_device",
    "systemd.watchdog_pre_sec",
    "systemd.watchdog_pretimeout_governor",
    "systemd.watchdog_sec",
    // ---- What finds the root, and no other one than `root=` says.
    "rd.auto",
    "rd.bootif",
    "rd.cmdline",
    "rd.dasd",
    "rd.dm",
    "rd.dm.",
    "rd.driver.",
    "rd.fcoe",
    "rd.fstab",
    "rd.hostonly",
    "rd.iscsi.",
    "rd.luks",
    "rd.luks.",
    "rd.lvm",
    "rd.lvm.",
    "rd.md",
    "rd.md.",
    "rd.modules_load",
    "rd.multipath",
    "rd.neednet",
    "rd.net.",
    "rd.nfs.",
    "rd.nonvmf",
    "rd.nvmf.",
    "rd.peerdns",
    "rd.retry",
    "rd.route",
    "rd.skipfsck",
    "rd.systemd.gpt_auto",
    "rd.systemd.image_policy",
    "rd.systemd.verity",
    "rd.timeout",
    "rd.veritytab",
    "rd.zfcp",
    "rd.zfcp.",
    "rd.znet",
    "rd.znet_ifname",
    // ---- What the initial memory disk says, and what it does when it fails.
    "rd.break",
    "rd.debug",
    "rd.earlykdump",
    "rd.emergency",
    "rd.fips.",
    "rd.info",
    "rd.kdumploglvl",
    "rd.locale.",
    "rd.memdebug",
    "rd.noresume",
    "rd.plymouth",
    "rd.rescue",
    "rd.shell",
    "rd.systemd.debug_shell",
    "rd.systemd.log_level",
    "rd.systemd.log_target",
    "rd.systemd.show_status",
    "rd.systemd.unit",
    "rd.udev.",
    "rd.vconsole.",
    "rd.zipl",
];

/// Words that make the initial memory disk put together another root.
const ANOTHER: &[(&str, &str)] = &[
    ("rd.live.", IMAGE),
    ("rd.writable.fsimg", IMAGE),
    ("rd.overlay", LAID_OVER),
    ("rd.overlayfs", LAID_OVER),
    ("overlayroot", LAID_OVER),
    (
        "ostree",
        "makes one of the systems that lie side by side below `/ostree` the root",
    ),
];
const IMAGE: &str = "makes an image the root, with something in memory over it";
const LAID_OVER: &str = "lays something else over the root before the first program";

/// Why the system is another one once the kernel was told this word.
fn why(word: &str, has_systemd: bool) -> Option<String> {
    let (key, value) = word.split_once('=').unwrap_or((word, ""));
    let key = key.replace('-', "_");
    let is = |known: &&str| key == *known || (known.ends_with('.') && key.starts_with(*known));
    if let Some((_, what)) = ANOTHER.iter().find(|(known, _)| is(known)) {
        // With memory over it that is empty at first it is the same.
        let same = key == "overlayroot" && (value.starts_with("tmpfs") || value == "disabled");
        return (!same).then(|| what.to_string());
    }
    match key.as_str() {
        // Which script of the initial memory disk looks for the root; dracut
        // has a device there.
        "boot" if value != "local" && !value.contains(['/', '=']) => {
            return Some("makes a script of its own put the root together".to_string());
        }
        "systemd.volatile" if has_systemd => {
            return matches!(value, "" | "1" | "yes" | "y" | "true" | "t" | "on").then(|| {
                "makes the system start with empty directories in the place of all but `/usr`"
                    .to_string()
            });
        }
        _ => {}
    }
    let of_systemd = key.starts_with("systemd.");
    let decides = DECIDE.iter().any(|begin| key.starts_with(begin));
    let unknown = decides && !KNOWN.iter().any(is) && (has_systemd || !of_systemd);
    unknown.then(|| "and nothing here knows what that changes".to_string())
}

/// Where a system goes on that hands over to another root while it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoesOn {
    /// The file that says so.
    pub by: String,
    /// The directory that becomes the root, when that is written there.
    pub at: Option<String>,
    /// What is mounted at it before.
    pub mount: Option<BootMount>,
    /// All of it as a sentence.
    pub says: String,
}

/// The options of these programs that have a word behind them.
const VALUED: &[&str] = &["-c", "-d", "-u", "-G", "--userspec", "--groups"];

/// The directory a command makes the root of all that comes, when it is one
/// that does: `None` in it when only the running system knows which.
fn new_root(words: &[Vec<u8>], went: Option<&[u8]>) -> Option<Option<String>> {
    let programs = [&b"chroot"[..], b"switch_root", b"pivot_root", b"run-init"];
    let called = |word: &Vec<u8>| programs.contains(&name(word));
    let own = match words.iter().position(called) {
        Some(own) => own,
        // `systemctl switch-root /new`
        None => words.iter().position(|word| word == b"switch-root")?,
    };
    let mut rest = words[own + 1..].iter();
    let mut plain = Vec::new();
    while let Some(word) = rest.next() {
        if VALUED.iter().any(|option| option.as_bytes() == word) {
            rest.next();
        } else if !word.starts_with(b"-") {
            plain.push(word);
        }
    }
    if name(&words[own]) == b"chroot" {
        // Many a script does something small in another root, and goes on here.
        let starts = [&b"init"[..], b"systemd", b"linuxrc"];
        let a_system = plain
            .get(1)
            .is_some_and(|word| starts.contains(&name(word)));
        if !a_system && !words[..own].iter().any(|word| word == b"exec") {
            return None;
        }
    }
    let at = plain
        .first()
        .filter(|word| !word.contains(&b'$') && !word.contains(&b'`'));
    // `cd /new; exec chroot . /sbin/init`
    Some(at.and_then(|at| whole(at, went)).map(|at| shown(&at)))
}

/// `kexec -e` starts the kernel that was loaded before, and `kexec -f x` one at
/// once: `kexec(8)`. What `-p` loads is only for a kernel that has crashed.
fn starts_a_kernel(words: &[Vec<u8>]) -> bool {
    let Some(own) = words.iter().position(|word| !is_wrapped(word)) else {
        return false;
    };
    let has = |letter: u8, long: &str| {
        words[own + 1..].iter().any(|word| {
            let of_letters = word.starts_with(b"-") && !word.starts_with(b"--");
            word == long.as_bytes() || (of_letters && word.contains(&letter))
        })
    };
    name(&words[own]) == b"kexec"
        && (has(b'e', "--exec") || (has(b'f', "--force") && !has(b'p', "--load-panic")))
}

/// The words that a kernel is told with `--append=` or `--command-line=`.
fn told_with_kexec(words: &[Vec<u8>]) -> Vec<u8> {
    let options = ["--append=", "--command-line="].map(str::as_bytes);
    let mut told = Vec::new();
    for word in words {
        for option in options {
            if let Some(value) = word.strip_prefix(option) {
                told.extend_from_slice(value);
                told.push(b' ');
            }
        }
    }
    told
}

impl Reader<'_> {
    /// What of the kernel's line makes another system of it, and what the
    /// settings of `overlayroot` say where that is in the initial memory disk:
    /// the kernel's line wins.
    pub(super) fn told_of_another_root(&mut self) {
        let has_systemd = matches!(self.found.first.init, None | Some(Init::Systemd));
        self.laid_over_by_its_settings();
        for word in self.found.kernel_line.words() {
            let Word { text, by, .. } = &word;
            if let Some(why) = why(text, has_systemd).filter(|_| !word.handed_on) {
                let says = format!(
                    "`{by}` tells the kernel `{}`, {why}",
                    shown(text.as_bytes())
                );
                tell(&mut self.found.another, says);
            }
        }
    }
}

impl Reader<'_> {
    fn laid_over_by_its_settings(&mut self) {
        const SCRIPT: &[u8] = b"/usr/share/initramfs-tools/scripts/init-bottom/overlayroot";
        const SETTINGS: &[u8] = b"/etc/overlayroot.conf";
        let is_told = |word: &Word| word.text.starts_with("overlayroot=") && word.sure;
        if self.tree.stat(SCRIPT).is_none() || self.found.kernel_line.words().iter().any(is_told) {
            return;
        }
        let Some(text) = self.says(SETTINGS) else {
            return;
        };
        let mut known = Variables::new();
        self.commands_in(SETTINGS, &text, &mut known);
        let value = |name: &[u8]| {
            known
                .get(name)
                .map(|value| shown(value))
                .unwrap_or_default()
        };
        let (own, of_a_disk) = (value(b"overlayroot"), value(b"overlayroot_cfgdisk"));
        let is_on = |value: &str| !value.is_empty() && value != "disabled";
        if let Some(why) = why(&format!("overlayroot={own}"), true).filter(|_| is_on(&own)) {
            let says = format!(
                "`{}` says `overlayroot={own}`, which {why}",
                shown(SETTINGS)
            );
            tell(&mut self.found.another, says);
        }
        if is_on(&of_a_disk) {
            let says = format!(
                "`{}` says `overlayroot_cfgdisk={of_a_disk}`: what is laid over the root before \
                 the first program stands on another disk",
                shown(SETTINGS)
            );
            tell(&mut self.found.another, says);
        }
    }
}

impl Startup {
    /// Whether a script starts another kernel on the way up: then what runs is
    /// what that one is told. One that is given this system's own root again
    /// starts the same.
    pub(super) fn starts_a_kernel(&mut self) {
        let here = |one: &&Started| {
            one.when.on_the_way_up() && one.as_root && one.root.is_empty() && one.function.is_none()
        };
        let Some(one) = self
            .started
            .iter()
            .filter(here)
            .find(|one| starts_a_kernel(&one.words))
        else {
            return;
        };
        let all = self.started.iter().filter(|other| other.by == one.by);
        let told: Vec<u8> = all
            .flat_map(|other| told_with_kexec(&other.words))
            .collect();
        let has = |option: &str| {
            let mut words = self.started.iter().flat_map(|one| &one.words);
            words.any(|word| word == option.as_bytes())
        };
        let own: Vec<String> = self
            .kernel_line
            .words()
            .into_iter()
            .map(|word| word.text)
            .collect();
        let mut roots = told.split(u8::is_ascii_whitespace);
        let root = roots.find(|word| word.starts_with(b"root=")).map(shown);
        let is_the_same = match &root {
            Some(root) => own.contains(root),
            None => has("--reuse-cmdline"),
        };
        let says = format!(
            "`{}` starts a kernel by itself (`{}`)",
            shown(&one.by),
            shown(&one.line())
        );
        match is_the_same {
            true => tell(&mut self.elsewhere, format!("{says} with this root again")),
            false => tell(
                &mut self.another,
                format!("{says}: what runs then is not what was looked at"),
            ),
        }
    }

    /// Why nobody can say what the first program does before it starts others.
    pub fn first_is_unknown(&self) -> Option<String> {
        let first = shown(self.first.path.as_deref().unwrap_or_default());
        self.unknown.then(|| {
            format!(
                "the first program is `{first}`, which is not known here: what it does before it \
                 starts others stands nowhere on the disk"
            )
        })
    }

    /// Whether this system hands over to another root on the way up. What
    /// OpenWrt does so is a part of how it starts, and known here.
    pub fn goes_on(&self, mounts: &[BootMount]) -> Option<GoesOn> {
        if self.first.init == Some(Init::Procd) {
            return None;
        }
        let own = self.becomes();
        let on_the_way = self.started.iter().filter(|one| one.when.on_the_way_up());
        let here = on_the_way.filter(|one| one.as_root && one.root.is_empty());
        let new = |one: &'_ Started| new_root(&one.words, one.went.as_deref());
        let mut all = here.filter_map(|one| Some((one, new(one)?)));
        // A `chroot` is only one process, and only the first one is the system.
        let (one, at) = all.find(|(one, _)| {
            let chroot = one.words.iter().any(|word| name(word) == b"chroot");
            !chroot || (self.first.init.is_none() && own.contains(&one.by[..]))
        })?;
        let mount = at.as_deref().and_then(|at| {
            let mut there = mounts.iter().filter(|mount| mount.at == at);
            there.next_back().cloned()
        });
        let by = shown(&one.by);
        let into = match (&at, &mount) {
            (Some(at), Some(mount)) => {
                format!("in `{at}`, where it has mounted `{}`", mount.source)
            }
            (Some(at), None) => format!("in `{at}`"),
            (None, _) => "in a directory that only the running system knows".to_string(),
        };
        let says = format!(
            "`{by}` starts the system {into} and leaves this root behind (`{}`): what runs is not \
             what was looked at",
            shown(&one.words.join(&b' '))
        );
        Some(GoesOn {
            by,
            at,
            mount,
            says,
        })
    }

    /// The files the first program itself comes to: its script, those it reads
    /// in and those it becomes. All others are started by it.
    fn becomes(&self) -> BTreeSet<&[u8]> {
        let first = [&self.first.runs, &self.first.told_by]
            .into_iter()
            .flatten();
        let mut files: BTreeSet<&[u8]> = first.map(Vec::as_slice).collect();
        for one in self.started.iter() {
            let next = match one.words.first().map(Vec::as_slice) {
                Some(b"." | b"source") => one.words.get(1),
                Some(b"exec") => one.program.as_ref(),
                _ => None,
            };
            if let Some(next) = next.filter(|_| files.contains(&one.by[..])) {
                files.insert(next);
            }
        }
        files
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_that_makes_another_system_is_told_from_the_others() {
        for word in [
            "systemd.unheard_of=1",
            "systemd.unheard-of",
            "mount.other=x",
            "usrother=x",
            "rd.unheard_of",
            "rd.live.image",
            "rd.live.dir=/x",
            "ostree=/ostree/boot.1/a/b/0",
            "overlayroot=device:dev=/dev/sdb1",
            "boot=live",
            "systemd.volatile=yes",
            "systemd.volatile",
        ] {
            assert!(why(word, true).is_some(), "{word}");
        }
        // As the systems people use have them, and what is followed elsewhere.
        for line in [
            "root=UUID=1 ro console=tty0 console=ttyS0,115200n8 earlyprintk=ttyS0 consoleblank=0",
            "ro crashkernel=1G-4G:192M,4G-64G:256M,64G-:512M resume=/dev/mapper/rhel-swap \
             rd.lvm.lv=rhel/root rd.lvm.lv=rhel/swap rhgb quiet",
            "rd.luks.uuid=luks-1 rd.luks.options=discard rd.luks=0 rd.md=0 rd.md.uuid=1:2 rd.dm=0 \
             net.ifnames=0 biosdevname=0 no_timer_check nofail fips=1 boot=UUID=1",
            "root=/dev/sda2 splash=silent mitigations=auto quiet security=selinux selinux=1 \
             enforcing=1 systemd.show_status=1 rd.timeout=60 rd.retry=45 rd.shell=0 \
             rd.emergency=poweroff ignition.platform.id=qemu rd.multipath=0 plymouth.enable=0",
            "rw rootwait rootfstype=ext4 fsck.repair=yes fsck.mode=auto cgroup_enable=memory \
             systemd.machine_id=0123456789abcdef systemd.unified_cgroup_hierarchy=0",
            "mount.usr=UUID=1 mount.usrflags=ro usrhash=00 roothash=00 systemd.verity=yes \
             systemd.volatile=no systemd.volatile=state systemd.volatile=overlay",
            "systemd.mount-extra=/a:/b systemd.swap-extra=/c rd.systemd.unit=x.target rd.break",
            "overlayroot=tmpfs boot=local rd.driver.blacklist=nouveau rd.neednet=1 usbcore.x=1",
            "systemd.journald.forward_to_console=1 systemd.tty.term.console=vt220 rd.udev.debug",
        ] {
            for word in line.split_whitespace() {
                assert_eq!(why(word, true), None, "{word}");
            }
        }
        // Nobody reads these where systemd is not.
        assert_eq!(why("systemd.unheard_of=1", false), None);
        assert_eq!(why("systemd.volatile=yes", false), None);
        assert!(why("rd.unheard_of", false).is_some());
    }

    #[test]
    fn a_kernel_that_is_started_is_told_from_one_that_is_only_loaded() {
        for (line, wanted) in [
            ("kexec -e", true),
            ("exec /sbin/kexec --exec", true),
            ("kexec -f /boot/x --append=root=/dev/b", true),
            ("kexec -l /boot/x --append=root=/dev/b", false),
            ("kexec -p /boot/x -s", false),
            ("kexec -fp /boot/x", false),
            ("echo kexec -e", false),
        ] {
            let words: Vec<Vec<u8>> = line.split(' ').map(|word| word.into()).collect();
            assert_eq!(starts_a_kernel(&words), wanted, "{line}");
        }
    }

    #[test]
    fn a_command_that_changes_the_root_says_where_to() {
        let of = |line: &str| {
            let words: Vec<Vec<u8>> = line.split(' ').map(|word| word.into()).collect();
            new_root(&words, None)
        };
        let at = |path: &str| Some(Some(path.to_string()));
        for (line, wanted) in [
            ("exec chroot /new /sbin/init", at("/new")),
            (
                "chroot /new /lib/systemd/systemd --log-level=info",
                at("/new"),
            ),
            (
                "exec switch_root -c /dev/console /new /sbin/init",
                at("/new"),
            ),
            ("exec busybox switch_root /new /init", at("/new")),
            ("pivot_root /new /new/old", at("/new")),
            (
                "exec run-init -c /dev/console /root /sbin/init 5",
                at("/root"),
            ),
            ("systemctl --no-block switch-root /new", at("/new")),
            ("exec chroot $to /sbin/init", Some(None)),
            ("exec chroot . /sbin/init", Some(None)),
            ("chroot /srv/jail /bin/tool", None),
            ("chroot /srv/jail /bin/sh -c x", None),
            ("exec /sbin/init", None),
            ("switch /new", None),
        ] {
            assert_eq!(of(line), wanted, "{line}");
        }
    }
}
