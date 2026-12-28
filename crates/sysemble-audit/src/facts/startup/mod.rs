//! What starts by itself: the first program and everything it is told to
//! start, as far as files say so.
//!
//! [`WAYS`] is the list of all that is known here. Whoever starts something is
//! followed: a unit asks for another one, a script starts a daemon, and the
//! daemon reads a file that names a program. A file that only a certain program
//! reads counts when that program is started; where it is not,
//! [`Started::only_if`] says so.
//!
//! A first program of somebody's own is not known. Then [`Startup::unknown`]
//! says so, and nobody takes silence for an answer.

pub(crate) mod another_root;
pub(crate) mod by_a_list;
mod cloud;
mod credentials;
pub(crate) mod decides;
mod earlier;
pub(crate) mod first;
pub(crate) mod first_start;
pub(crate) mod hooks;
mod later;
mod libraries;
pub(crate) mod made;
mod network;
pub(crate) mod not_there;
mod others;
mod servers;
pub(crate) mod shell;
pub(crate) mod starts;
pub(crate) mod systemd;
mod told;
pub(crate) mod udev;
mod users;
mod yaml;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Deref;
use std::rc::Rc;
use std::sync::Arc;

use self::by_a_list::ByAList;
use self::credentials::Closed;
pub(crate) use self::credentials::Holds;
use self::decides::Decides;
pub(crate) use self::earlier::Earlier;
use self::earlier::{Done, Given};
use self::first::First;
pub(super) use self::first::Init;
use self::first_start::FirstStart;
use self::libraries::InFront;
use self::made::{What, Written};
use self::not_there::{Asked, Makes, Sets};
use self::shell::{unmarked, whole, At, Command, Goes, Joint, Variables, Words, MARK};
use self::starts::is_many_in_one;
use self::systemd::{with_kind, Conditions, Units, Walk};
pub(crate) use self::told::waits_for_a_word;
use self::yaml::Node;
use super::kernel_line::KernelLines;
use super::loader::COMMAND_PATH;
use super::start_accounts::{All, Work, OF_OPENWRT, WORK_MAX};
use crate::elf::uname_of;
use crate::look::Beside;
use crate::text::{counted, shown};
use crate::tree::{join, made_later, name, split, tell, Kind, Meta, Tree};

/// What becomes of the commands of a way to start something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    /// They are read, and the rules look at them.
    Read,
    /// They could be read and are not: the report names the file, and there is
    /// no answer because of it.
    Said,
    /// The file is a program or an image, and what these do stands on no disk:
    /// the rule's note names it, and the answer is about all the rest.
    Noted,
}

/// Every way to have something started that is known here: what it is, where it
/// is written, and what becomes of it. `rules/tests/ways.rs` tries each one.
#[rustfmt::skip]
pub const WAYS: &[(&str, &str, Known)] = &[
    // ---- systemd.
    ("a command of a unit", "every `Exec…=` line of a service, in all places of units, and the text a shell in one is given by `StandardInput=`", Known::Read),
    ("a command of a socket", "every `Exec…=` line of a socket", Known::Read),
    ("a unit another one asks for", "`Wants=`, `Requires=`, `BindsTo=`, `Upholds=`, `Sockets=`, `RequiresMountsFor=`, `WantsMountsFor=`, and the directories `.wants`, `.requires`, `.upholds`", Known::Read),
    ("a unit started when another one fails or ends", "`OnFailure=`, `OnSuccess=`", Known::Read),
    ("a unit behind a timer, a path or a socket", "`Unit=`, `Service=`, or the same name", Known::Read),
    ("a file dropped in beside a unit", "`a-b.service.d`, `a-.service.d`, `service.d`, those of a template and of every other name of the unit", Known::Read),
    ("a unit switched on by a preset at the first start", "`system-preset/*.preset`, where `/etc/machine-id` says that this start is the first", Known::Read),
    ("a unit started over the bus", "`dbus-1/system-services/*.service`: `SystemdService=`, or `Exec=` without systemd", Known::Read),
    ("a unit started by a command", "`systemctl start`, `restart`, `isolate`, and for the next start `enable`, `add-wants`, `set-default`, `update-rc.d`, `insserv`, `chkconfig`, `rc-update add`, in anything that is started", Known::Read),
    ("something switched on that is not known", "the same with a name that only the running system knows", Known::Said),
    ("a unit for a line of the fstab", "`systemd-remount-fs.service`, `systemd-fsck@.service`, `systemd-growfs@.service`, `systemd-makefs@.service`, by the fields of `/etc/fstab`", Known::Read),
    ("a program for an encrypted disk", "`/etc/crypttab`: `keyscript=`, and systemd's own for its lines and for those of `/etc/veritytab` and `/etc/integritytab`", Known::Read),
    ("a unit whose files are an image", "`RootImage=`", Known::Noted),
    ("a generator that is a script", "`system-generators/*`, `user-generators/*`", Known::Read),
    ("a generator that is a program", "`system-generators/*`, but for systemd's own", Known::Noted),
    ("a generator of the environment", "`system-environment-generators/*`, `user-environment-generators/*`", Known::Read),
    ("a hook for sleeping or shutting down", "`system-sleep/*`, `system-shutdown/*`", Known::Read),
    ("a unit for sleeping or shutting down", "what `reboot.target`, `poweroff.target`, `halt.target`, `kexec.target`, `sleep.target` and the like ask for", Known::Read),
    ("an update that waits for the next start", "`/system-update`, `/etc/system-update`: what `system-update.target` asks for", Known::Read),
    ("a unit of a user who lingers", "`/var/lib/systemd/linger`, and the units of that user", Known::Read),
    ("a unit of every user", "`/etc/systemd/user`, `/usr/lib/systemd/user`", Known::Read),
    // ---- What the kernel is told, by whichever boot loader.
    ("a word on the kernel's line", "`init=`, `systemd.run=`, `systemd.wants=`, `systemd.unit=`, `systemd.debug_shell`, `single` and the like, `console=`", Known::Read),
    ("a word of an entry that may not be the one that starts", "the same, where two boot loaders say different things", Known::Said),
    ("an initial memory disk", "the `initrd` of an entry, `initrd=` on the kernel's line, `initramfs` in `config.txt`, a section of a program for the firmware", Known::Noted),
    ("a boot loader whose settings are not read", "`refind.conf`, `lilo.conf`, `zipl.conf`, `yaboot.conf`, `elilo.conf`, `startup.nsh`, a `boot.scr` that is no plain script", Known::Said),
    // ---- Devices and the kernel.
    ("a rule of udev", "`udev/rules.d/*.rules`: `RUN`, `PROGRAM`, `IMPORT{program}`, `ENV{REMOVE_CMD}`", Known::Read),
    ("a unit a rule of udev asks for", "`udev/rules.d/*.rules`: `ENV{SYSTEMD_WANTS}`", Known::Read),
    ("a line for BusyBox's mdev", "`/etc/mdev.conf`", Known::Read),
    ("a line for loading or removing a module", "`modprobe.d/*.conf`: `install`, `remove`", Known::Read),
    ("a program the kernel is told to start", "`kernel.core_pattern`, `kernel.modprobe`, `kernel.hotplug`, `kernel.poweroff_cmd` in `sysctl.d`, or written to `/proc/sys`, `release_agent` of the control groups, and `systemd.early_core_pattern=`", Known::Read),
    ("a program the kernel starts by its name", "`/sbin/modprobe`, `/sbin/poweroff`, `/sbin/bridge-stp` and the like, where that is a script", Known::Read),
    ("a script for the initial memory disk", "`/etc/initramfs-tools/scripts/*/*`, `/etc/initramfs-tools/hooks/*`", Known::Read),
    ("an interpreter for a kind of files", "`binfmt.d/*.conf`, or written to `/proc/sys/fs/binfmt_misc/register`", Known::Read),
    ("a program that fetches a key for the kernel", "`/etc/request-key.conf`, `/etc/request-key.d/*.conf`", Known::Read),
    ("a program that mounts", "the file system's name in the fstab and in units: `fuse`, `/sbin/mount.<name>`, `/sbin/fsck.<name>`, `/sbin/mkfs.<name>`", Known::Read),
    // ---- The network.
    ("a line for an interface", "`/etc/network/interfaces` and what it reads in: `up`, `down` and the like", Known::Read),
    ("a script for an interface", "`/etc/network/if-*.d/*`, `/usr/libexec/ifupdown-ng/*`, `/sbin/ifup-local` and the like", Known::Read),
    ("a script of a dispatcher", "those of networkd-dispatcher and of NetworkManager", Known::Read),
    ("a hook of a DHCP client", "those of dhclient, dhcpcd and udhcpc", Known::Read),
    ("a script of pppd", "`/etc/ppp/ip-up` and the like", Known::Read),
    // ---- At a time, or when something happens.
    ("a line of a crontab", "`/etc/crontab`, `/etc/cron.d/*`, and the crontabs of accounts", Known::Read),
    ("a script of cron", "`/etc/cron.daily/*` and the like", Known::Read),
    ("a line of anacron", "`/etc/anacrontab`", Known::Read),
    ("a job of at", "`/var/spool/cron/atjobs`, `/var/spool/at`", Known::Read),
    ("a line of incron", "`/etc/incron.d/*`, `/var/spool/incron/*`", Known::Read),
    ("an answer of acpid", "`/etc/acpi/events/*`", Known::Read),
    ("a key of triggerhappy", "`/etc/triggerhappy/triggers.d/*.conf`", Known::Read),
    // ---- Programs that start others for a living.
    ("a service of inetd", "`/etc/inetd.conf`, `/etc/xinetd.d/*`", Known::Read),
    ("a program of a supervisor", "the settings of supervisord, monit and watchdog, and the scripts of tuned", Known::Read),
    ("a hook of an updater of images", "`/etc/rauc/system.conf`, `/etc/mender/scripts/*`, `/etc/swupdate.cfg`, `swupdate/conf.d/*`", Known::Read),
    ("a script of logrotate", "`/etc/logrotate.d/*`, between `postrotate` and `endscript`", Known::Read),
    ("a hook of the package manager", "`/etc/apt/apt.conf.d/*`: `…-Invoke`, `/etc/dpkg/dpkg.cfg.d/*`: `…-invoke`, `status-logger`, and `/etc/kernel/*.d/*`", Known::Read),
    ("a map of autofs that is a program", "`/etc/auto.master`", Known::Read),
    ("a program of the desktop", "`/etc/xdg/autostart/*.desktop`, `/etc/X11/Xsession.d/*`, and the scripts of gdm, lightdm and sddm", Known::Read),
    // ---- Servers that start a program of somebody's own.
    ("a command of the SSH server", "`sshd_config`: `AuthorizedKeysCommand`, `AuthorizedPrincipalsCommand`, `ForceCommand`, `Subsystem`; `/etc/ssh/sshrc`", Known::Read),
    ("a program at a login", "`/etc/pam.d/*`, `/etc/pam.conf`: `pam_exec.so`, and `/etc/update-motd.d/*` for `pam_motd.so`", Known::Read),
    ("the profile of a login", "`/etc/profile` and what the other shells have like it, and root's own files of the kind", Known::Read),
    ("a program that gets a mail", "`/etc/aliases`: what stands behind a `|`", Known::Read),
    ("a program of the system log", "the settings of rsyslog (`binary=`, `^`) and of syslog-ng (`program()`)", Known::Read),
    ("a command of the SNMP server", "`/etc/snmp/snmpd.conf`: `extend`, `exec`, `sh`, `pass`, `pass_persist`", Known::Read),
    // ---- The first start.
    ("a command of cloud-init", "`runcmd` and `bootcmd` in its settings and in a seed, and user data that is a script", Known::Read),
    ("a script of cloud-init", "`/var/lib/cloud/scripts/per-*/*`", Known::Read),
    ("a file, a link or a copy that is made at the start", "`tmpfiles.d/*.conf`, `write_files` of cloud-init, start scripts that write, copy, move, link or change one of the files named here, and units whose `StandardOutput=` is one, where they say what is in it", Known::Read),
    ("a file written at the start", "the same where only the running system knows what is in it: fetched, unpacked, out of a place that is empty before", Known::Said),
    ("a unit of ignition", "`/usr/lib/ignition/*.ign`, `/boot/ignition/*.ign`, where the next start is the first", Known::Read),
    // ---- What is kept for a service that asks for it by name.
    ("a kept credential", "`/etc/credstore/*`, `LoadCredential=`, `SetCredential=`, the kernel's line: `agetty.autologin`, `login.noauth`, `sysctl.extra`, `udev.rules.*`", Known::Read),
    ("a kept credential that is not read", "the same: `tmpfiles.extra`, `sysusers.extra`, `fstab.extra`, `systemd.extra-unit.*`, `systemd.unit-dropin.*`, and one that is encrypted, also with rules of udev; `loader/credentials/*.cred` and `*.efi.extra.d/*.cred` where the boot partition is mounted", Known::Said),
    // ---- Other first programs.
    ("a line of the inittab", "`/etc/inittab`, but for those that wait for the shutdown, for keys or for the power; `/etc/initscript`", Known::Read),
    ("a numbered script", "`/etc/init.d/S??*`, `/etc/rc?.d/S??*`", Known::Read),
    ("rc.local", "`/etc/rc.local`, `/etc/rc.d/rc.local`", Known::Read),
    ("a service of OpenRC", "`/etc/runlevels/*/*`, what these need and want, `/etc/local.d/*.start`", Known::Read),
    ("the settings of the services of OpenRC", "`/etc/conf.d/*`, `/etc/rc.conf`, `/etc/rc.conf.d/*.conf`: what stands in them besides settings", Known::Read),
    ("a script that reads others in", "the one that stands behind `#!` in them: `/etc/rc.common`", Known::Read),
    ("a service of runit or s6", "`run`, `finish`, `log/run` or `up` in a directory for each service, `/etc/cont-init.d/*`; and below `/service`, or where `svscan` and `runsvdir` are told", Known::Read),
    ("a service of dinit", "`/etc/dinit.d/*`", Known::Read),
    ("a line of finit", "`/etc/finit.conf`, `/etc/finit.d/*.conf`", Known::Read),
    ("a job of upstart", "`/etc/init/*.conf`", Known::Read),
    ("a service of OpenWrt", "`/etc/preinit`, `/lib/preinit/*`, `/etc/rc.d/S??*`, `/etc/uci-defaults/*`, `/etc/hotplug.d/*/*`", Known::Read),
    ("the profile of a login without a password", "`/etc/profile`, `~/.profile`, where a console logs somebody in by itself", Known::Read),
    // ---- Systems inside of this one.
    ("a program of a snap", "`snap run` in anything that is started", Known::Noted),
    ("a name in other settings", "any file in `/etc`, `/usr/local/etc` and `/opt` that is in none of these rows and names what a rule looks for like a command", Known::Noted),
    ("a container or a machine in this one", "`/var/lib/docker/containers`, `/etc/containers/systemd`, `systemd-nspawn`, `/etc/libvirt/*/autostart`, `/etc/kubernetes/manifests`", Known::Said),
];

const SCRIPT_MAX: u64 = 16 * 1024 * 1024;
/// No system starts more scripts than this.
const SCRIPTS_MAX: usize = 50_000;
/// Scripts that start scripts that start scripts.
const DEEP: usize = 24;
/// Shells that are told to start shells: `sh -c "sh -c …"`.
const SHELLS_DEEP: usize = 8;
/// Programs that a first program starts without being told: OpenWrt's makes the
/// system ready and becomes another one, and that one needs its bus.
const BY_THEMSELVES: &[(Init, &str)] =
    &[(Init::Procd, "/sbin/procd"), (Init::Procd, "/sbin/ubusd")];
/// What stands in [`Started::only_if`] for something that starts when the kernel
/// is told a word for it.
pub(crate) const TOLD_SO: &str = "a word on the kernel's line";
/// How deep something stands is one number: shells in the text of one script,
/// and this much for each script.
const SCRIPT: usize = 64;
/// All scripts of a large system together have some million letters and some
/// ten thousand commands. A text can have itself done again and again:
/// `a='eval "$a"; eval "$a"'`.
const TEXT_MAX: usize = 32 * 1024 * 1024;
const COMMANDS_MAX: usize = 200_000;
/// And so many names of files are looked at for all patterns together, where a
/// large system needs some hundred thousand: a loop over the parts of dracut
/// goes through its directory for each of them.
const NAMES_MAX: usize = 1_000_000;
/// What going through all scripts may cost, in letters: loops and functions are
/// gone through again and again. A large system needs some million.
const STEPS_MAX: usize = 200_000_000;
/// After so much of it all is read again, and only gone through in general:
/// [`Earlier::in_general`]. The start is read some times more, and again in each
/// copy that the exam makes: this is what may still be done in the time there is.
const DEAR: usize = 80_000_000;
/// One script is read again for so many other words that it is given, and only
/// as long as that has not cost more than this, in the same letters. After that
/// it is read once more, for any words. But all of them are on the way up, and so
/// many when something happens then, whatever they cost: `x start` does something
/// else than `x remove`.
const GIVEN_MAX: usize = 16;
const COST_MAX: usize = 16 * 1024 * 1024;
const AT_THE_START: usize = 3;
/// For so many first words it is read once more after that, whatever comes behind
/// them.
const FIRSTS: usize = 16;
/// Of what a script tells itself where it starts itself again so many are gone
/// through as they are, and none that it tells itself then: `"$0" --one="$x" "$@"`
/// is another one each time.
const BY_ITSELF: usize = 3;
/// Behind so many other scripts one is far from what the first program starts.
const FAR: usize = 2;

/// Words that start what comes after them.
const WRAPPERS: &[&str] = &[
    "exec",
    "nohup",
    "setsid",
    "nice",
    "ionice",
    "env",
    "command",
    "sudo",
    "doas",
    "chroot",
    "cttyhack",
    "askfirst",
    "start-stop-daemon",
    "daemon",
    "start_daemon",
    "startproc",
    "daemonize",
    "respawn",
    "action",
    "su",
    "runuser",
    "setpriv",
    "capsh",
    "s6-setuidgid",
    "setuidgid",
    "chpst",
    "gosu",
    "su-exec",
    "taskset",
    "chrt",
    "numactl",
    "prlimit",
    "choom",
    "cgexec",
    "timeout",
    "flock",
    "stdbuf",
    "unbuffer",
    "time",
    "script",
    "screen",
    "tmux",
    "xargs",
    "watch",
    "setarch",
    "linux32",
    "systemd-cat",
    "systemd-run",
    "systemd-inhibit",
    "procd_set_param",
    "service_start",
    "supervise-daemon",
    "tini",
    "dumb-init",
    "softlimit",
    "unshare",
    "nsenter",
    "bwrap",
    "firejail",
    "ld.so",
];

fn is_a_wrapper(called: &[u8]) -> bool {
    WRAPPERS.iter().any(|known| called == known.as_bytes()) || is_many_in_one(called)
}

/// Whether the command is still to come behind a word: it starts another one,
/// or sets something for it.
pub(crate) fn is_wrapped(word: &[u8]) -> bool {
    is_a_wrapper(name(word)) || word.starts_with(b"-") || shell::assigned(word).is_some()
}

/// A word behind one of these is no program, though it can have the name of
/// one: `runuser -u man /opt/x`, `systemd-cat -t cron /opt/x`.
const HAVE_A_NAME: &[(&str, &[&str])] = &[
    ("exec", &["-a"]),
    ("sudo", &["-u", "--user", "-g", "--group"]),
    ("doas", &["-u"]),
    (
        "runuser",
        &["-u", "--user", "-g", "--group", "-G", "--supp-group"],
    ),
    ("su", &["-g", "--group", "-G", "--supp-group"]),
    ("chpst", &["-u", "-U", "-b"]),
    ("start-stop-daemon", OF_A_DAEMON),
    ("supervise-daemon", OF_A_DAEMON),
    ("daemon", &["--user", "-u", "--name", "-n"]),
    (
        "systemd-run",
        &["-u", "--unit", "--uid", "--gid", "--slice"],
    ),
    ("systemd-cat", &["-t", "--identifier"]),
    ("screen", &["-S", "-t"]),
];
const OF_A_DAEMON: &[&str] = &[
    "-c", "--chuid", "-u", "--user", "-g", "--group", "-n", "--name",
];
/// Those that are told a user first: `gosu git /opt/x`.
const TOLD_A_USER: &[&str] = &["gosu", "su-exec", "s6-setuidgid", "setuidgid", "su"];

/// Which of the words are names of this kind.
fn are_names(words: &[Vec<u8>]) -> Vec<bool> {
    let is = |word: &[u8], known: &str| name(word) == known.as_bytes();
    let has = |known: &str| words.iter().any(|word| is(word, known));
    let of_these = HAVE_A_NAME.iter().filter(|(program, _)| has(program));
    let options: Vec<&str> = of_these
        .flat_map(|(_, options)| options.iter().copied())
        .collect();
    let mut are = vec![false; words.len()];
    for at in 1..words.len() {
        let before = &words[at - 1];
        are[at] = options.iter().any(|option| before == option.as_bytes());
    }
    let told = |word: &Vec<u8>| TOLD_A_USER.iter().any(|known| is(word, known));
    if let Some(at) = words.iter().position(told) {
        let user = words.iter().enumerate().skip(at + 1);
        if let Some((user, _)) = user.clone().find(|(_, word)| !word.starts_with(b"-")) {
            are[user] = true;
        }
    }
    are
}

/// Those of them that give up root's rights.
const OTHER_USERS: &[&str] = &[
    "su",
    "runuser",
    "setpriv",
    "s6-setuidgid",
    "setuidgid",
    "chpst",
    "gosu",
    "su-exec",
    "--chuid",
    "--user",
    "-u",
];

/// Whether something is started as somebody else: `su www -c x`, `-u www`.
/// Without a name `su` goes on as root.
fn gives_up_root(words: &[Vec<u8>]) -> bool {
    let own = |word: &Vec<u8>| {
        OTHER_USERS
            .iter()
            .any(|known| name(word) == known.as_bytes())
    };
    let Some(at) = words.iter().position(own) else {
        return false;
    };
    let mut rest = words[at + 1..].iter();
    let user = match name(&words[at]) {
        b"su" | b"runuser" => loop {
            match rest.next().map(Vec::as_slice) {
                Some(b"-u" | b"--user") => break rest.next(),
                Some(b"-c" | b"-s" | b"-g" | b"-G" | b"-w") => _ = rest.next(),
                Some(word) if word.starts_with(b"-") => {}
                Some(_) => break words[..words.len() - rest.len()].last(),
                None => break None,
            }
        },
        // `setpriv --reuid=www`, `chpst -u www`
        b"setpriv" | b"capsh" => {
            let id = rest.find_map(|word| word.strip_prefix(b"--reuid=").map(<[u8]>::to_vec));
            return id.is_none_or(|id| ![&b"0"[..], b"root"].contains(&&id[..]));
        }
        b"chpst" => {
            rest.find(|word| *word == b"-u");
            rest.next()
        }
        _ => rest.next(),
    };
    user.is_some_and(|user| {
        let user = user.split(|b| *b == b':').next().unwrap_or_default();
        ![&b"0"[..], b"root"].contains(&user)
    })
}

/// What has to happen before something is started; nothing for what is started
/// on the way up, whatever happens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Happens(Option<&'static str>);

/// A service is told to read its settings again, or is stopped.
pub(crate) const RELOADS: &str = "the service is told to read its settings again";
pub(crate) const STOPS: &str = "the service is stopped";
/// The system goes down.
pub(crate) const DOWN: &str = "the system goes to sleep or is shut down";

/// What is no part of a start. The rules are about the system as it starts:
/// what is known to be done at another time counts like everything else, for the
/// next start finds it done. What only the running system knows of it is said,
/// and takes no rule its answer.
const OF_NO_START: &[&str] = &[RELOADS, STOPS, DOWN, hooks::UPDATES, hooks::IMAGES];

impl Happens {
    /// `a connection comes in`: behind "when".
    pub fn when(what: &'static str) -> Happens {
        Happens(Some(what))
    }

    pub fn on_the_way_up(self) -> bool {
        self.0.is_none()
    }

    /// Every device that is there appears when the system starts, and the kernel
    /// asks for its driver.
    pub fn at_every_start(self) -> bool {
        let with_a_device = [hooks::DEVICE, hooks::BY_THE_KERNEL];
        self.0.is_none_or(|what| with_a_device.contains(&what))
    }

    pub fn is_of_the_start(self) -> bool {
        self.0.is_none_or(|what| !OF_NO_START.contains(&what))
    }

    /// The same, or if nothing had to happen until now, this.
    pub fn or(self, what: &'static str) -> Happens {
        Happens(self.0.or(Some(what)))
    }

    pub fn then(self, more: Happens) -> Happens {
        Happens(self.0.or(more.0))
    }

    pub fn text(self) -> Option<&'static str> {
        self.0
    }
}

/// Whether there can be a terminal at what a program reads from, and at what it
/// puts out: `[ -t 0 ]`, `[ -t 1 ]`. Many scripts ask somebody something only
/// then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Terminal {
    pub reads: bool,
    pub puts_out: bool,
}

impl Default for Terminal {
    fn default() -> Terminal {
        Terminal {
            reads: true,
            puts_out: true,
        }
    }
}

impl Terminal {
    /// What is started then: cron, udev and whoever minds the network give what
    /// they start none.
    fn when(happens: Happens) -> Terminal {
        const NONE: &[&str] = &[hooks::TIME, hooks::DEVICE, hooks::NETWORK];
        let is_none = happens.0.is_some_and(|what| NONE.contains(&what));
        Terminal {
            reads: !is_none,
            puts_out: !is_none,
        }
    }

    /// The answer to `[ -t 0 ]`, and nothing where nobody knows.
    fn is_at(self, number: u8) -> Option<bool> {
        let may_be = match number {
            0 => self.reads,
            1 | 2 => self.puts_out,
            _ => true,
        };
        (!may_be).then_some(false)
    }
}

/// Whether nobody can write to the root when the first program begins, by what the
/// kernel is told: without a word it is mounted so, by an initial memory disk as
/// well, and `systemd-remount-fs` comes later. What makes the root something else
/// than a file system of the disk is left to whoever does that.
fn is_read_only(told: &[String]) -> bool {
    const ANOTHER: &[&str] = &[
        "systemd.volatile=",
        "overlayroot=",
        "boot=",
        "rd.live.",
        "root=live:",
        "root=tmpfs",
        "rootfstype=tmpfs",
        "rootfstype=overlay",
    ];
    let mut writable = false;
    for word in told {
        if ANOTHER.iter().any(|one| word.starts_with(one)) {
            return false;
        }
        let of_the_root = word.strip_prefix("rootflags=").map(|all| all.split(','));
        for option in of_the_root.into_iter().flatten().chain([&word[..]]) {
            match option {
                "rw" => writable = true,
                "ro" => writable = false,
                _ => {}
            }
        }
    }
    !writable
}

/// Why something is not started each time that its file says so: a text by its
/// place in [`Reader::only`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Only(usize);

/// With whose rights something is started, and when.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct How {
    pub as_root: bool,
    pub when: Happens,
    pub terminal: Terminal,
    pub only: Option<Only>,
    /// The program that would have to read the file first, when nothing was
    /// found that starts it.
    pub only_if: Option<&'static str>,
    /// It stands in a function that nobody is seen to call, or in a script that
    /// is only started there.
    pub uncalled: bool,
    /// It stands in such a script: what that starts is not followed.
    pub is_far: bool,
}

impl How {
    /// By root, on the way up.
    fn root() -> How {
        How {
            as_root: true,
            ..How::default()
        }
    }

    fn when(self, what: &'static str) -> How {
        let when = self.when.or(what);
        How {
            when,
            terminal: Terminal::when(when),
            ..self
        }
    }

    /// How much this counts. Where a script was read for all that this has, there
    /// is nothing new in it for this. The first one is [`UP`].
    fn weight(self) -> u8 {
        let has = [
            self.when.on_the_way_up(),
            self.as_root,
            self.only_if.is_none(),
            self.only.is_none(),
            self.when.is_of_the_start(),
            !self.uncalled,
            self.terminal.reads,
            self.terminal.puts_out,
        ];
        has.iter()
            .rev()
            .fold(0, |all, one| all << 1 | u8::from(*one))
    }
}

/// Of [`How::weight`]: it is on the way up.
const UP: u8 = 1;

/// `agetty --autologin root`, `::askfirst:-/bin/sh`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct LoggedIn {
    /// The file that says so.
    pub by: Vec<u8>,
    /// With marks around what is not known of it.
    pub user: Vec<u8>,
    /// What has to be so for it: `only where …`.
    pub only: Option<Arc<str>>,
}

/// One command that runs without anybody asking for it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Started {
    /// What it is told, as [`Started`] itself has it.
    command: Arc<Command>,
    /// The file that says so.
    pub by: Vec<u8>,
    /// Why it is not started each time: `only where …`. A branch of its script,
    /// or of the one that starts that.
    pub only: Option<Arc<str>>,
    /// Commands of one file joined by `|` have the same number.
    pub pipe: usize,
    /// The commands that one shell is given together have the same number,
    /// whichever files they stand in.
    pub text: usize,
    /// The program it starts, when that is a file of this system, and which of
    /// the words names it: what it is told stands behind that one.
    pub program: Option<Vec<u8>>,
    pub at: Option<usize>,
    /// It names a program that is certainly not there: nothing is started, and
    /// only the files it writes to are opened.
    pub is_not_there: bool,
    /// It names nothing that is there, and a file was read in that is not known:
    /// a function of that one, or nothing.
    pub is_of_a_file_not_read: bool,
    /// Where paths in it begin, when that is not the system's own root.
    pub root: Vec<u8>,
    pub as_root: bool,
    pub when: Happens,
    pub only_if: Option<&'static str>,
    /// Nobody is seen to call the function that it stands in, or the one that
    /// its script is started in.
    pub uncalled: bool,
}

impl Deref for Started {
    type Target = Command;

    fn deref(&self) -> &Command {
        &self.command
    }
}

impl Started {
    /// Its words, and what only the running system knows of them with marks.
    pub fn with_marks(&self) -> &[Vec<u8>] {
        match self.open.is_empty() {
            true => &self.words,
            false => &self.open,
        }
    }

    /// The same with something else in its words or for the files it writes to.
    pub fn changed(&self, change: impl FnOnce(&mut Command)) -> Started {
        let mut command = Command::clone(&self.command);
        change(&mut command);
        Started {
            command: Arc::new(command),
            ..self.clone()
        }
    }

    /// The command as it is written, with the files that it writes to.
    pub fn line(&self) -> Vec<u8> {
        let words = self.with_marks();
        let mut line = words.join(&b' ');
        for (into, goes) in self.into.iter().zip(&self.goes) {
            line.extend(match (goes.at, goes.is_out) {
                (At::New, true) => &b" > "[..],
                (At::New, false) => b" 2> ",
                (At::Behind, true) => b" >> ",
                (At::Behind, false) => b" 2>> ",
                (At::Over, true) => b" 1<> ",
                (At::Over, false) => b" 2<> ",
            });
            line.extend(into);
        }
        line.retain(|b| *b != MARK);
        line.trim_ascii_start().to_vec()
    }
}

#[derive(Debug, Default)]
pub(crate) struct Startup {
    pub first: First,
    /// What the kernel is told, which decides on some of this.
    pub kernel_line: Arc<KernelLines>,
    /// The scripts that read the words for the kernel in a way that is not
    /// followed.
    pub asks_the_kernel: BTreeSet<Vec<u8>>,
    pub started: Vec<Started>,
    /// What files say that nobody was found to read: [`Started::only_if`].
    pub perhaps: Vec<Started>,
    /// Whom something logs in by itself, with nobody asked for a password.
    pub logs_in: BTreeSet<LoggedIn>,
    /// Scripts among them that change files by a list.
    pub by_lists: Vec<ByAList>,
    /// The scripts that run at boot, where they really are.
    pub scripts: BTreeSet<Vec<u8>>,
    /// The programs and scripts among them that root runs, and the first one.
    pub by_root: BTreeSet<Vec<u8>>,
    /// The files that an interpreter is given to run, whoever starts it: those need
    /// neither a mark nor a first line that says what they are for.
    given: BTreeSet<Vec<u8>>,
    /// The files that say what root starts, and those its services are given
    /// their settings from.
    pub decides: BTreeMap<Vec<u8>, Decides>,
    /// Where the commands of a file are started, when it says so.
    started_in: BTreeMap<Vec<u8>, Vec<u8>>,
    /// The files of the ways to start that were found, for the exam to use.
    pub ways: BTreeSet<Way>,
    /// The units of systemd among all this.
    pub units: Walk,
    /// Of those that ask for something first which is not so, or which only the
    /// running system knows, by each of their files.
    conditions: BTreeMap<Vec<u8>, Conditions>,
    /// What of all this was not read, and why; and the same for what is no part
    /// of a start: [`OF_NO_START`].
    pub unseen: Vec<String>,
    pub aside: Vec<String>,
    /// Scripts that run at boot and are for no shell, and those that write
    /// units: what they start is not known by the commands in them.
    pub other_scripts: BTreeMap<Vec<u8>, How>,
    /// Programs that write units when the system starts. What a program does
    /// stands on no disk.
    pub writers: BTreeSet<Vec<u8>>,
    /// What starts and has its files elsewhere: in an image.
    pub elsewhere: Vec<String>,
    /// Credentials for the start that were not read.
    closed: BTreeSet<Closed>,
    /// Accounts and settings that are made when the system starts for the first
    /// time.
    pub first_start: Vec<FirstStart>,
    /// Libraries, and places for them, that come before those a program asks
    /// for.
    pub in_front: BTreeSet<InFront>,
    /// What the initial memory disk is told to do before the first program.
    pub before: Vec<String>,
    /// Why the system that runs is not the one on this disk, or may not be.
    pub another: Vec<String>,
    /// What the system starts as when the kernel is told something else than
    /// what is usual.
    pub instead: Option<String>,
    /// What a kept credential tells the kernel, and where that is.
    pub told_the_kernel: Vec<(Vec<u8>, Vec<u8>)>,
    /// Files among all these that are only written at the start, and by whom.
    pub made: BTreeMap<Vec<u8>, String>,
    /// Those that others than scripts write.
    written: Vec<Written>,
    /// What scripts asked for and is not there.
    asked: Asked,
    /// The first program is there, and nothing here knows what it starts.
    unknown: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Way {
    Inittab,
    Scripts,
    Units,
    OpenRc,
    Supervised,
}

impl Startup {
    pub fn read(tree: &Tree) -> Startup {
        Startup::with(tree, &[])
    }

    fn once(
        tree: &Tree,
        beside: &[Beside],
        makes: &Makes,
        earlier: &mut Earlier,
        of_the_disk: Option<&Earlier>,
    ) -> Startup {
        let own = KernelLines::read(tree);
        let kernel_line = Arc::new(match beside {
            [] => own,
            _ => {
                let beside = beside.iter().map(|one| &one.lines);
                KernelLines::together([&own].into_iter().chain(beside))
            }
        });
        // What was not read of it may start anything.
        let mut unseen = kernel_line.unseen.clone();
        let first = First::find(tree, &kernel_line, &mut unseen);
        let steps = match earlier.in_general {
            true => STEPS_MAX,
            false => DEAR,
        };
        let mut reader = Reader {
            tree,
            makes,
            earlier,
            of_the_disk,
            found: Startup {
                unseen,
                kernel_line,
                first: first.clone(),
                ..Startup::default()
            },
            seen: HashMap::new(),
            by_name: HashMap::new(),
            is_again: false,
            given: HashMap::new(),
            instance: Instance::default(),
            certain: BTreeSet::new(),
            far: BTreeSet::new(),
            only: Vec::new(),
            steps,
            in_general: false,
            and_uncalled: true,
            pipes: 0,
            first_pipe: 0,
            now: 0,
            texts: 0,
            shell_takes_all: {
                let shell = tree.resolve(b"/bin/sh").unwrap_or_default();
                is_many_in_one(name(&shell))
            },
            machine: machine(tree, &first),
            when: Happens::default(),
            terminal: Terminal::default(),
            text: 0,
            commands: 0,
            names: NAMES_MAX,
            handed: 0,
            line: None,
            accounts: None,
            applets: None,
            only_perhaps: false,
            cloud: Vec::new(),
            is_up: false,
            programs: HashMap::new(),
            places: RefCell::default(),
            heads: RefCell::default(),
            called: HashSet::new(),
            root: Vec::new(),
            units: None,
            done: BTreeSet::new(),
            perhaps: Vec::new(),
        };
        let words = reader.found.kernel_line.words_for_sure();
        reader.line = words.map(|words| words.join(" ").into_bytes());
        reader.told_before();
        reader.told_of_another_root();
        reader.in_front_of_all();
        reader.begin(&first);
        reader.follow();
        reader.earlier.is_dear |= reader.steps == 0;
        let units = reader.units.take();
        let mut far = std::mem::take(&mut reader.far);
        let mut found = reader.found;
        far.retain(|script| !found.scripts.contains(script));
        if let Some(first) = far.first() {
            let says = format!(
                "{} not read that only other scripts start which are not run each time, a function \
                 that nobody is seen to call or somebody who logs in among them: {}`{}`",
                counted(far.len(), "script was", "scripts were"),
                if far.len() == 1 { "" } else { "the first one is " },
                shown(first)
            );
            tell(&mut found.elsewhere, says);
        }
        if let Some(units) = units {
            found.conditions = units.conditions_of_all(&found.units);
            found.unseen.extend(units.unseen.take());
        }
        let by_root = found.started.iter().filter(|one| one.as_root);
        let programs = by_root.filter_map(|one| one.program.clone());
        found.by_root.extend(programs.chain(first.runs.clone()));
        found.decided(tree);
        found.first = first;
        if let Some(goes_on) = found.goes_on(&[]) {
            tell(&mut found.another, goes_on.says);
        }
        found.starts_a_kernel();
        found
    }

    pub fn unknown(&self) -> bool {
        self.unknown
    }

    /// Everything that runs by itself, by where it is: programs, scripts, and what
    /// an interpreter is given.
    pub fn runs(&self) -> impl Iterator<Item = &[u8]> {
        let programs = self.started.iter().filter_map(|one| one.program.as_deref());
        let files = self.scripts.iter().chain(&self.given);
        let first = self.first.runs.as_deref();
        programs.chain(files.map(Vec::as_slice)).chain(first)
    }

    /// Whether an interpreter is given this file to run. What a script only reads
    /// in is a setting, and none of these.
    pub fn is_given_to_run(&self, path: &[u8]) -> bool {
        self.given.contains(path)
    }
}

const SWITCHES: &str = "switches on something for the next start, and nothing here says what";

/// The words behind the program that stands at `own`, with marks around what only
/// the running system knows.
fn with_marks(command: &Command, own: usize) -> &[Vec<u8>] {
    let program = &command.words[own];
    let is_open = command.open.iter().position(|word| word == program);
    match is_open {
        Some(at) => &command.open[at + 1..],
        None => &command.words[own + 1..],
    }
}

/// The service that one of these programs has started from now on:
/// `update-rc.d x defaults`, `insserv x`, `chkconfig x on`, `rc-update add x`.
fn switched_on<'w>(program: &[u8], words: &'w [Vec<u8>]) -> Option<&'w [u8]> {
    let plain: Vec<&[u8]> = words
        .iter()
        .map(Vec::as_slice)
        .filter(|word| !word.starts_with(b"-"))
        .collect();
    let has = |word: &str| words.iter().any(|own| own == word.as_bytes());
    let first = plain.first().copied().unwrap_or_default();
    match program {
        b"update-rc.d" => {
            let on = ["defaults", "defaults-disabled", "enable", "start"].into_iter();
            on.take_while(|_| !has("remove") && !has("disable"))
                .any(has)
                .then_some(first)
        }
        b"insserv" => (!has("-r") && !has("--remove") && !plain.is_empty()).then_some(first),
        b"chkconfig" => {
            let named = plain
                .iter()
                .find(|word| !word.iter().all(u8::is_ascii_digit));
            let on = has("--add") || plain.last() == Some(&&b"on"[..]);
            on.then(|| named.copied().unwrap_or_default())
        }
        _ => (first == b"add").then(|| plain.get(1).copied().unwrap_or_default()),
    }
}

/// Where a program was looked for, and by which name.
type Sought = (Vec<u8>, Vec<u8>);

/// Where a path leads, and what is there.
type Place = Option<(Vec<u8>, Meta)>;

/// What came of a text, and how many commands had a number before it.
#[derive(Default)]
struct Said {
    done: Arc<Done>,
    pipes: usize,
}

/// What a script of OpenWrt has told procd of the instance that it is at: the
/// command to run, and the name of its jail.
#[derive(Default)]
struct Instance {
    runs: Vec<Vec<u8>>,
    jail: Option<Vec<u8>>,
}

/// With how many different words a script was read, those of the start and all
/// others, and what that cost.
#[derive(Default)]
struct OfAScript {
    on_the_way_up: usize,
    at_the_start: usize,
    others: usize,
    /// With how many it starts itself again.
    by_itself: usize,
    /// The first words for which it was read whatever comes behind them.
    firsts: Vec<Words>,
    cost: usize,
    /// How the functions counted that nobody calls in it: they are the same for
    /// all words that it is given.
    uncalled: Vec<u8>,
}

impl OfAScript {
    /// Whether it is not read for one more. Those that it is given on the way up
    /// are few, and what a script does goes by them: that is not lost where it is
    /// only gone through in general. Of one that is far from what the first program
    /// starts, with so many other scripts in between, the first ones have to do.
    fn has_enough(&mut self, when: Happens, in_general: bool, between: usize) -> bool {
        let most = if between < FAR { GIVEN_MAX } else { 1 };
        let (count, most) = match () {
            () if when.on_the_way_up() => (&mut self.on_the_way_up, most),
            () if when.is_of_the_start() && !in_general => (&mut self.at_the_start, AT_THE_START),
            () => (&mut self.others, 0),
        };
        *count += 1;
        let is_dear = in_general || self.cost > COST_MAX;
        *count > if is_dear { most } else { GIVEN_MAX }
    }

    /// Whether it is read once more for whoever gives it this one first, whatever
    /// comes behind it. Only what is on the way up.
    fn takes_the_first(&mut self, first: &Words, when: Happens) -> bool {
        if self.firsts.contains(first) {
            return true;
        }
        let is_one_more = when.on_the_way_up() && self.firsts.len() < FIRSTS;
        if is_one_more {
            self.firsts.push(first.clone());
        }
        is_one_more
    }

    /// Whether what stands in functions that nobody calls has to be gone through
    /// for whoever starts it so.
    fn and_uncalled(&mut self, weight: u8) -> bool {
        let is_new = !self
            .uncalled
            .iter()
            .any(|before| before | weight == *before);
        self.uncalled.extend(is_new.then_some(weight));
        is_new
    }
}

struct Reader<'a> {
    tree: &'a Tree,
    /// What may be there that is not on the disk.
    makes: &'a Makes<'a>,
    /// The texts that were gone through before, and for a copy of a disk those
    /// of the disk.
    earlier: &'a mut Earlier,
    of_the_disk: Option<&'a Earlier>,
    found: Startup,
    /// Scripts that were read already with these words, and how they were
    /// started then.
    seen: HashMap<Seen, Vec<u8>>,
    /// Whether what a script does can go by its own name.
    by_name: HashMap<Vec<u8>, bool>,
    /// The script that is gone through was started by itself.
    is_again: bool,
    given: HashMap<Vec<u8>, OfAScript>,
    instance: Instance,
    /// Those that root runs each time, on the way up.
    certain: BTreeSet<Vec<u8>>,
    /// Scripts that were not read, for how far they are from what is run:
    /// [`How::is_far`].
    far: BTreeSet<Vec<u8>>,
    /// The texts of [`How::only`].
    only: Vec<Arc<str>>,
    /// How much of [`STEPS_MAX`] is left.
    steps: usize,
    /// What is read now is only gone through in general.
    in_general: bool,
    /// Whether that goes through the functions that nobody calls, too.
    and_uncalled: bool,
    /// So many commands had a number by now: [`Command::pipe`]. Those of the
    /// text that is gone through now come behind the other one.
    pipes: usize,
    first_pipe: usize,
    /// The text that is gone through now, and how many there were.
    now: usize,
    texts: usize,
    /// The shell of this system starts every file as a script.
    shell_takes_all: bool,
    /// What `uname -m` puts out here.
    machine: Option<&'static str>,
    /// When that is started which is looked at now, and with what terminal.
    when: Happens,
    terminal: Terminal,
    /// How much was read as shell so far, in letters and in commands.
    text: usize,
    commands: usize,
    /// How many of [`NAMES_MAX`] are left.
    names: usize,
    /// The words that the kernel is told, when it is known which these are.
    line: Option<Vec<u8>>,
    /// How much scripts got from those that start them, in letters.
    handed: usize,
    /// The accounts with what is needed of them here, once they are asked for.
    accounts: Option<Rc<users::Homes>>,
    /// BusyBox, where that is the shell, once a program is not found.
    applets: Option<HashSet<Vec<u8>>>,
    /// Only what nobody was found to read is looked at now.
    only_perhaps: bool,
    /// Settings of cloud-init that were read, what counts most last.
    cloud: Vec<(Vec<u8>, Node)>,
    /// Look at files that are read only when the system has long started: what
    /// is taken away at every start is not there any more.
    is_up: bool,
    /// What a word starts, where a path leads, and how a file begins: asked for
    /// each command, and mostly for the same few.
    programs: HashMap<Sought, Option<Vec<u8>>>,
    places: RefCell<HashMap<Vec<u8>, Place>>,
    heads: RefCell<HashMap<Vec<u8>, Rc<[u8]>>>,
    /// The names of all that is started: who of those that read a file with
    /// more to start is among them.
    called: HashSet<Vec<u8>>,
    /// Where paths begin for what is looked at now, when that is another place
    /// than the system's root: behind `chroot`.
    root: Vec<u8>,
    units: Option<Rc<Units<'a>>>,
    /// The rows of [`hooks`] that were read already.
    done: BTreeSet<usize>,
    /// Units a file asks for that nobody was found to read.
    perhaps: Vec<(Vec<u8>, How)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Text {
    ForAShell,
    /// A script in another language.
    ForAnother,
}

/// What the names end with that `run-parts --regex '^[a-z0-9._-]*\.sh$'` goes
/// by: the letters at the end of the pattern.
fn named_by(words: &[Vec<u8>]) -> &[u8] {
    let of_it = |(at, word): (usize, &Vec<u8>)| match word.strip_prefix(b"--regex") {
        Some(b"") => words.get(at + 1).map(Vec::len).map(|_| (at + 1, 0)),
        Some([b'=', ..]) => Some((at, b"--regex=".len())),
        _ => None,
    };
    let Some((at, from)) = words.iter().enumerate().find_map(of_it) else {
        return b"";
    };
    let Some(pattern) = words[at][from..].strip_suffix(b"$") else {
        return b"";
    };
    let is_plain = |sign: &u8| sign.is_ascii_alphanumeric() || matches!(sign, b'_' | b'-');
    let letters = pattern
        .iter()
        .rev()
        .take_while(|sign| is_plain(sign))
        .count();
    let (before, letters) = pattern.split_at(pattern.len() - letters);
    match before.ends_with(b"\\.") {
        true => &pattern[before.len() - 1..],
        false if before.is_empty() || before.ends_with(b")") => b"",
        false => letters,
    }
}

/// A script that was read: which one, by which other name it was started where it
/// goes by that, and with which words.
type Seen = (Vec<u8>, Option<Vec<u8>>, Words);

/// How a script is started.
struct Told {
    words: Words,
    /// It is started by the path as it stands here: that is `$0`.
    is_by_this_path: bool,
    /// It is the one that starts it.
    is_by_itself: bool,
    /// In which directory.
    went: Option<Vec<u8>>,
    /// A shell is told to read it, whatever is in it.
    to_read: bool,
    /// The one that has got this far reads it in: `. x`. A program of its own
    /// gets no functions.
    is_a_part: bool,
}

impl Told {
    fn of(given: &Variables, to_read: bool) -> Told {
        Told {
            words: given.words(),
            is_by_this_path: true,
            is_by_itself: false,
            went: given.went(),
            to_read,
            is_a_part: to_read,
        }
    }
}

/// Whether a shell that is told to start this file takes it for a program: one
/// without `#!` that has a zero byte in its first line. dash and bash do;
/// BusyBox goes on, and so do all of them when they are told to read it.
fn is_no_script(head: &[u8]) -> bool {
    let mut first = head.iter().take_while(|b| **b != b'\n');
    !head.starts_with(b"#!") && first.any(|b| *b == 0)
}

/// What the first line of a file makes of it. Without `#!` it is a script for
/// whichever shell starts it.
fn text_for(bytes: &[u8]) -> Text {
    let Some(line) = bytes.strip_prefix(b"#!") else {
        return Text::ForAShell;
    };
    let end = line.iter().position(|b| *b == b'\n').unwrap_or(line.len());
    let shell = line[..end]
        .split(|b| b.is_ascii_whitespace())
        .filter(|word| !word.is_empty())
        .take(3)
        .any(|word| {
            let called = name(word);
            called.ends_with(b"sh")
                || [&b"openrc-run"[..], b"runscript", b"rc.common"].contains(&called)
        });
    if shell {
        Text::ForAShell
    } else {
        Text::ForAnother
    }
}

/// What a shell or `su` is told to do in words of its own, and which script it
/// is told to read.
fn told(words: &[Vec<u8>]) -> (Option<&Vec<u8>>, Option<&Vec<u8>>) {
    let another = |word: &Vec<u8>| [&b"su"[..], b"runuser"].contains(&name(word));
    let Some(at) = words.iter().position(|w| another(w) || is_shell(name(w))) else {
        return (None, None);
    };
    let user = another(&words[at]);
    let mut rest = words[at + 1..].iter();
    let mut script = None;
    while let Some(word) = rest.next() {
        if user && word.starts_with(b"--command=") {
            return (None, None);
        }
        let letters = word.strip_prefix(b"-").filter(|l| !l.starts_with(b"-"));
        match letters {
            // `-c`, and `-ec` or `-lc` where several letters are written as one.
            Some(letters) if letters.contains(&b'c') && (!user || letters == b"c") => {
                return (rest.next(), None);
            }
            // `wget -O- x | sh -s -- all`: what is behind it is for that text.
            Some(letters) if letters.contains(&b's') && !user => return (None, None),
            Some(b"o" | b"O" | b"s" | b"g" | b"G") => {
                rest.next();
            }
            _ if word.starts_with(b"-") || word.starts_with(b"+") => {}
            // Whoever `su` is told to become; the command may still come.
            _ if user => {}
            _ => {
                script = Some(word);
                break;
            }
        }
    }
    (None, script)
}

/// A shell that is told neither a command nor a script does what it is given to
/// read.
fn does_what_it_reads(words: &[Vec<u8>]) -> bool {
    let own = words.iter().find(|word| !is_wrapped(word));
    own.is_some_and(|word| is_shell(name(word))) && told(words) == (None, None)
}

/// `nc -U /run/x.sock`: it speaks with a program on this system.
fn asks_a_program_here(words: &[Vec<u8>]) -> bool {
    let own = words.iter().find(|word| !is_wrapped(word));
    let connects = [&b"nc"[..], b"ncat", b"netcat"];
    let of_letters =
        |word: &Vec<u8>| word.starts_with(b"-") && !word.starts_with(b"--") && word.contains(&b'U');
    own.is_some_and(|own| connects.contains(&name(own)))
        && words
            .iter()
            .any(|word| of_letters(word) || word == b"--unixsock")
}

/// What stands in a command behind one of its words, with marks, and behind so
/// many more. For a program of another one that is told more of its own, only
/// what stands behind `--`.
fn words_behind(command: &Command, own: &[u8], more: usize) -> Words {
    let all = match command.open.is_empty() {
        true => &command.words,
        false => &command.open,
    };
    let Some(at) = all.iter().position(|word| word == own) else {
        return Words::unknown();
    };
    let of = |words: &[Vec<u8>]| {
        let from = all.len() - words.len() + more;
        let is_one = |at: usize| command.is_one.get(at).copied().unwrap_or(false);
        let words = words.iter().skip(more).cloned().enumerate();
        Words::of(words.map(|(at, word)| (word, is_one(from + at), true)))
    };
    let rest = &all[at + 1..];
    let of_another = all[..at]
        .iter()
        .any(|word| [&b"start-stop-daemon"[..], b"supervise-daemon"].contains(&name(word)));
    if of_another {
        let behind = rest.iter().position(|word| word == b"--");
        return behind.map_or(Words::none(), |at| of(&rest[at + 1..]));
    }
    of(rest)
}

/// The words that `echo -n x` and `printf x` put out; `None` for another
/// command. `-1` is no option of these.
pub(crate) fn words_put_out(words: &[Vec<u8>]) -> Option<&[Vec<u8>]> {
    let (first, rest) = words.split_first()?;
    let is_of_echo = |word: &&Vec<u8>| {
        let letters = word.strip_prefix(b"-").unwrap_or_default();
        !letters.is_empty() && letters.iter().all(|b| b"neE".contains(b))
    };
    let options = match name(first) {
        b"echo" => rest.iter().take_while(is_of_echo).count(),
        b"printf" => usize::from(rest.first().is_some_and(|word| word == b"--")),
        _ => return None,
    };
    Some(&rest[options..])
}

/// The text a command puts out or is given: `echo x`, `cat <<EOF`.
fn spoken(command: &Command) -> Vec<u8> {
    let mut text = Vec::new();
    for word in words_put_out(&command.words).unwrap_or_default() {
        text.extend(word.iter());
        text.push(b' ');
    }
    text.push(b'\n');
    text.extend(shell::unmarked(&command.reads));
    text
}

/// What a path leads to for a program whose root is a directory of this system.
/// An empty one is the system's own.
pub(crate) fn stat_below(tree: &Tree, root: &[u8], path: &[u8]) -> Option<(Vec<u8>, Meta)> {
    if root.is_empty() {
        return tree.stat(path);
    }
    let inner = tree.inner(root);
    let (real, meta) = inner.stat(path)?;
    Some(([root, &real].concat(), meta))
}

/// Devices that the kernel makes itself, whatever hardware there is.
const MADE_BY_THE_KERNEL: &[&str] = &[
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
    "/dev/console",
    "/dev/tty",
    "/dev/ptmx",
];

/// What scripts can ask the disk.
struct OnDisk<'r> {
    tree: &'r Tree,
    root: &'r [u8],
    makes: &'r Makes<'r>,
    /// What is not there, and whether it may be all the same.
    absent: RefCell<BTreeMap<Vec<u8>, bool>>,
    /// The same for what is read in: which variables it sets.
    read_in: RefCell<BTreeMap<Vec<u8>, Option<Sets>>>,
    /// How much of [`NAMES_MAX`] and [`STEPS_MAX`] is left.
    names: Cell<usize>,
    steps: Cell<usize>,
    unseen: RefCell<Vec<String>>,
    line: Option<&'r [u8]>,
    asks_for_the_line: Cell<bool>,
    line_is_lost: Cell<bool>,
    machine: Option<&'static str>,
    in_general: bool,
    and_uncalled: bool,
    terminal: Terminal,
    /// What was taken apart by now, here and for the disk that this is a copy of.
    files: &'r shell::Files,
    others: Option<&'r shell::Files>,
}

impl OnDisk<'_> {
    /// Whether only the running system knows what is there.
    fn is_open(&self, path: &[u8]) -> bool {
        self.root.is_empty() && (made_later(path) || self.tree.unknown_later(path).is_some())
    }

    /// What is at a path itself and not what a link there leads to, and where.
    /// Nothing in it when there is none, and else when nobody knows: a link out
    /// of `/var` into memory lies in `/var`.
    fn itself(&self, path: &[u8]) -> Option<Option<(Vec<u8>, Meta)>> {
        let is_open = made_later(split(path).0) || self.tree.unknown_later(path).is_some();
        if is_open || !self.root.is_empty() {
            return None;
        }
        let place = self.tree.place(path).ok();
        let found = place.and_then(|place| Some((self.tree.entry(&place).ok()?, place)));
        match found {
            Some((meta, place)) => Some(Some((place, meta))),
            None => self.is_never_there(path).then_some(None),
        }
    }

    /// Whether something that is not on the disk is not there either when the
    /// system starts.
    fn is_never_there(&self, path: &[u8]) -> bool {
        if !self.root.is_empty() || Makes::is_open(path) || self.tree.unknown_later(path).is_some()
        {
            return false;
        }
        let may_be = self.makes.can_make(path);
        self.absent.borrow_mut().insert(path.to_vec(), may_be);
        !may_be
    }
}

impl shell::Disk for OnDisk<'_> {
    fn read_in(&self, path: &[u8]) -> Option<Option<(Vec<u8>, Vec<u8>)>> {
        let Some((real, meta)) = stat_below(self.tree, self.root, path) else {
            return self.is_never_there(path).then_some(None);
        };
        if !meta.is_file() {
            return Some(None);
        }
        let unseen = &mut self.unseen.borrow_mut();
        let mut text = self.tree.says(&real, SCRIPT_MAX, unseen)?;
        text.retain(|b| *b != MARK);
        Some(Some((real, text)))
    }

    fn sets(&self, path: &[u8]) -> Option<Vec<(Vec<u8>, bool)>> {
        // One that is there has more in it than is written behind it.
        if !self.root.is_empty() || self.tree.stat(path).is_some() {
            return None;
        }
        let sets = self.makes.sets(path).cloned();
        self.read_in
            .borrow_mut()
            .insert(path.to_vec(), sets.clone());
        sets.map(|sets| sets.into_iter().collect())
    }

    fn is(&self, sign: u8, path: &[u8]) -> Option<bool> {
        if self.root.is_empty() && MADE_BY_THE_KERNEL.iter().any(|own| own.as_bytes() == path) {
            return match sign {
                b'e' | b'r' | b'c' => Some(true),
                b'f' | b'd' | b'b' | b'L' | b'h' => Some(false),
                _ => None,
            };
        }
        if b"Lh".contains(&sign) {
            return Some(
                self.itself(path)?
                    .is_some_and(|(_, meta)| meta.kind == Kind::Link),
            );
        }
        if path == shell::LINE && self.root.is_empty() && b"efrs".contains(&sign) {
            // There, and without a size.
            return Some(sign != b's');
        }
        let Some((real, meta)) = stat_below(self.tree, self.root, path) else {
            return self.is_never_there(path).then_some(false);
        };
        if self.is_open(path) || self.is_open(&real) {
            return None;
        }
        match sign {
            b'e' | b'r' => Some(true),
            b'f' => Some(meta.is_file()),
            b'd' => Some(meta.is_directory()),
            b'x' => Some(meta.is_directory() || meta.starts()),
            b's' => Some(meta.is_directory() || meta.size > 0),
            _ => None,
        }
    }

    fn link(&self, path: &[u8]) -> Option<Option<Vec<u8>>> {
        match self.itself(path)? {
            Some((place, meta)) if meta.kind == Kind::Link => self.tree.link(&place).map(Some),
            _ => Some(None),
        }
    }

    fn real(&self, path: &[u8]) -> Option<Vec<u8>> {
        let (real, _) = stat_below(self.tree, self.root, path)?;
        let is_open = self.is_open(path) || self.is_open(&real) || !self.root.is_empty();
        (!is_open).then_some(real)
    }

    fn fit(&self, pattern: &[u8]) -> Option<Vec<Vec<u8>>> {
        let sign = pattern.iter().position(|b| b"*?[\\".contains(b));
        let begin = split(&pattern[..sign.unwrap_or(pattern.len())]).0;
        if self.is_open(begin) {
            return None;
        }
        let mut names = self.names.get();
        let whole = [self.root, pattern].concat();
        let unseen = &mut self.unseen.borrow_mut();
        let found = self.tree.glob_while(&whole, &mut names, unseen);
        self.names.set(names);
        if found.is_empty() && self.root.is_empty() && !self.is_never_there(pattern) {
            return None;
        }
        let inside = found
            .into_iter()
            .map(|path| path[self.root.len()..].to_vec());
        Some(inside.collect())
    }

    fn spend(&self, letters: usize) -> bool {
        self.steps.set(self.steps.get().saturating_sub(letters));
        self.steps.get() > 0
    }

    fn is_known(&self, function: &[u8]) -> bool {
        let is = |known: &&str| known.as_bytes() == function;
        is_a_wrapper(function) || OF_OPENWRT.iter().any(is)
    }

    fn told(&self, file: &[u8]) -> Option<Vec<u8>> {
        self.asks_for_the_line.set(true);
        let line = self.line?;
        let mut words = line.split(|b| *b == b' ');
        Some(match file {
            shell::LINE => line.to_vec(),
            shell::FIPS => match words.any(|word| word == b"fips=1") {
                true => b"1".to_vec(),
                false => b"0".to_vec(),
            },
            _ => return None,
        })
    }

    fn line_is_lost(&self) {
        self.line_is_lost.set(true);
    }

    fn leaves_out(&self) -> bool {
        true
    }

    fn in_general(&self) -> bool {
        self.in_general
    }

    fn and_uncalled(&self) -> bool {
        self.and_uncalled
    }

    fn terminal(&self, number: u8) -> Option<bool> {
        self.terminal.is_at(number)
    }

    fn parts(&self, path: &[u8], text: &[u8]) -> Arc<shell::File> {
        self.files.get(self.others, path, text)
    }

    fn machine(&self) -> Option<&'static str> {
        self.machine
    }
}

/// What `uname -m` puts out: a kernel that starts a first program with 64 bits is
/// for the same processor. One that is a script has a shell.
fn machine(tree: &Tree, first: &First) -> Option<&'static str> {
    let own = first.runs.as_deref().into_iter().chain([&b"/bin/sh"[..]]);
    own.filter_map(|path| {
        let mut head = [0; 20];
        let real = tree.resolve(path).ok()?;
        tree.open(&real).ok()?.read_exact_at(&mut head, 0).ok()?;
        uname_of(&head)
    })
    .next()
}

impl<'a> Reader<'a> {
    fn glob(&mut self, pattern: &[u8]) -> Vec<Vec<u8>> {
        let mut unseen = Vec::new();
        let mut found = self.tree.glob_while(pattern, &mut self.names, &mut unseen);
        self.lost(unseen);
        if self.is_up {
            let is_gone = |path: &[u8]| self.tree.told_by(path).is_some_and(|(_, gone)| gone);
            found.retain(|path| !is_gone(path));
        }
        found
    }

    /// What a file says. A directory is none to be read: `. "./$(basename x)"`
    /// is only a whole path once it runs. A kernel or an image may be of any
    /// size, and there is nothing to read in it.
    fn says(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        if let Some((real, meta)) = self.tree.stat(path) {
            if !meta.is_file() || (meta.size > SCRIPT_MAX && is_no_script(&self.head(&real))) {
                return None;
            }
        }
        let mut unseen = Vec::new();
        let says = self.tree.says(path, SCRIPT_MAX, &mut unseen);
        self.lost(unseen);
        says
    }

    /// What was not read costs an answer only when it is really started, and at
    /// the start.
    fn lost(&mut self, unseen: Vec<String>) {
        if !self.only_perhaps {
            let all = match self.when.is_of_the_start() {
                true => &mut self.found.unseen,
                false => &mut self.found.aside,
            };
            unseen.into_iter().for_each(|why| tell(all, why));
        }
    }

    /// Do something that is about what is started so.
    fn at<T>(&mut self, how: How, look: impl FnOnce(&mut Self) -> T) -> T {
        let before = (self.when, self.terminal);
        (self.when, self.terminal) = (how.when, how.terminal);
        let done = look(self);
        (self.when, self.terminal) = before;
        done
    }

    /// How a file begins.
    fn head(&self, real: &[u8]) -> Rc<[u8]> {
        if let Some(known) = self.heads.borrow().get(real) {
            return Rc::clone(known);
        }
        let head: Rc<[u8]> = match self.tree.written_then(real) {
            Some((_, text, _)) => text.into(),
            None => {
                let mut head = [0; 1024];
                let read = |file: crate::tree::Reading| file.read_at(&mut head, 0);
                let read = self.tree.open(real).and_then(read).unwrap_or(0);
                head[..read].into()
            }
        };
        self.heads
            .borrow_mut()
            .insert(real.to_vec(), Rc::clone(&head));
        head
    }

    /// The commands in a text of the file `by`.
    fn commands_in(&mut self, by: &[u8], text: &[u8], known: &mut Variables) -> Said {
        let said = self.read_as_shell(text, known);
        if !said.done.is_whole {
            self.not_read(by, "has more commands in it than are read");
        }
        if said.done.line_is_lost {
            self.found.asks_the_kernel.insert(by.to_vec());
        }
        said
    }

    /// The same, and whether these are all of them. In the text marks stand
    /// around what is not known.
    fn read_as_shell(&mut self, text: &[u8], known: &mut Variables) -> Said {
        self.text += text.len();
        if self.text > TEXT_MAX || self.commands > COMMANDS_MAX {
            return Said::default();
        }
        let (root, line) = (self.root.clone(), self.line.clone());
        let given = Given {
            text,
            root: &root,
            known,
            line: line.as_deref().filter(|_| root.is_empty()),
            machine: self.machine,
            in_general: self.in_general,
            and_uncalled: self.and_uncalled,
            terminal: self.terminal,
        };
        let done = self.earlier.again(self.of_the_disk, given, self.makes);
        let has_room = |done: &Done| done.steps <= self.steps && done.names <= self.names;
        let done = match done.filter(|(done, _)| has_room(done)) {
            Some((done, asked)) => {
                asked
                    .into_iter()
                    .for_each(|asked| self.tree.also_asked(asked));
                done
            }
            None => self.gone_through(given),
        };
        (self.names, self.steps) = (self.names - done.names, self.steps - done.steps);
        self.found.asked.0.extend(done.absent.keys().cloned());
        self.found.asked.1.extend(done.read_in.keys().cloned());
        self.lost(done.unseen.clone());
        self.commands += done.commands.len();
        known.clone_from(&done.known);
        // Those of two texts do not belong together.
        let pipes = self.pipes;
        self.pipes += done.pipes.iter().max().unwrap_or(&0);
        Said { done, pipes }
    }

    /// What comes of a text, for this time and for the next one.
    fn gone_through(&mut self, given: Given) -> Arc<Done> {
        let disk = OnDisk {
            tree: self.tree,
            root: given.root,
            makes: self.makes,
            absent: RefCell::default(),
            read_in: RefCell::default(),
            names: Cell::new(self.names),
            steps: Cell::new(self.steps),
            unseen: RefCell::default(),
            line: given.line,
            asks_for_the_line: Cell::default(),
            line_is_lost: Cell::default(),
            machine: given.machine,
            in_general: given.in_general,
            and_uncalled: given.and_uncalled,
            terminal: given.terminal,
            files: &self.earlier.files,
            others: self.of_the_disk.map(|earlier| &earlier.files),
        };
        let mut known = given.known.clone();
        let look = || shell::read(given.text, &mut known, Some(&disk));
        let ((commands, is_whole), asked) = self.tree.noting(look);
        let mut commands = shell::first_and_last(commands);
        let pipes = commands.iter_mut();
        let pipes = pipes.map(|one| std::mem::take(&mut one.pipe)).collect();
        let mut done = Done {
            commands: Vec::new(),
            pipes,
            is_whole,
            known,
            absent: disk.absent.take(),
            read_in: disk.read_in.take(),
            unseen: disk.unseen.take(),
            line: (disk.asks_for_the_line.get()).then(|| given.line.map(<[u8]>::to_vec)),
            line_is_lost: disk.line_is_lost.get(),
            names: self.names - disk.names.get(),
            steps: self.steps - disk.steps.get(),
        };
        // What ended because there was no more left of these would do more.
        let is_done = disk.steps.get() > 0 && disk.names.get() > 0;
        let commands = commands.into_iter();
        let known = |one| self.earlier.known(self.of_the_disk, one);
        done.commands = commands.map(known).collect();
        self.earlier.share(&mut done.known);
        let done = Arc::new(done);
        if is_done {
            self.earlier.keep(given, Arc::clone(&done), asked);
        }
        done
    }

    /// Whether a file that is not on the disk is not there either when the system
    /// starts, as far as is known by now: what it asks for is asked for again once
    /// more is known to be made.
    fn is_never_there(&mut self, path: &[u8]) -> bool {
        if Makes::is_open(path) || self.tree.unknown_later(path).is_some() {
            return false;
        }
        self.found.asked.0.insert(path.to_vec());
        !self.makes.can_make(path)
    }

    fn not_read(&mut self, path: &[u8], why: &str) {
        self.lost(vec![format!("`{}` {why}", shown(path))]);
    }

    /// What a path leads to for whoever is started now.
    fn stat(&self, path: &[u8]) -> Option<(Vec<u8>, Meta)> {
        let key = [&self.root[..], b"\0", path].concat();
        if let Some(known) = self.places.borrow().get(&key) {
            return known.clone();
        }
        let found = stat_below(self.tree, &self.root, path);
        self.places.borrow_mut().insert(key, found.clone());
        found
    }

    /// Look at something with paths that begin elsewhere.
    fn below(&mut self, root: &[u8], look: impl FnOnce(&mut Self)) {
        let inside = match root {
            b"" => Some(self.root.clone()),
            root => self
                .stat(root)
                .filter(|(_, meta)| meta.is_directory())
                .map(|(real, _)| real),
        };
        // Nothing can be started in a root that is not there.
        let Some(inside) = inside else {
            return;
        };
        let inside = if inside == b"/" { Vec::new() } else { inside };
        let before = std::mem::replace(&mut self.root, inside);
        look(self);
        self.root = before;
    }

    /// Where the program is that a word names.
    fn program(&mut self, word: &[u8], known: &Variables) -> Option<Vec<u8>> {
        let own = known.get(&b"PATH"[..]).map_or(&[][..], Vec::as_slice);
        let place = if word.contains(&b'/') { &[][..] } else { own };
        let key = ([&self.root[..], b":", place].concat(), word.to_vec());
        if let Some(found) = self.programs.get(&key) {
            return found.clone();
        }
        let starts = |path: &[u8]| {
            let (real, meta) = self.stat(path)?;
            meta.starts().then_some(real)
        };
        let is_none = word.is_empty() || word.starts_with(b"-");
        let found = if is_none || shell::is_only_of_the_shell(word) {
            None
        } else if word.starts_with(b"/") {
            starts(word)
        } else if word.contains(&b'/') {
            None
        } else {
            let own = place.split(|b| *b == b':').filter(|p| p.starts_with(b"/"));
            own.chain(COMMAND_PATH.iter().copied())
                .find_map(|path| starts(&join(path, word)))
        };
        self.programs.insert(key, found.clone());
        found
    }

    /// The path by which a program is started that a word names, where that is one
    /// from the root on: a link, or the place where it is looked for.
    fn by_which(&self, word: &[u8], known: &Variables) -> Option<Vec<u8>> {
        if word.contains(&b'/') {
            return word.starts_with(b"/").then(|| word.to_vec());
        }
        let own = known.get(&b"PATH"[..]).map_or(&[][..], Vec::as_slice);
        let own = own.split(|b| *b == b':').filter(|p| p.starts_with(b"/"));
        let mut all = own
            .chain(COMMAND_PATH.iter().copied())
            .map(|place| join(place, word));
        all.find(|path| self.stat(path).is_some_and(|(_, meta)| meta.starts()))
    }

    /// Whether a script asks for `$0`.
    fn goes_by_its_name(&mut self, real: &[u8]) -> bool {
        if let Some(is_so) = self.by_name.get(real) {
            return *is_so;
        }
        let text = self.says(real).unwrap_or_default();
        let is_so = [&b"$0"[..], b"${0"]
            .iter()
            .any(|own| text.windows(own.len()).any(|part| part == *own));
        self.by_name.insert(real.to_vec(), is_so);
        is_so
    }

    /// Put a command to those that are started. Gives back its program, and
    /// whether it keeps the rights of root.
    fn push(
        &mut self,
        by: &[u8],
        command: &Arc<Command>,
        how: How,
        known: &Variables,
    ) -> (Option<Vec<u8>>, bool) {
        let called = |word: &[u8], list: &[&str]| {
            let called = name(word);
            list.iter().any(|known| called == known.as_bytes())
        };
        let words: Vec<(usize, &Vec<u8>)> = command
            .words
            .iter()
            .enumerate()
            .filter(|(_, word)| !is_a_wrapper(name(word)) && shell::assigned(word).is_none())
            .collect();
        // Only a wrapper has other words in front of the program.
        let wrapped = words.len() < command.words.len();
        let most = if wrapped { words.len() } else { 1 };
        let are_names = match wrapped {
            true => are_names(&command.words),
            false => Vec::new(),
        };
        let words = words
            .into_iter()
            .filter(|(at, _)| are_names.get(*at) != Some(&true));
        let (mut program, mut own) = (None, None);
        for (at, word) in words.take(most) {
            // `cd /opt/x; ./run`
            let is_below = word.contains(&b'/') && !word.starts_with(b"/");
            let went = command.went.as_deref().filter(|_| is_below);
            let path = went.and_then(|went| whole(word, Some(went)));
            program = self.program(path.as_ref().unwrap_or(word), known);
            if program.is_some() {
                own = Some(word.clone());
                break;
            }
            // `busybox telnetd -l /bin/sh`: what stands behind is for that one.
            let before = at.checked_sub(1).map(|before| name(&command.words[before]));
            if before.is_some_and(is_many_in_one) {
                break;
            }
        }
        if program.is_none() {
            // Nothing on the disk is called `telnetd` then.
            let is_many = |word: &&Vec<u8>| is_many_in_one(name(word));
            let mut words = command.words.iter();
            let itself = words.find(|word| is_many(word) || !is_wrapped(word));
            let itself = itself.filter(is_many);
            program = itself.and_then(|word| self.program(word, known));
            own = itself.filter(|_| program.is_some()).cloned();
        }
        for word in command.words.iter().filter(|word| word.starts_with(b"LD_")) {
            self.assigned_in_front(by, word, "what it starts", Some(b"/"));
        }
        // What stands behind the program is for the program: `python3 -u x`.
        // Only this one is told about it in any order.
        let mut words = command.words.iter();
        let in_any_order = words.any(|word| name(word) == b"start-stop-daemon");
        let own = own.and_then(|own| command.words.iter().position(|word| *word == own));
        let for_it = command
            .words
            .iter()
            .position(|word| called(word, OTHER_USERS));
        let of_the_program = own.is_some_and(|own| for_it > Some(own)) && !in_any_order;
        let another = wrapped && !of_the_program && gives_up_root(&command.words);
        let as_root = how.as_root && !another;
        let is_nowhere = program.is_none() && self.is_nowhere(command, known);
        let one = Started {
            command: Arc::clone(command),
            by: by.to_vec(),
            only: how.only.map(|only| Arc::clone(&self.only[only.0])),
            pipe: command.pipe.wrapping_add(self.first_pipe),
            text: self.now,
            is_not_there: is_nowhere && !known.and_functions(),
            is_of_a_file_not_read: is_nowhere && known.and_functions(),
            program: program.clone(),
            at: own,
            root: self.root.clone(),
            as_root,
            when: how.when,
            only_if: how.only_if,
            uncalled: how.uncalled,
        };
        if how.only_if.is_some() {
            self.found.perhaps.push(one);
        } else {
            // `killall crond` starts none.
            let first = command.words.first();
            let only_speaks =
                starts::ends_it(&one) || first.is_some_and(|word| starts::only_speaks(word));
            let its = command.words.iter().chain(&program);
            for called in its
                .take(if only_speaks { 1 } else { usize::MAX })
                .map(|word| name(word))
            {
                if !self.called.contains(called) {
                    self.called.insert(called.to_vec());
                }
            }
            self.found.started.push(one);
        }
        (program, as_root)
    }

    /// Whether the program that a command names is nowhere: no function that was
    /// read, nothing that the shell does, and no file where commands are looked for.
    fn is_nowhere(&mut self, command: &Command, known: &Variables) -> bool {
        let words = match command.open.is_empty() {
            true => &command.words,
            false => &command.open,
        };
        let Some(own) = words.first().filter(|own| !own.contains(&MARK)) else {
            return false;
        };
        let is_own = |known: &&str| known.as_bytes() == own;
        let has_a_name = !own.is_empty() && !own.contains(&b'$') && !is_wrapped(own);
        let can_be_known = shell::is_of_the_shell(own) || OF_OPENWRT.iter().any(is_own);
        if !has_a_name || can_be_known || !self.root.is_empty() {
            return false;
        }
        let places = match own.contains(&b'/') {
            true => Vec::from_iter(whole(own, command.went.as_deref())),
            false => {
                let path = known.get(&b"PATH"[..]).map_or(&[][..], Vec::as_slice);
                let own_places = path.split(|b| *b == b':').filter(|place| !place.is_empty());
                let all = own_places.chain(COMMAND_PATH.iter().copied());
                all.map(|place| join(place, own)).collect()
            }
        };
        // Where programs are looked for and what makes them is as little known as
        // the functions, where a file was not read.
        let may_be = |path: &Vec<u8>| {
            let may_come = !path.starts_with(b"/")
                || path.contains(&b'$')
                || self.tree.unknown_later(path).is_some()
                || made_later(path)
                || self.makes.can_make(path);
            self.tree.stat(path).is_some() || (may_come && !known.and_functions())
        };
        !places.is_empty() && !places.iter().any(may_be) && !self.shell_has(own)
    }

    /// Some shells do what other programs do without looking for these: BusyBox
    /// has the names of all it can do in it.
    fn shell_has(&mut self, own: &[u8]) -> bool {
        if !self.shell_takes_all {
            return false;
        }
        /// No program has a longer name.
        const LONGEST: usize = 64;
        let names = self.applets.get_or_insert_with(|| {
            let shell = self.tree.says(b"/bin/sh", SCRIPT_MAX, &mut Vec::new());
            let text = shell.unwrap_or_default();
            // Whole texts, each between two that end.
            let mut all: Vec<&[u8]> = text.split(|b| *b == 0).skip(1).collect();
            all.pop();
            let is_name = |one: &&[u8]| {
                (1..=LONGEST).contains(&one.len()) && one.iter().all(u8::is_ascii_graphic)
            };
            all.into_iter()
                .filter(is_name)
                .map(<[u8]>::to_vec)
                .collect()
        });
        names.contains(own)
    }

    /// Everything a line of shell starts.
    fn line(&mut self, by: &[u8], line: &[u8], how: How, known: &mut Variables, deep: usize) {
        self.line_told(by, line, None, how, known, deep);
    }

    /// The same for one that is run each time, and `so` says why it is not told
    /// the same: [`Command::only_so`].
    fn line_told(
        &mut self,
        by: &[u8],
        line: &[u8],
        so: Option<Arc<str>>,
        how: How,
        known: &mut Variables,
        deep: usize,
    ) {
        self.at(how, |reader| {
            let mut said = reader.commands_in(by, line, known);
            if let Some(so) = so {
                let commands = said.done.commands.iter().map(|command| {
                    let mut command = Command::clone(command);
                    command.only_so.get_or_insert_with(|| Arc::clone(&so));
                    Arc::new(command)
                });
                said.done = Arc::new(Done {
                    commands: commands.collect(),
                    pipes: said.done.pipes.clone(),
                    ..Done::default()
                });
            }
            reader.all(by, &said, how, known, deep);
        });
    }

    /// The commands of one text, with what one of them is given by another.
    fn all(&mut self, by: &[u8], said: &Said, how: How, known: &mut Variables, deep: usize) {
        self.texts += 1;
        let before = std::mem::replace(&mut self.now, self.texts);
        let first_pipe = self.first_pipe;
        for (command, pipe) in said.done.commands.iter().zip(&said.done.pipes) {
            self.first_pipe = said.pipes + pipe;
            self.command(by, command, how, known, deep);
        }
        (self.now, self.first_pipe) = (before, first_pipe);
        self.what_is_said(by, &said.done.commands, how, known, deep);
    }

    /// `echo 'x' | sh`, `echo x | at now`: what is said is done.
    fn what_is_said(
        &mut self,
        by: &[u8],
        commands: &[Arc<Command>],
        how: How,
        known: &Variables,
        deep: usize,
    ) {
        let reads = |command: &Arc<Command>| {
            let own = command.words.iter().find(|word| !is_wrapped(word));
            let called = own.map(|word| name(word)).unwrap_or_default();
            // Its own text was read with the script.
            (does_what_it_reads(&command.words) && command.reads.is_empty())
                || [&b"at"[..], b"batch"].contains(&called)
        };
        if deep % SCRIPT >= SHELLS_DEEP || !commands.iter().any(reads) {
            return;
        }
        let one = |command: &Arc<Command>| Started {
            command: Arc::clone(command),
            only: command.only.clone(),
            by: command.by.as_deref().unwrap_or(by).to_vec(),
            ..Started::default()
        };
        let started: Vec<Started> = commands.iter().map(one).collect();
        let (all, mut work) = (All::of(&started), Work::of(WORK_MAX, self.tree));
        let mut texts = Vec::new();
        for (index, command) in commands.iter().enumerate() {
            if reads(command) && (all.is_given(index) || command.of_file.is_some()) {
                let text = work.input(&all, index, 0);
                // What another program of this system says stands on no disk.
                let here = index.checked_sub(1).map(|at| &commands[at].words[..]);
                match text.is_none() && here.is_some_and(asks_a_program_here) {
                    true => tell(
                        &mut self.found.elsewhere,
                        format!(
                            "`{}` does what another program of this system says to it",
                            shown(command.by.as_deref().unwrap_or(by))
                        ),
                    ),
                    false => texts.push((command, text)),
                }
            }
            let _ = work.command(&started[index], &all, index);
        }
        for (command, text) in texts {
            let by = command.by.as_deref().unwrap_or(by).to_vec();
            let how = self.in_a_branch(how, command);
            let Some(text) = text else {
                let why = "gives a shell something to do that is not known here";
                self.not_read(&by, why);
                continue;
            };
            let known = known.for_another();
            let words = known.words();
            let mut known = known.given(words, command.went.clone());
            let said = self.commands_in(&by, &text, &mut known);
            self.all(&by, &said, how, &mut known, deep + 1);
        }
    }

    /// The same for something in a branch of its script.
    fn in_a_branch(&mut self, how: How, command: &Command) -> How {
        let how = How {
            uncalled: how.uncalled || command.function.is_some(),
            ..how
        };
        let Some(only) = &command.only else {
            return how;
        };
        if self.only.last() != Some(only) {
            self.only.push(Arc::clone(only));
        }
        How {
            only: Some(Only(self.only.len() - 1)),
            ..how
        }
    }

    fn command(
        &mut self,
        by: &[u8],
        command: &Arc<Command>,
        how: How,
        known: &mut Variables,
        deep: usize,
    ) {
        let by = command.by.as_deref().unwrap_or(by);
        let how = self.in_a_branch(how, command);
        let words = &command.words;
        let in_front = words.iter().take_while(|word| is_wrapped(word));
        // `env x=1 y`
        let in_front = in_front.filter_map(|word| Some((shell::assigned(word)?, word)));
        let in_front = in_front.map(|(sign, word)| {
            let value = match command.open.is_empty() {
                true => word[sign + 1..].to_vec(),
                false => [&[MARK][..], &word[sign + 1..], &[MARK]].concat(),
            };
            (word[..sign].to_vec(), value)
        });
        let sets: Vec<(Vec<u8>, Vec<u8>)> = command.sets.iter().cloned().chain(in_front).collect();
        let mut own = (!sets.is_empty()).then(|| known.clone());
        let known = match &mut own {
            None => known,
            Some(own) => {
                own.are_given(&sets);
                own
            }
        };
        let (program, as_root) = self.push(by, command, how, known);
        self.instance_of_procd(by, command, how, known);
        let how = How { as_root, ..how };
        let own = words.iter().position(|word| !is_wrapped(word));
        if let Some(at) = words.iter().position(|word| name(word) == b"chroot") {
            let mut rest = words[at + 1..]
                .iter()
                .skip_while(|word| word.starts_with(b"-"));
            if let (Some(root), true) = (rest.next(), deep % SCRIPT < SHELLS_DEEP) {
                let inner = Command {
                    words: rest.cloned().collect(),
                    pipe: command.pipe,
                    went: Some(b"/".to_vec()),
                    ..Command::default()
                };
                let inner = Arc::new(inner);
                let inside = |reader: &mut Self| reader.command(by, &inner, how, known, deep + 1);
                self.below(root, inside);
                return;
            }
        }
        if let Some(own) = own {
            self.by_name(by, (command, own), how, known, deep);
        }
        let (code, script) = told(words);
        match code {
            Some(_) if deep % SCRIPT >= SHELLS_DEEP => {
                self.not_read(by, "starts shells in shells more deeply than is read");
            }
            Some(code) => {
                // The word behind it is the name of that shell.
                let given = words_behind(command, code, 1);
                let known = self.handed_on(by, known);
                let mut known = known.given(given, command.went.clone());
                self.line(by, code, how, &mut known, deep + 1);
            }
            None => {
                if let Some(script) = script {
                    let path = whole(script, command.went.as_deref());
                    let path = path.as_ref().unwrap_or(script);
                    let told = Told {
                        words: words_behind(command, script, 0),
                        is_by_this_path: script.starts_with(b"/"),
                        is_by_itself: self.stat(path).is_some_and(|(real, _)| real == by),
                        went: command.went.clone(),
                        to_read: true,
                        is_a_part: false,
                    };
                    self.go_through(path, how, known, told, deep + 1);
                }
            }
        }
        if let Some(program) = program {
            let inside = program[self.root.len()..].to_vec();
            // `flock /run/own /usr/bin/own x`: the one that is this file, and not one
            // that is only called like it.
            let is_it = |word: &&Vec<u8>| self.program(word, known).as_ref() == Some(&program);
            let own = words.iter().find(is_it);
            let own = own.or_else(|| words.iter().find(|word| name(word) == name(&inside)));
            let own = own.cloned();
            let from = own.as_deref().and_then(|own| self.by_which(own, known));
            let told = Told {
                words: own.map_or(Words::unknown(), |own| words_behind(command, &own, 0)),
                is_by_this_path: from.is_some(),
                is_by_itself: program == by,
                went: command.went.clone(),
                to_read: false,
                is_a_part: false,
            };
            let path = from.as_ref().unwrap_or(&inside);
            self.go_through(path, how, known, told, deep + 1);
        }
        for path in &command.to {
            let setting = match &path[..] {
                b"/sys/kernel/uevent_helper" => Some(&b"kernel/hotplug"[..]),
                path if name(path) == hooks::FOR_GROUPS => Some(hooks::FOR_GROUPS),
                path => path.strip_prefix(b"/proc/sys/"),
            };
            if let Some(setting) = setting {
                self.kernel_setting(by, setting, &spoken(command), how);
            }
        }
    }

    /// procd starts what an instance is told to run by way of `/sbin/ujail`
    /// where that is on the disk and the script asks for a jail.
    fn instance_of_procd(
        &mut self,
        by: &[u8],
        command: &Arc<Command>,
        how: How,
        known: &Variables,
    ) {
        const JAIL: &[u8] = b"/sbin/ujail";
        match command.words.iter().map(Vec::as_slice).collect::<Vec<_>>()[..] {
            [b"procd_open_instance", ..] => self.instance = Instance::default(),
            [b"procd_set_param", b"command", ref words @ ..] => {
                self.instance.runs = words.iter().map(|word| word.to_vec()).collect();
            }
            [b"procd_append_param", b"command", ref words @ ..] => {
                let more = words.iter().map(|word| word.to_vec());
                self.instance.runs.extend(more);
            }
            [b"procd_add_jail", called, ..] => self.instance.jail = Some(called.to_vec()),
            [b"procd_close_instance", ..] | [b"procd_add_jail_mount", ..] => {}
            _ => return,
        }
        let own = &mut self.instance;
        if own.runs.is_empty() || own.jail.is_none() || self.tree.stat(JAIL).is_none() {
            return;
        }
        let Instance { runs, jail } = std::mem::take(own);
        let mut words = vec![JAIL.to_vec(), b"-n".to_vec()];
        words.extend(jail);
        words.push(b"--".to_vec());
        words.extend(runs);
        self.pipes += 1;
        let jailed = Command {
            words,
            pipe: self.pipes,
            went: Some(b"/".to_vec()),
            ..Command::default()
        };
        self.push(by, &Arc::new(jailed), how, known);
    }

    /// The commands of a shell that start what another file says.
    fn by_name(
        &mut self,
        by: &[u8],
        (command, own): (&Command, usize),
        how: How,
        known: &mut Variables,
        deep: usize,
    ) {
        let (first, rest) = (&command.words[own], &command.words[own + 1..]);
        match name(first) {
            b"." | b"source" => {
                if let Some(real) = &command.file {
                    self.is_read(real, how);
                    let given = command.given.clone().unwrap_or_else(Words::unknown);
                    let before = self.seen.entry((real.clone(), None, given)).or_default();
                    before.push(how.weight());
                } else if let Some(path) = rest.first() {
                    let path = whole(path, command.went.as_deref()).unwrap_or(path.clone());
                    self.script_for_a_shell(&path, how, known, deep + 1);
                }
            }
            b"run-parts" => {
                // `cd /etc/own; run-parts parts`
                let whole_one = rest.iter().rfind(|word| word.starts_with(b"/"));
                let own = rest.iter().rfind(|word| !word.starts_with(b"-"));
                let directory = whole_one.or(own);
                let directory = directory.and_then(|own| whole(own, command.went.as_deref()));
                if let Some(directory) = directory {
                    let all = [&self.root[..], &directory, b"/*"].concat();
                    // `run-parts --arg=start -a x dir`
                    let mut given = Vec::new();
                    for (index, word) in rest.iter().enumerate() {
                        let before = index.checked_sub(1).map(|at| &rest[at][..]);
                        given.extend(match before {
                            Some(b"-a") => Some(word.clone()),
                            _ => word.strip_prefix(b"--arg=").map(<[u8]>::to_vec),
                        });
                    }
                    let words = Words::of(given.into_iter().map(|word| (word, true, true)));
                    // `for x in $(run-parts --list --regex '\.sh$' dir); do . $x; done`:
                    // it only says which there are, for a shell to read them.
                    let lists = rest.iter().any(|word| word == b"--list" || word == b"-l");
                    let end = named_by(rest);
                    for path in self.glob(&all) {
                        // It leaves out what may not be started.
                        let meta = self.tree.stat(&path).map(|(_, meta)| meta);
                        if !meta.is_some_and(|meta| meta.starts() || lists) || !path.ends_with(end)
                        {
                            continue;
                        }
                        let told = Told {
                            words: words.clone(),
                            is_by_this_path: !lists,
                            is_by_itself: false,
                            went: command.went.clone(),
                            to_read: lists,
                            is_a_part: false,
                        };
                        let path = &path[self.root.len()..];
                        self.go_through(path, how, known, told, deep + 1);
                    }
                }
            }
            b"systemctl" | b"deb-systemd-helper" | b"deb-systemd-invoke" => {
                self.systemctl(by, with_marks(command, own), how);
            }
            b"update-rc.d" | b"insserv" | b"chkconfig" | b"rc-update" => {
                match switched_on(name(first), with_marks(command, own)) {
                    None => {}
                    Some(service) if service.contains(&MARK) || service.is_empty() => {
                        self.not_read(by, SWITCHES);
                    }
                    Some(service) => {
                        let words = [service.to_vec(), b"start".to_vec()];
                        self.service(&words, service, how, known, deep);
                    }
                }
            }
            b"service" | b"invoke-rc.d" | b"rc-service" => {
                if let Some(service) = rest.iter().find(|word| !word.starts_with(b"-")) {
                    self.service(&command.words, service, how, known, deep);
                }
            }
            b"openrc" | b"rc" | b"openrc-init" => self.open_rc(),
            b"need" | b"want" if self.found.ways.contains(&Way::OpenRc) => {
                for service in rest {
                    self.wanted_by_open_rc(service, how);
                }
            }
            b"echo" | b"printf" => {}
            // Who it is that these log in may only be known when the system runs.
            b"agetty" | b"getty" | b"mingetty" | b"login" => {
                let rest = with_marks(command, own);
                self.of_a_daemon(name(first), rest, how, known, deep);
            }
            called => self.of_a_daemon(called, rest, how, known, deep),
        }
    }

    /// `service x start`: where there is a unit of that name systemd is asked for
    /// it, and else the script is run with the words behind it.
    fn service(
        &mut self,
        words: &[Vec<u8>],
        service: &[u8],
        how: How,
        known: &Variables,
        deep: usize,
    ) {
        let unit = with_kind(service);
        // One that is switched off is there as well: then nothing is started.
        let has_a_unit = |units: &Rc<Units>| units.has(&unit);
        let has_a_unit = self.units.as_ref().is_some_and(has_a_unit);
        self.ask(unit, how);
        if has_a_unit {
            return;
        }
        let at = words.iter().position(|word| word == service);
        let rest = at.map(|at| &words[at + 1..]).unwrap_or_default();
        let rest = rest.iter().map(|word| (word.clone(), false, true));
        let told = Told {
            words: Words::of(rest),
            is_by_this_path: true,
            is_by_itself: false,
            went: Some(b"/".to_vec()),
            to_read: false,
            is_a_part: false,
        };
        let path = join(b"/etc/init.d", service);
        self.go_through(&path, how, known, told, deep + 1);
    }

    /// `systemctl start x`, and `systemctl enable x` for the next start. Nobody
    /// hears it where another program is the first one.
    fn systemctl(&mut self, by: &[u8], words: &[Vec<u8>], how: How) {
        if self.units.is_none() {
            return;
        }
        let mut plain = words.iter().filter(|word| !word.starts_with(b"-"));
        let Some(verb) = plain.next() else {
            return;
        };
        let now = words.iter().any(|word| word == b"--now");
        let starts = [
            &b"start"[..],
            b"restart",
            b"reload-or-restart",
            b"isolate",
            b"condrestart",
            b"try-restart",
        ];
        let switches = [&b"enable"[..], b"reenable"];
        let only_now = [&b"preset"[..], b"unmask"];
        let of_somebody = words
            .iter()
            .any(|word| word == b"--user" || word == b"--global");
        let link = |at: &[u8], to: &[u8]| Written {
            path: join(b"/etc/systemd/system", at),
            by: by.to_vec(),
            when: how.when,
            what: Some(What::Link(to.to_vec())),
        };
        let is_open = |unit: &&Vec<u8>| unit.contains(&MARK);
        match &verb[..] {
            verb if switches.contains(&verb) && !of_somebody => {
                let all: Vec<&Vec<u8>> = plain.collect();
                // `systemctl enable $x`
                if all.is_empty() || all.iter().any(is_open) {
                    self.not_read(by, SWITCHES);
                }
                for unit in all.into_iter().filter(|unit| !is_open(unit)) {
                    // By its path a unit gets among the others.
                    let own = unit.starts_with(b"/") && how.only_if.is_none();
                    let new = own.then(|| link(name(unit), unit));
                    self.found.written.extend(new);
                    self.ask(with_kind(name(unit)), how);
                }
            }
            verb if starts.contains(&verb) || (now && only_now.contains(&verb)) => {
                for unit in plain {
                    if is_open(&unit) && !of_somebody {
                        let which = match &unmarked(unit)[..] {
                            [] => "a unit".to_string(),
                            word => format!("the unit `{}`", shown(word)),
                        };
                        let says = format!(
                            "`{}` starts {which}, and nothing here says which one that is",
                            shown(by),
                        );
                        tell(&mut self.found.elsewhere, says);
                    }
                    self.ask(with_kind(name(unit)), how);
                }
            }
            b"add-wants" | b"add-requires" => {
                for unit in plain.skip(1) {
                    self.ask(with_kind(name(unit)), how);
                }
            }
            b"set-default" if how.only_if.is_none() => {
                if let Some(target) = plain.next().filter(|unit| !is_open(unit)) {
                    let to = [b"/usr/lib/systemd/system/", name(target)].concat();
                    self.found.written.push(link(b"default.target", &to));
                }
            }
            _ => {}
        }
    }

    /// Read a script that runs, unless it is none or was read already.
    fn script(&mut self, path: &[u8], how: How, given: &Variables, deep: usize) {
        self.go_through(path, how, given, Told::of(given, false), deep);
    }

    /// The same for one that a shell is told to read, whatever is in it.
    fn script_for_a_shell(&mut self, path: &[u8], how: How, given: &Variables, deep: usize) {
        self.go_through(path, how, given, Told::of(given, true), deep);
    }

    fn go_through(&mut self, path: &[u8], how: How, given: &Variables, told: Told, deep: usize) {
        self.at(how, |reader| {
            reader.goes_through(path, how, given, told, deep)
        });
    }

    fn goes_through(&mut self, path: &[u8], how: How, given: &Variables, told: Told, deep: usize) {
        let Told {
            mut words,
            is_by_this_path,
            is_by_itself,
            went,
            to_read,
            is_a_part,
        } = told;
        let Some((real, meta)) = self.stat(path) else {
            // It is a file only then: this tells.
            self.says(&[&self.root[..], path].concat());
            return;
        };
        if !meta.is_file() || self.is_a_program(&real) {
            return;
        }
        // Where there is too much to go through all of it so closely, this ends
        // sooner for what is not on the way up.
        let is_aside = !how.when.on_the_way_up() && deep / SCRIPT >= FAR;
        if how.is_far || (is_aside && self.earlier.in_general) {
            self.far.insert(real);
            return;
        }
        let how = How {
            is_far: how.uncalled,
            ..how
        };
        // By way of a link it has another name, and may do something else.
        let itself = &real[self.root.len()..];
        let is_another = is_by_this_path && !is_a_part && path != itself;
        let another = (is_another && self.goes_by_its_name(&real)).then(|| path.to_vec());
        let itself = (
            Arc::from(another.as_deref().unwrap_or(itself)),
            is_by_this_path,
        );
        let mut key = (real.clone(), another, words.clone());
        let in_general = self.earlier.is_general(meta.size);
        let mut is_for_any = false;
        let weight = how.weight();
        let is_known = |reader: &Self, key: &Seen| {
            let mut before = reader.seen.get(key).into_iter().flatten();
            before.any(|before| before | weight == *before)
        };
        if is_known(self, &key) {
            return;
        }
        // What it is given at another time is counted by itself.
        let of_this_time = |before: &u8| (before ^ weight) & UP == 0;
        let mut before = self.seen.get(&key).into_iter().flatten();
        if !before.any(of_this_time) {
            // With many different ones it counts as if nobody knew them, but for the
            // first one of each: what a script does goes by that one mostly.
            let own = self.given.entry(real.clone()).or_default();
            is_for_any = own.has_enough(how.when, in_general, deep / SCRIPT);
            own.by_itself += usize::from(is_by_itself);
            let has_enough = self.is_again || own.by_itself > BY_ITSELF;
            is_for_any |= is_by_itself && has_enough;
            if is_for_any {
                let first = words.of_the_first();
                let first = first.filter(|first| own.takes_the_first(first, how.when));
                words = first.unwrap_or_else(Words::unknown);
                key.2 = words.clone();
            }
        }
        if is_known(self, &key) {
            return;
        }
        // No script anybody wrote begins with a zero byte: what is large is a
        // kernel or an image.
        let no_script = is_no_script(&self.head(&real));
        let tried = to_read || (self.shell_takes_all && meta.size < 1024 * 1024);
        if no_script && !tried {
            return;
        }
        let deep = (deep / SCRIPT + 1) * SCRIPT;
        if deep / SCRIPT > DEEP || self.seen.len() > SCRIPTS_MAX {
            self.not_read(&real, "is started by way of too many others to be read");
            return;
        }
        self.seen.entry(key).or_default().push(weight);
        let Some(mut bytes) = self.says(&real) else {
            return;
        };
        bytes.retain(|b| *b != 0);
        match text_for(&bytes) {
            Text::ForAShell => {}
            Text::ForAnother => {
                if how.as_root && how.only_if.is_none() {
                    self.found.by_root.insert(real.clone());
                }
                self.found.other_scripts.insert(real, how);
                return;
            }
        }
        if no_script {
            // There may be nothing in it but the bytes of an image: that these
            // are too many is no loss.
            let mut known = self.handed_on(&real, given).given(words, went);
            let said = self.read_as_shell(&bytes, &mut known);
            self.all(&real, &said, how, &mut known, deep);
            return;
        }
        self.is_read(&real, how);
        let mut known = match is_for_any {
            true => given.of_anybody(),
            false => self.handed_on(&real, given),
        };
        if given.are_all() && !is_for_any {
            known = known.only_these();
        }
        // `#!/bin/sh /etc/rc.common`: a script of its own, for all of these.
        let first = bytes.split(|b| *b == b'\n').next().unwrap_or_default();
        let first = first.strip_prefix(b"#!").unwrap_or_default();
        let first = first.split(|b| b.is_ascii_whitespace());
        let first: Vec<&[u8]> = first.filter(|word| word.starts_with(b"/")).collect();
        for frame in &first {
            let told = Told {
                words: Words::unknown(),
                is_by_this_path: true,
                is_by_itself: false,
                went: went.clone(),
                to_read: true,
                is_a_part: false,
            };
            self.go_through(frame, how, given, told, deep);
        }
        let is_openrc = |word: &&[u8]| [&b"openrc-run"[..], b"runscript"].contains(&name(word));
        let of_openrc = first.iter().any(is_openrc).then_some(how);
        self.settings_of(path, of_openrc, &mut known, deep);
        // With a frame it is the name of that one.
        let has_a_frame = of_openrc.is_some() || first.len() > 1;
        let itself = match is_a_part {
            true => given.is_called(),
            false => (!has_a_frame).then_some(itself),
        };
        let mut known = known.given(words, went).called(itself);
        if !bytes.starts_with(b"#!") || (is_a_part && given.and_functions()) {
            known = known.of_a_part();
        }
        let before = self.steps;
        let outer = (self.in_general, self.and_uncalled);
        let own = self.given.entry(real.clone()).or_default();
        (self.in_general, self.and_uncalled) = (in_general, own.and_uncalled(weight));
        let said = self.commands_in(&real, &bytes, &mut known);
        (self.in_general, self.and_uncalled) = outer;
        self.given.entry(real.clone()).or_default().cost += before - self.steps;
        self.set_in_front(&real, &known, given);
        let before = std::mem::replace(&mut self.is_again, is_by_itself);
        self.all(&real, &said, how, &mut known, deep);
        self.is_again = before;
        // OpenRC's scripts only name the program. Branches of them can name
        // others, and tell it something else.
        let mut lines: Vec<(Vec<u8>, Option<String>, Option<String>)> = Vec::new();
        let mut programs = known.each(b"command");
        programs.retain(|program| !program.is_empty());
        for program in &programs {
            let is_one = programs.len() < 2;
            let only = || format!("only where `$command` is `{}`", shown(&unmarked(program)));
            lines.push((program.clone(), (!is_one).then(only), None));
        }
        for more in [&b"command_args"[..], b"command_args_background"] {
            /// Nobody has more ways to start one service.
            const MOST: usize = 32;
            let values = known.each(more);
            if values.is_empty() {
                continue;
            }
            let is_one = values.len() < 2;
            let with = |(line, only, so): &(Vec<u8>, Option<String>, Option<String>)| {
                let all = values.iter().map(|value| {
                    let value_is = shown(&unmarked(value));
                    let says = || format!("only where `${}` is `{value_is}`", shown(more));
                    let so = so.clone().or_else(|| (!is_one).then(says));
                    ([&line[..], b" ", value].concat(), only.clone(), so)
                });
                all.collect::<Vec<_>>()
            };
            lines = lines.iter().flat_map(with).take(MOST).collect();
        }
        let user = known
            .get(&b"command_user"[..])
            .is_some_and(|user| !user.starts_with(b"root"));
        let how = How {
            as_root: how.as_root && !user,
            ..how
        };
        for (line, only, so) in lines {
            let branch = Command {
                only: only.map(Arc::from),
                ..Command::default()
            };
            let how = self.in_a_branch(how, &branch);
            let so = so.map(Arc::from);
            self.line_told(&real, &line, so, how, &mut known, deep + 1);
        }
    }

    /// A script that runs.
    fn is_read(&mut self, real: &[u8], how: How) {
        if how == How::root() {
            self.certain.insert(real.to_vec());
        }
        if how.only_if.is_none() {
            self.found.scripts.insert(real.to_vec());
            if how.as_root {
                self.found.by_root.insert(real.to_vec());
            }
        }
    }

    /// The variables a script gets from whoever starts it.
    fn handed_on(&mut self, to: &[u8], given: &Variables) -> Variables {
        /// Scripts have some dozens. Each one gets a copy, and so much can
        /// all of them have together.
        const MOST: usize = 256 * 1024;
        const OF_ALL: usize = 64 * 1024 * 1024;
        let size = given.size();
        self.handed += size;
        if size > MOST || self.handed > OF_ALL {
            self.not_read(to, "gets more settings from what starts it than are read");
            return Variables::new();
        }
        let mut known = given.for_another();
        // These are about the other script.
        for own in [
            &b"command"[..],
            b"command_args",
            b"command_args_background",
            b"command_user",
        ] {
            known.remove(own);
        }
        known
    }

    /// Whether a file begins like a compiled program: these can be of any
    /// size, and there is nothing to read in them.
    fn is_a_program(&self, real: &[u8]) -> bool {
        self.head(real).starts_with(crate::elf::MAGIC)
    }

    /// The variables OpenRC and Debian give to an init script.
    /// Whatever stands in those that OpenRC reads in is run by that.
    fn settings_of(
        &mut self,
        script: &[u8],
        of_openrc: Option<How>,
        known: &mut Variables,
        deep: usize,
    ) {
        let called = name(script);
        // `S20ssh` and `K01ssh` are links to `ssh`.
        let plain = called
            .strip_prefix(b"S")
            .map(|rest| rest.trim_ascii_start())
            .map(|rest| &rest[rest.iter().take_while(|b| b.is_ascii_digit()).count()..])
            .unwrap_or(called);
        known.insert(b"RC_SVCNAME".to_vec(), plain.to_vec());
        for directory in [&b"/etc/conf.d"[..], b"/etc/default"] {
            let path = join(directory, plain);
            let Some(bytes) = self.says(&path) else {
                continue;
            };
            let said = self.commands_in(&path, &bytes, known);
            if let Some(how) = of_openrc.filter(|_| directory == b"/etc/conf.d") {
                self.all(&path, &said, how, &mut known.clone(), deep);
            }
        }
    }

    /// What the first program is known to read, and what it says itself.
    fn begin(&mut self, first: &First) {
        let Some(real) = &first.runs else {
            // Without a first program nobody knows which way it would have been.
            self.begin_units();
            self.inittab(false);
            self.scripts();
            self.open_rc();
            self.supervised();
            self.dinit();
            return;
        };
        if let Some(init) = first.init {
            self.ways_of(init);
            return;
        }
        self.script(real, How::root(), &Variables::at_the_root(), 0);
        self.told_to_a_shell(first);
        // A script can make the system ready and hand over to one that is known.
        let handed = self.found.started.iter().find_map(|one| {
            let names: Vec<&[u8]> = one.words.iter().map(|word| name(word)).collect();
            let mut pairs = names.windows(2);
            if pairs.any(|two| is_many_in_one(two[0]) && two[1] == b"init") {
                return Some(Init::Busybox);
            }
            let as_init = names.contains(&&b"init"[..]);
            Init::of(self.tree, one.program.as_deref()?, as_init)
        });
        if let Some(init) = handed {
            self.ways_of(init);
        } else if first.mentions(self.tree, b"s6-") {
            self.ways_of(Init::S6);
        } else {
            self.found.unknown = !self.found.scripts.contains(real);
        }
    }

    fn ways_of(&mut self, init: Init) {
        // Those it starts by itself: this stands in no file.
        let by = self.found.first.runs.clone().unwrap_or_default();
        for (_, program) in BY_THEMSELVES.iter().filter(|(own, _)| *own == init) {
            let found = self.program(program.as_bytes(), &Variables::new());
            if found.is_some_and(|found| found != by) {
                self.words(&by, vec![program.as_bytes().to_vec()], 0, How::root());
            }
        }
        match init {
            Init::Systemd => {
                self.begin_units();
                self.scripts();
            }
            Init::Busybox => {
                self.inittab(true);
                self.scripts();
            }
            Init::SysV => {
                self.inittab(false);
                self.scripts();
            }
            Init::Procd => {
                self.inittab(false);
                self.scripts();
                self.open_wrt();
            }
            Init::OpenRc => self.open_rc(),
            Init::Runit | Init::S6 => self.supervised(),
            Init::Dinit => self.dinit(),
            Init::Finit => {
                self.finit();
                self.scripts();
            }
            Init::Upstart => {
                self.upstart();
                self.scripts();
            }
        }
    }

    /// Go on with what was found until nothing new comes of it.
    fn follow(&mut self) {
        self.go_on();
        self.credentials();
        self.ignition();
        self.asked_at_the_console();
        self.go_on();
        self.profiles_of_logins();
        self.go_on();
        self.only_perhaps = true;
        self.hooks_nobody_reads();
        let Some(units) = self.units.clone() else {
            return;
        };
        for (unit, how) in std::mem::take(&mut self.perhaps) {
            let mut walk = self.found.units.also();
            walk.ask(unit, how.when);
            for unit in walk.go_on(&units) {
                self.unit(&units, &unit, how.only_if, None);
            }
        }
    }

    /// Until nothing new is started.
    fn go_on(&mut self) {
        loop {
            let before = (self.found.started.len(), self.done.len());
            self.go_on_with_units();
            self.hooks();
            if (self.found.started.len(), self.done.len()) == before {
                break;
            }
        }
    }

    /// Start a unit that something else than another unit asks for.
    fn ask(&mut self, unit: Vec<u8>, how: How) {
        match how.only_if {
            None => self.found.units.ask_where(unit, how.when, how.only),
            Some(_) => self.perhaps.push((unit, how)),
        }
    }

    fn begin_units(&mut self) {
        let Some(mut units) = Units::of(self.tree) else {
            return;
        };
        self.found.ways.insert(Way::Units);
        units.told = self.found.kernel_line.words_for_sure();
        // What they allow is written down as links in `/etc`.
        if units.told.as_ref().is_some_and(|told| is_read_only(told)) {
            let only = "only by a preset at the first start, where `/etc` can be written to by \
                        then: the kernel is not told `rw`";
            self.only.push(only.into());
            units.only_by_preset = Some(Only(self.only.len() - 1));
        }
        units.defaults = self.in_front_of_units();
        let run = self.told_to_systemd(&mut units);
        let units = Rc::new(units);
        self.units = Some(Rc::clone(&units));
        self.run_from_the_line(&units, &run);
        self.generators();
        self.go_on_with_units();
        self.units_of_users();
    }

    fn go_on_with_units(&mut self) {
        let Some(units) = self.units.clone() else {
            return;
        };
        loop {
            let mut walk = std::mem::take(&mut self.found.units);
            let new = walk.go_on(&units);
            self.found.units = walk;
            if new.is_empty() {
                break;
            }
            for unit in &new {
                self.unit(&units, unit, None, None);
            }
        }
    }

    /// The commands of a unit. A user's own systemd has only his rights.
    fn unit(
        &mut self,
        units: &Units,
        unit: &systemd::Unit,
        only_if: Option<&'static str>,
        user: Option<bool>,
    ) {
        let given = units.given(unit);
        self.in_front_of(unit, &given);
        let mut known = units.variables(&given);
        if user.is_none() && units.says_all(unit, &mut |path| self.is_never_there(path)) {
            known = known.of_a_service();
            let given = self.makes.made.given.iter();
            given.for_each(|name| known.may_have(name));
        }
        if let Some(image) = unit.image().filter(|_| only_if.is_none()) {
            let says = format!(
                "`{}` runs in the image `{}` instead of this system, and what is in that was not \
                 looked at",
                shown(&unit.path),
                shown(image)
            );
            tell(&mut self.found.elsewhere, says);
        }
        let joined = unit.joined();
        let by_root = user.unwrap_or(true);
        for exec in units.execs(unit, &known) {
            self.pipes += 1;
            let mut command = Command {
                words: exec.words,
                open: exec.open,
                pipe: self.pipes,
                ..joined.clone()
            };
            let how = How {
                as_root: by_root && exec.as_root,
                when: exec.when,
                terminal: unit.terminal(),
                only_if,
                only: unit.only,
                uncalled: false,
                is_far: false,
            };
            if how.as_root && only_if.is_none() {
                self.around(unit);
            }
            if let Some(path) = exec.path {
                known.insert(b"PATH".to_vec(), path);
            }
            // systemd opens the files, before it gives up a right or goes into
            // another root: then that is like `{ x; } > y`.
            let own = how.as_root && exec.root.is_empty();
            let files = (!own && !command.to.is_empty()).then(|| Command {
                before: vec![Joint::Into],
                pipe: command.pipe,
                away: std::mem::take(&mut command.away),
                to: std::mem::take(&mut command.to),
                into: std::mem::take(&mut command.into),
                goes: std::mem::take(&mut command.goes),
                ..Command::default()
            });
            self.texts += 1;
            let before = std::mem::replace(&mut self.now, self.texts);
            let command = Arc::new(command);
            let one = |reader: &mut Self| {
                reader.command(&exec.by, &command, how, &mut known, 0);
                if does_what_it_reads(&command.words) && !command.reads.is_empty() {
                    let known = known.clone();
                    let mut known = known.given(Words::none(), command.went.clone());
                    reader.line(&exec.by, &command.reads, how, &mut known, 1);
                }
                let all = std::slice::from_ref(&command);
                reader.what_is_said(&exec.by, all, how, &known, 0);
            };
            self.below(&exec.root, one);
            if let Some(files) = files {
                let how = How {
                    as_root: by_root,
                    ..how
                };
                self.command(&exec.by, &Arc::new(files), how, &mut known, 0);
            }
            self.now = before;
        }
    }

    /// Programs that write units before the first one is started. What a script
    /// writes stands in it; what a program writes nobody can say, unless it is
    /// one of systemd's own or came with a package.
    fn generators(&mut self) {
        let of_a_user = How::root().when(hooks::LOGIN);
        for (kind, units, how) in [
            ("system-generators", true, How::root()),
            ("system-environment-generators", false, How::root()),
            ("user-generators", false, of_a_user),
            ("user-environment-generators", false, of_a_user),
        ] {
            let places = ["/etc", "/usr/local/lib", "/usr/lib", "/lib"]
                .map(|place| format!("{place}/systemd/{kind}").into_bytes());
            let places = places.each_ref().map(|place| &place[..]);
            for path in self.tree.first_of_each_name(&places, b"") {
                let Some((real, meta)) = self.tree.stat(&path) else {
                    continue;
                };
                if !meta.starts() {
                    continue;
                }
                // `man systemd.generator`: where it puts its units.
                let places = ["", ".early", ".late"];
                let places = places.map(|end| format!("/run/systemd/generator{end}"));
                let words = match kind {
                    "system-generators" => {
                        Words::of(places.into_iter().map(|at| (at.into_bytes(), true, true)))
                    }
                    "user-generators" => Words::unknown(),
                    _ => Words::none(),
                };
                let known = Variables::new().of_a_service();
                let known = known.given(words, Some(b"/".to_vec()));
                self.script(&path, how, &known, 0);
                self.called.insert(name(&path).to_vec());
                if !self.is_a_program(&real) {
                    if units {
                        self.units_named_in(&real);
                        self.found.other_scripts.insert(real, How::root());
                    }
                } else if name(&path) == b"zram-generator" {
                    self.compressed_memory();
                } else if units && !is_known(name(&path)) {
                    // What a program does stands on no disk.
                    self.found.writers.insert(path);
                }
            }
        }
        for directory in [
            "/usr/lib/systemd/system-sleep",
            "/usr/lib/systemd/system-shutdown",
        ] {
            let when = How::root().when(DOWN);
            self.run_all(&[&format!("{directory}/*")], when);
        }
    }

    /// `zram-generator.conf(5)`: a unit for each part that is called `zram0` and
    /// so on.
    fn compressed_memory(&mut self) {
        let places = ["/etc/systemd", "/usr/local/lib/systemd", "/usr/lib/systemd"];
        let main = places.map(|place| format!("{place}/zram-generator.conf"));
        let more = places.map(|place| format!("{place}/zram-generator.conf.d"));
        let main: Vec<&str> = main.iter().map(String::as_str).collect();
        let more: Vec<&str> = more.iter().map(String::as_str).collect();
        // Of the main one the first counts.
        let mut texts: Vec<(Vec<u8>, Vec<u8>)> = self.texts(&main).into_iter().take(1).collect();
        texts.extend(self.first_texts(&more, ".conf"));
        for (_, text) in texts {
            for line in text.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
                let part = line
                    .strip_prefix(b"[")
                    .and_then(|line| line.strip_suffix(b"]"));
                if let Some(part) = part.filter(|part| part.starts_with(b"zram")) {
                    let unit = [b"systemd-zram-setup@", part, b".service"].concat();
                    self.ask(unit, How::root());
                }
            }
        }
    }

    /// The units a script speaks of that writes units: those it links to are
    /// started, and which of them that are only the script knows.
    fn units_named_in(&mut self, script: &[u8]) {
        let (Some(units), Some(bytes)) = (self.units.clone(), self.says(script)) else {
            return;
        };
        let waits = waits_for_a_word(&bytes, &self.found.kernel_line);
        if waits && self.line.is_some() {
            // None of its words is there. What it links then does not wait for
            // one: a word can also be there to stop it.
            let its = self.found.started.iter().filter(|one| one.by == script);
            let is_a_link =
                |one: &&Started| one.words.first().is_some_and(|own| name(own) == b"ln");
            let is_followed = !self.found.asks_the_kernel.contains(script);
            let links = its.filter(|one| is_a_link(one) && is_followed);
            let linked = links.flat_map(|one| one.words[1..].iter().map(|word| name(word)));
            let linked = linked.filter(|unit| units.has(unit)).map(<[u8]>::to_vec);
            for unit in linked.collect::<BTreeSet<_>>() {
                self.ask(unit, How::root());
            }
            return;
        }
        let part = |b: &u8| b.is_ascii_alphanumeric() || b"@:_.\\-".contains(b);
        for word in bytes.split(|b| !part(b)) {
            if units.has(word) {
                let how = How {
                    only_if: waits.then_some(TOLD_SO),
                    ..How::root()
                };
                self.ask(word.to_vec(), how);
            }
        }
    }

    /// Every file that fits is run.
    fn run_all(&mut self, patterns: &[&str], how: How) {
        for pattern in patterns {
            for path in self.glob(pattern.as_bytes()) {
                let Some((real, meta)) = self.tree.stat(&path) else {
                    self.says(&path);
                    continue;
                };
                if meta.starts() {
                    self.started_file(&path, &real, how);
                }
            }
        }
    }

    /// A file that is started by itself, without a line that says so.
    fn started_file(&mut self, path: &[u8], real: &[u8], how: How) {
        if self.is_a_program(real) {
            let command = Command {
                words: vec![path.to_vec()],
                went: Some(b"/".to_vec()),
                ..Command::default()
            };
            let command = Arc::new(command);
            self.push(path, &command, how, &Variables::at_the_root());
        } else {
            self.script(path, how, &Variables::at_the_root(), 0);
        }
    }
}

/// The generators that come with systemd, and one more: what they make of which
/// file is known (`man systemd-…-generator`), and read here where it starts
/// something.
fn is_known(generator: &[u8]) -> bool {
    [
        &b"podman-system-generator"[..],
        b"systemd-bless-boot-generator",
        b"systemd-cryptsetup-generator",
        b"systemd-debug-generator",
        b"systemd-factory-reset-generator",
        b"systemd-fstab-generator",
        b"systemd-getty-generator",
        b"systemd-gpt-auto-generator",
        b"systemd-hibernate-resume-generator",
        b"systemd-import-generator",
        b"systemd-integritysetup-generator",
        b"systemd-rc-local-generator",
        b"systemd-run-generator",
        b"systemd-ssh-generator",
        b"systemd-system-update-generator",
        b"systemd-sysv-generator",
        b"systemd-tpm2-generator",
        b"systemd-veritysetup-generator",
    ]
    .contains(&generator)
}

/// The directory of a path, for the hooks.
fn directory(path: &[u8]) -> &[u8] {
    split(path).0
}

pub(crate) fn is_shell(called: &[u8]) -> bool {
    [
        &b"sh"[..],
        b"ash",
        b"bash",
        b"dash",
        b"hush",
        b"ksh",
        b"mksh",
        b"zsh",
        b"csh",
        b"tcsh",
        b"fish",
    ]
    .contains(&called)
}
