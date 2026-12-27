//! Programs that read a file and start what it says: a table of who reads
//! which files, and how each kind is written.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::servers::{self, ALIASES, LOGS};
use super::shell::{Command, Variables};
use super::systemd::words;
use super::{Happens, How, Reader, Terminal};
use crate::facts::mounts::unit_of;
use crate::text::{fits, shown};
use crate::tree::{join, name, tell};

/// One kind of files with more to start in them.
pub(super) struct Hook {
    /// One of these has to be started to read them.
    readers: &'static [&'static str],
    /// Or one of these has to be on the disk: the kernel starts it by itself.
    there: &'static [&'static str],
    /// What has to happen then; empty when they are read on the way up.
    when: &'static str,
    files: &'static [&'static str],
    how: Written,
}

enum Written {
    /// Each file is run, if it may be started.
    Run,
    /// Each file is read in by a shell, whatever its permissions.
    ReadIn,
    /// `key = command`, `key: command` or `key command`.
    Keys(&'static [&'static str]),
    /// `key name command`; a number may stand there, too.
    Named(&'static [&'static str]),
    Own(fn(&mut Reader<'_>, How)),
    /// Read only when the reader is started: that nobody starts it is known.
    OnlyThen(fn(&mut Reader<'_>, How)),
}
use Written::{Keys, Named, OnlyThen, Own, ReadIn, Run};

const fn hook(
    readers: &'static [&'static str],
    when: &'static str,
    files: &'static [&'static str],
    how: Written,
) -> Hook {
    Hook {
        readers,
        there: &[],
        when,
        files,
        how,
    }
}

const fn or_there(mut hook: Hook, there: &'static [&'static str]) -> Hook {
    hook.there = there;
    hook
}

const UDEV: &[&str] = super::udev::CALLED;
pub(super) const NETWORK: &str = "the network changes";
pub(super) const DEVICE: &str = "a device appears or goes away";
pub(super) const BY_THE_KERNEL: &str = "the kernel asks for it";
pub(super) const TIME: &str = "its time has come";
const CONNECTS: &str = "somebody connects to it";
pub(super) const UPDATES: &str = "packages are brought up to date";
pub(super) const IMAGES: &str = "the system is brought up to date";
pub(super) const LOGIN: &str = "somebody logs in";
const DESKTOP: &str = "somebody logs in to the desktop";

const PACKAGERS: &[&str] = &[
    "apt-get",
    "apt",
    "unattended-upgrade",
    "dnf",
    "dnf5",
    "dnf-automatic",
    "yum",
    "packagekitd",
];
/// Whoever lets somebody in, or starts something in his name.
const LOGINS: &[&str] = &[
    "sshd", "login", "agetty", "getty", "cron", "crond", "atd", "su", "sudo", "runuser", "gdm",
    "gdm3", "lightdm", "sddm",
];
const DISPLAYS: &[&str] = &[
    "gdm",
    "gdm3",
    "lightdm",
    "sddm",
    "xdm",
    "lxdm",
    "slim",
    "nodm",
    "greetd",
    "startx",
    "xinit",
    "gnome-session",
];
/// Programs the kernel starts by their names: the last three nearly every one
/// does, the others where it was built with what needs them.
const OF_THE_KERNEL: &[&str] = &[
    "/sbin/bridge-stp",
    "/sbin/tomoyo-init",
    "/sbin/nfs_cache_getent",
    "/sbin/nfsdcltrack",
    "/sbin/ocfs2_hb_ctl",
    "/sbin/drbdadm",
    "/sbin/modprobe",
    "/sbin/poweroff",
    "/sbin/reboot",
];
const MAILERS: &[&str] = &["master", "postfix", "exim4", "exim", "sendmail", "smtpd"];

#[rustfmt::skip]
const HOOKS: &[Hook] = &[
    // ---- Devices and the kernel.
    hook(UDEV, DEVICE, &["/etc/udev/rules.d/*.rules", "/usr/lib/udev/rules.d/*.rules", "/lib/udev/rules.d/*.rules", "/usr/local/lib/udev/rules.d/*.rules"], Own(|reader, how| reader.udev(how))),
    hook(&["mdev"], DEVICE, &["/etc/mdev.conf"], Own(|reader, how| reader.mdev(how))),
    or_there(hook(&["systemd-udevd", "udevd", "systemd-modules-load"], "a module is loaded or removed",
        &["/etc/modprobe.d/*.conf", "/usr/local/lib/modprobe.d/*.conf", "/usr/lib/modprobe.d/*.conf", "/lib/modprobe.d/*.conf", "/etc/modprobe.conf"], Own(modules)), &["modprobe", "kmod"]),
    hook(&["systemd-sysctl", "sysctl"], "", &["/etc/sysctl.d/*.conf", "/usr/local/lib/sysctl.d/*.conf", "/usr/lib/sysctl.d/*.conf", "/lib/sysctl.d/*.conf", "/etc/sysctl.conf"], Own(settings)),
    hook(&["systemd-binfmt"], "somebody starts a file of that kind", &["/etc/binfmt.d/*.conf", "/usr/local/lib/binfmt.d/*.conf", "/usr/lib/binfmt.d/*.conf", "/lib/binfmt.d/*.conf"], Own(interpreters)),
    or_there(hook(&["request-key"], "the kernel asks for a key", &["/etc/request-key.conf", "/etc/request-key.d/*.conf"], Own(keys)), &["request-key"]),
    or_there(hook(&[], BY_THE_KERNEL, OF_THE_KERNEL, Run), OF_THE_KERNEL),
    or_there(hook(&["mount", "systemd"], "", &["/etc/fstab"], Own(mounting)), &["mount"]),
    or_there(hook(&["systemd"], "", &["/etc/crypttab", "/etc/veritytab", "/etc/integritytab"], Own(encrypted)), &["cryptsetup", "/usr/lib/systemd/systemd-cryptsetup"]),
    hook(&["dbus-daemon", "dbus-broker", "dbus-broker-launch"], "somebody asks for it over the bus", &["/etc/dbus-1/system-services/*.service",
        "/usr/local/share/dbus-1/system-services/*.service", "/usr/share/dbus-1/system-services/*.service", "/lib/dbus-1/system-services/*.service"], Own(bus)),
    // Of the initial memory disk only what it is made of.
    or_there(hook(&["update-initramfs"], "the initial memory disk made of it starts", &["/etc/initramfs-tools/scripts/*/*"], Run), &["update-initramfs"]),
    // ---- The network.
    hook(&["ifup"], NETWORK, &["/etc/network/interfaces", "/etc/network/interfaces.d/*"], Own(|reader, how| reader.interfaces(how))),
    hook(&["ifup"], NETWORK, &["/etc/network/if-*.d/*", "/usr/libexec/ifupdown-ng/*", "/sbin/ifup-local", "/sbin/ifup-pre-local", "/sbin/ifdown-local",
        "/sbin/ifdown-pre-local"], Run),
    hook(&["networkd-dispatcher"], NETWORK, &["/etc/networkd-dispatcher/*.d/*", "/usr/lib/networkd-dispatcher/*.d/*"], Run),
    hook(&["NetworkManager", "nm-dispatcher"], NETWORK, &["/etc/NetworkManager/dispatcher.d/*", "/etc/NetworkManager/dispatcher.d/*/*",
        "/usr/lib/NetworkManager/dispatcher.d/*", "/usr/lib/NetworkManager/dispatcher.d/*/*"], Run),
    hook(&["NetworkManager"], NETWORK, &["/etc/NetworkManager/VPN/*.name", "/usr/lib/NetworkManager/VPN/*.name"], Keys(&["program"])),
    hook(&["dhclient"], NETWORK, &["/etc/dhcp/dhclient-enter-hooks", "/etc/dhcp/dhclient-exit-hooks", "/etc/dhcp/dhclient-enter-hooks.d/*",
        "/etc/dhcp/dhclient-exit-hooks.d/*", "/etc/dhcp/dhclient.d/*.sh", "/etc/dhclient-enter-hooks", "/etc/dhclient-exit-hooks", "/sbin/dhclient-script"], ReadIn),
    hook(&["dhcpcd"], NETWORK, &["/etc/dhcpcd.enter-hook", "/etc/dhcpcd.exit-hook", "/lib/dhcpcd/dhcpcd-hooks/*", "/usr/lib/dhcpcd/dhcpcd-hooks/*",
        "/usr/libexec/dhcpcd-hooks/*", "/lib/dhcpcd/dhcpcd-run-hooks", "/usr/lib/dhcpcd/dhcpcd-run-hooks", "/usr/libexec/dhcpcd-run-hooks"], ReadIn),
    hook(&["udhcpc", "udhcpc6"], NETWORK, &["/usr/share/udhcpc/default.script", "/etc/udhcpc/default.script", "/etc/udhcpc/*/*"], Run),
    hook(&["pppd", "pon"], NETWORK, &["/etc/ppp/ip-up", "/etc/ppp/ip-down", "/etc/ppp/ip-pre-up", "/etc/ppp/ipv6-up", "/etc/ppp/ipv6-down", "/etc/ppp/auth-up",
        "/etc/ppp/auth-down", "/etc/ppp/*.d/*"], Run),
    hook(&["pppd", "pon"], NETWORK, &["/etc/ppp/options", "/etc/ppp/peers/*"], Keys(&["connect", "disconnect", "pty", "init"])),
    // ---- At a time, or when something happens.
    hook(&["cron", "crond", "anacron", "fcron", "dcron", "systemd-crontab-generator"], TIME, &["/etc/crontab", "/etc/cron.d/*", "/var/spool/cron/crontabs/*", "/var/spool/cron/*",
        "/var/cron/tabs/*", "/etc/crontabs/*", "/etc/cron.hourly/*", "/etc/cron.daily/*", "/etc/cron.weekly/*", "/etc/cron.monthly/*", "/etc/periodic/*/*"], OnlyThen(|reader, how| reader.cron(how))),
    hook(&["anacron"], TIME, &["/etc/anacrontab"], Own(|reader, how| reader.anacron(how))),
    hook(&["atd"], TIME, &["/var/spool/cron/atjobs/*", "/var/spool/at/*", "/var/spool/atjobs/*"], Own(|reader, how| reader.at_jobs(how))),
    hook(&["incrond"], "a file changes", &["/etc/incron.d/*", "/var/spool/incron/*"], Own(|reader, how| reader.incron(how))),
    hook(&["acpid"], "somebody presses a button", &["/etc/acpi/events/*", "/etc/acpid.conf"], Keys(&["action"])),
    hook(&["acpid"], "somebody presses a button", &["/etc/acpi/*/*"], Run),
    hook(&["thd"], "somebody presses a button", &["/etc/triggerhappy/triggers.d/*.conf"], Own(triggers)),
    // ---- Programs that start others for a living.
    hook(super::later::INETD, CONNECTS, &["/etc/inetd.conf", "/etc/inetd.d/*", "/etc/xinetd.conf", "/etc/xinetd.d/*"], OnlyThen(|reader, how| reader.inetd(how))),
    hook(&["supervisord"], "", &["/etc/supervisord.conf", "/etc/supervisor/supervisord.conf", "/etc/supervisor/conf.d/*", "/etc/supervisord.d/*", "/etc/supervisor.d/*"], Keys(&["command"])),
    hook(&["monit"], "", &["/etc/monitrc", "/etc/monit.conf", "/etc/monit/monitrc", "/etc/monit.d/*", "/etc/monit/conf.d/*", "/etc/monit/conf-enabled/*", "/etc/monit/monitrc.d/*"], Own(monit)),
    hook(&["watchdog", "wd_keepalive"], "", &["/etc/watchdog.d/*"], Run),
    hook(&["watchdog", "wd_keepalive"], "", &["/etc/watchdog.conf"], Keys(&["test-binary", "repair-binary"])),
    hook(&["logrotate"], TIME, &["/etc/logrotate.conf", "/etc/logrotate.d/*"], Own(logrotate)),
    hook(PACKAGERS, UPDATES, &["/etc/apt/apt.conf", "/etc/apt/apt.conf.d/*"], Own(apt)),
    hook(PACKAGERS, UPDATES, &["/etc/dpkg/dpkg.cfg", "/etc/dpkg/dpkg.cfg.d/*"], Keys(&["pre-invoke", "post-invoke", "status-logger"])),
    hook(PACKAGERS, UPDATES, &["/etc/kernel/*.d/*", "/etc/initramfs-tools/hooks/*"], Run),
    hook(&["needrestart"], UPDATES, &["/etc/needrestart/hook.d/*", "/etc/needrestart/notify.d/*"], Run),
    hook(&["rauc"], IMAGES, &["/etc/rauc/system.conf"], Keys(&["pre-install", "post-install", "system-info", "bootloader-custom-backend"])),
    hook(&["mender", "mender-update", "mender-client"], IMAGES, &["/etc/mender/scripts/*"], Run),
    hook(&["swupdate", "swupdate.sh"], IMAGES, &["/etc/swupdate.cfg"], Keys(&["preupdatecmd", "postupdatecmd"])),
    hook(&["swupdate", "swupdate.sh"], "", &["/etc/swupdate/conf.d/*", "/usr/lib/swupdate/conf.d/*"], ReadIn),
    hook(&["tuned"], "", &["/etc/tuned/*/*.sh", "/usr/lib/tuned/*/*.sh", "/usr/lib/tuned/profiles/*/*.sh"], Run),
    hook(&["automount"], "somebody looks into a directory", &["/etc/auto.master", "/etc/autofs/auto.master", "/etc/auto.master.d/*"], Own(autofs)),
    hook(DISPLAYS, DESKTOP, &["/etc/xdg/autostart/*.desktop"], Keys(&["Exec"])),
    hook(DISPLAYS, DESKTOP, &["/etc/X11/Xsession", "/etc/X11/Xsession.d/*", "/etc/X11/xinit/xinitrc", "/etc/X11/xinit/xinitrc.d/*"], ReadIn),
    hook(&["gdm", "gdm3"], DESKTOP, &["/etc/gdm*/*/Default"], Run),
    hook(&["lightdm"], DESKTOP, &["/etc/lightdm/lightdm.conf", "/etc/lightdm/lightdm.conf.d/*.conf", "/usr/share/lightdm/lightdm.conf.d/*.conf"],
        Keys(&["display-setup-script", "display-stopped-script", "greeter-setup-script", "session-setup-script", "session-cleanup-script", "session-wrapper",
            "greeter-wrapper", "xserver-command"])),
    hook(&["sddm"], DESKTOP, &["/etc/sddm.conf", "/etc/sddm.conf.d/*.conf", "/usr/lib/sddm/sddm.conf.d/*.conf"],
        Keys(&["DisplayCommand", "DisplayStopCommand", "SessionCommand", "ServerPath"])),
    hook(&["greetd"], DESKTOP, &["/etc/greetd/config.toml"], Keys(&["command"])),
    // ---- Servers that start a program of somebody's own.
    hook(&["sshd"], CONNECTS, &["/etc/ssh/sshd_config", "/etc/ssh/sshd_config.d/*.conf"], Keys(&["AuthorizedKeysCommand", "AuthorizedPrincipalsCommand", "ForceCommand"])),
    hook(&["sshd"], CONNECTS, &["/etc/ssh/sshd_config", "/etc/ssh/sshd_config.d/*.conf"], Named(&["Subsystem"])),
    hook(&["sshd"], CONNECTS, &["/etc/ssh/sshrc"], ReadIn),
    hook(LOGINS, LOGIN, &["/etc/pam.d/*", "/usr/lib/pam.d/*", "/etc/pam.conf"], Own(servers::logins)),
    hook(MAILERS, "a mail comes in", ALIASES, Own(servers::mails)),
    hook(&["rsyslogd", "syslog-ng"], "", LOGS, Own(servers::logs)),
    hook(&["snmpd"], CONNECTS, &["/etc/snmp/snmpd.conf", "/etc/snmp/snmpd.local.conf", "/etc/snmp/snmpd.conf.d/*.conf"],
        Named(&["extend", "extend-sh", "exec", "sh", "pass", "pass_persist"])),
    hook(&["iscsid", "iscsiadm"], "", &["/etc/iscsi/iscsid.conf"], Keys(&["iscsid.startup"])),
    hook(&["mdadm"], "a disk fails", &["/etc/mdadm.conf", "/etc/mdadm/mdadm.conf"], Keys(&["PROGRAM"])),
    hook(&["dnsmasq"], NETWORK, &["/etc/dnsmasq.conf", "/etc/dnsmasq.d/*"], Keys(&["dhcp-script", "dhcp-luascript"])),
    hook(&["wg-quick"], "", &["/etc/wireguard/*.conf"], Keys(&["PreUp", "PostUp", "PreDown", "PostDown"])),
    hook(&["openvpn"], NETWORK, &["/etc/openvpn/*.conf", "/etc/openvpn/*/*.conf"], Keys(&["up", "down", "route-up", "route-pre-down", "ipchange", "client-connect",
        "client-disconnect", "learn-address", "tls-verify", "auth-user-pass-verify"])),
    hook(&["keepalived"], NETWORK, &["/etc/keepalived/*.conf", "/etc/keepalived/*/*.conf"], Keys(&["script", "notify", "notify_master", "notify_backup", "notify_fault", "notify_stop"])),
    // ---- The first start, and systems inside of this one.
    hook(&["cloud-init"], "", &["/var/lib/cloud/scripts/per-*/*", "/var/lib/cloud/instance/scripts/*"], Run),
    hook(&["cloud-init"], "", &["/etc/cloud/cloud.cfg", "/etc/cloud/cloud.cfg.d/*.cfg", "/var/lib/cloud/seed/*/user-data", "/var/lib/cloud/seed/*/vendor-data",
        "/var/lib/cloud/instance/user-data.txt"], Own(|reader, how| reader.cloud_init(how))),
    hook(&["dockerd", "podman-system-generator", "lxc-autostart"], "", &["/var/lib/docker/containers/*/hostconfig.json", "/etc/containers/systemd/*",
        "/usr/share/containers/systemd/*", "/var/lib/lxc/*/config"], Own(containers)),
    hook(&["libvirtd", "virtqemud", "virtlxcd"], "", &["/etc/libvirt/qemu/autostart/*.xml", "/etc/libvirt/lxc/autostart/*.xml"], Own(machines)),
    hook(&["kubelet", "k3s"], "", &["/etc/kubernetes/manifests/*", "/var/lib/rancher/k3s/server/manifests/*", "/var/lib/rancher/k3s/agent/pod-manifests/*"], Own(machines)),
];

/// Places of the same kind that others than a row of the table read.
const BY_THE_FIRST_PROGRAM: &[&str] = &[
    "/etc/systemd/system/*",
    "/etc/systemd/system/*/*",
    "/usr/lib/systemd/system/*",
    "/usr/lib/systemd/system/*/*",
    "/etc/systemd/system-generators/*",
    "/etc/inittab",
    "/etc/init.d/*",
    "/etc/rc.local",
    "/etc/rc.d/*",
    "/etc/rc?.d/*",
    "/etc/local.d/*.start",
    "/etc/runlevels/*/*",
    "/etc/profile",
    "/etc/profile.d/*",
    "/etc/service/*/run",
    "/var/service/*/run",
    "/etc/runit/runsvdir/default/*/run",
    "/etc/s6-overlay/s6-rc.d/*/run",
    "/etc/s6-overlay/s6-rc.d/*/up",
    "/etc/services.d/*/run",
    "/etc/cont-init.d/*",
    "/etc/dinit.d/*",
    "/etc/finit.conf",
    "/etc/finit.d/*.conf",
    "/etc/init/*.conf",
    "/etc/systemd/user/*",
    "/etc/systemd/user/*/*",
    "/etc/systemd/system-environment-generators/*",
    "/etc/uci-defaults/*",
    "/etc/hotplug.d/*/*",
];

/// Whether something is started by what stands in a file at this path.
pub(crate) fn is_a_way(path: &[u8]) -> bool {
    let of_hooks = HOOKS.iter().flat_map(|hook| hook.files);
    let mut all = BY_THE_FIRST_PROGRAM.iter().chain(of_hooks);
    all.any(|pattern| is_like(pattern, path))
}

fn is_like(pattern: &str, path: &[u8]) -> bool {
    let mut parts = path.split(|b| *b == b'/');
    let mut patterns = pattern.as_bytes().split(|b| *b == b'/');
    loop {
        match (patterns.next(), parts.next()) {
            (None, None) => return true,
            (Some(pattern), Some(part)) if fits(pattern, part) => {}
            _ => return false,
        }
    }
}

/// The keys that all programs look for in this file that read it here, where they
/// look for nothing else.
fn its_keys(path: &[u8]) -> Option<Vec<&'static str>> {
    let is_one = |pattern: &&str| is_like(pattern, path);
    let mut keys: Vec<&str> = Vec::new();
    for hook in HOOKS.iter().filter(|hook| hook.files.iter().any(is_one)) {
        match hook.how {
            Keys(own) | Named(own) => keys.extend(own),
            _ => return None,
        }
    }
    let is_plain = !keys.is_empty() && !BY_THE_FIRST_PROGRAM.iter().any(is_one);
    is_plain.then_some(keys)
}

/// Whether a file like this one is read whatever its permissions, for the keys
/// in it.
pub(super) fn goes_by_keys(path: &[u8]) -> bool {
    its_keys(path).is_some()
}

/// Of a text for this file what may start something.
pub(super) fn what_counts(path: &[u8], text: &[u8]) -> Vec<u8> {
    let Some(keys) = its_keys(path) else {
        return text.to_vec();
    };
    let lines = plain_lines(text).filter(|line| behind(line, &keys).is_some());
    lines.collect::<Vec<_>>().join(&b'\n')
}

/// Services that count only where they are switched on, and rules for what a
/// program may do: that a name stands in one of these says nothing.
const NOT_SETTINGS: &[&str] = &[
    "/etc/systemd/",
    "/etc/init.d/",
    "/etc/init/",
    "/etc/rc",
    "/etc/runit/",
    "/etc/sv/",
    "/etc/service/",
    "/etc/services.d/",
    "/etc/s6",
    "/etc/dinit.d/",
    "/etc/finit.",
    "/etc/user/",
    "/etc/apparmor.d/",
    "/etc/selinux/",
    "/etc/bash_completion.d/",
];

/// Whether it is known here who reads a file, or that nobody starts anything
/// by it.
pub(crate) fn is_known(path: &[u8]) -> bool {
    let below = |place: &&str| path.starts_with(place.as_bytes());
    is_a_way(path) || NOT_SETTINGS.iter().any(below)
}

/// `LABEL=x` as the device systemd names the unit after: `systemd.unit(5)`.
fn device_of(source: &[u8]) -> Vec<u8> {
    let kinds = [
        ("LABEL=", "label"),
        ("UUID=", "uuid"),
        ("PARTUUID=", "partuuid"),
        ("PARTLABEL=", "partlabel"),
    ];
    let found = kinds.iter().find_map(|(key, place)| {
        let value = source.strip_prefix(key.as_bytes())?;
        let value: Vec<u8> = value.iter().copied().filter(|b| *b != b'"').collect();
        Some([b"/dev/disk/by-", place.as_bytes(), b"/", &value].concat())
    });
    found.unwrap_or_else(|| source.to_vec())
}

/// The settings by which the kernel is told to start a program.
fn starts_a_program(setting: &[u8]) -> bool {
    [
        &b"kernel/core_pattern"[..],
        b"kernel/modprobe",
        b"kernel/hotplug",
        b"kernel/poweroff_cmd",
        FOR_FILES,
        FOR_GROUPS,
    ]
    .contains(&setting)
}

/// Where an interpreter for a kind of files is written to: `binfmt.d(5)`.
const FOR_FILES: &[u8] = b"fs/binfmt_misc/register";
/// Not below `/proc/sys`: the program for a control group that has become empty.
pub(super) const FOR_GROUPS: &[u8] = b"release_agent";

/// The program in a line that stands for a kind of files.
fn interpreter(line: &[u8]) -> Option<&[u8]> {
    let sign = line.first()?;
    let program = line.split(|b| b == sign).nth(6)?;
    Some(program).filter(|program| !program.is_empty())
}

/// A line behind a key, whatever sign stands between them.
fn behind<'l>(line: &'l [u8], keys: &[&str]) -> Option<&'l [u8]> {
    let line = line.trim_ascii();
    let end = line
        .iter()
        .position(|b| b.is_ascii_whitespace() || matches!(b, b'=' | b':'))?;
    let known = keys
        .iter()
        .any(|key| line[..end].eq_ignore_ascii_case(key.as_bytes()));
    let rest = line[end..].trim_ascii_start();
    let rest = rest
        .strip_prefix(b"=")
        .or(rest.strip_prefix(b":"))
        .unwrap_or(rest);
    known.then(|| rest.trim_ascii())
}

/// `sftp /usr/lib/sftp-server`, `-p 10 .1.3.6.1 x /usr/bin/y -z`: the command is
/// what stands behind the numbers and the name.
fn without_its_name(mut line: &[u8]) -> &[u8] {
    loop {
        let end = line.iter().position(u8::is_ascii_whitespace);
        let (word, rest) = line.split_at(end.unwrap_or(line.len()));
        let rest = rest.trim_ascii_start();
        if word.starts_with(b"/") || rest.is_empty() {
            return line;
        }
        let is_a_number = word[0].is_ascii_digit() || matches!(word[0], b'.' | b'-');
        if !is_a_number {
            return rest;
        }
        line = rest;
    }
}

/// What stands in quotes on a line.
fn quoted(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    line.split(|b| *b == b'"').skip(1).step_by(2)
}

/// The lines of a text without those that say nothing.
pub(crate) fn plain_lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let lines = bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
    lines.filter(|line| !line.is_empty() && !line.starts_with(b"#") && !line.starts_with(b";"))
}

impl Reader<'_> {
    /// What systemd's generator starts for the lines of the fstab, besides the
    /// mounts: `systemd-fstab-generator(8)`.
    fn units_of_the_fstab(&mut self, lines: &[(Vec<u8>, Vec<Vec<u8>>)]) {
        for (_, fields) in lines {
            let [source, at, _, options, rest @ ..] = &fields[..] else {
                continue;
            };
            let has = |wanted: &[u8]| options.split(|b| *b == b',').any(|one| one == wanted);
            let instance = |path: &[u8]| {
                let unit = unit_of(path);
                shown(unit.strip_suffix(b".mount").unwrap_or(&unit))
            };
            let device = instance(&device_of(source));
            let root = at == b"/";
            let mut units = Vec::new();
            if root || at == b"/usr" {
                units.push("systemd-remount-fs.service".to_string());
            }
            if rest.get(1).is_some_and(|number| number != b"0") {
                units.push(match root {
                    true => "systemd-fsck-root.service".to_string(),
                    false => format!("systemd-fsck@{device}.service"),
                });
            }
            if has(b"x-systemd.growfs") {
                units.push(match root {
                    true => "systemd-growfs-root.service".to_string(),
                    false => format!("systemd-growfs@{}.service", instance(at)),
                });
            }
            if has(b"x-systemd.makefs") {
                units.push(format!("systemd-makefs@{device}.service"));
            }
            for unit in units {
                self.ask(unit.into_bytes(), How::root());
            }
        }
    }

    /// Read the files of every program that was found to be started.
    pub(super) fn hooks(&mut self) {
        for (index, hook) in HOOKS.iter().enumerate() {
            let started = hook
                .readers
                .iter()
                .any(|name| self.called.contains(name.as_bytes()));
            let there = |name: &&str| match name.starts_with('/') {
                true => self.tree.resolve(name.as_bytes()).ok(),
                false => super::super::loader::command(self.tree, name.as_bytes()),
            };
            let ready = started || hook.there.iter().any(|name| there(name).is_some());
            if ready && self.done.insert(index) {
                let when = match hook.when {
                    "" => Happens::default(),
                    when => Happens::when(when),
                };
                self.hook(
                    hook,
                    How {
                        as_root: true,
                        when,
                        terminal: Terminal::when(when),
                        ..How::default()
                    },
                );
            }
        }
    }

    /// And those of programs nothing starts: what stands there counts only for
    /// whoever wants to know what could be started.
    pub(super) fn hooks_nobody_reads(&mut self) {
        let unseen = self.found.unseen.len();
        for (index, hook) in HOOKS.iter().enumerate() {
            if self.done.contains(&index) || matches!(hook.how, OnlyThen(_)) {
                continue;
            }
            let only_if = hook.readers.first().copied();
            self.hook(
                hook,
                How {
                    as_root: true,
                    only_if,
                    ..How::default()
                },
            );
        }
        self.found.unseen.truncate(unseen);
    }

    fn hook(&mut self, hook: &Hook, how: How) {
        self.is_up = [TIME, CONNECTS].contains(&hook.when);
        match hook.how {
            Run => self.run_all(hook.files, how),
            ReadIn => {
                for path in self.files(hook.files) {
                    self.script(&path, how, &Variables::at_the_root(), 0);
                }
            }
            Keys(keys) | Named(keys) => {
                let is_named = matches!(hook.how, Named(_));
                for (path, bytes) in self.texts(hook.files) {
                    for line in plain_lines(&bytes) {
                        if let Some(command) = behind(line, keys) {
                            let command = match is_named {
                                true => without_its_name(command),
                                false => command,
                            };
                            // `key = "command";`
                            let command = command.strip_suffix(b";").unwrap_or(command);
                            let command = command.trim_ascii_end();
                            let command = command.strip_prefix(b"\"").unwrap_or(command);
                            let command = command.strip_suffix(b"\"").unwrap_or(command);
                            self.line(&path, command, how, &mut Variables::at_the_root(), 0);
                        }
                    }
                }
            }
            Own(read) | OnlyThen(read) => read(self, how),
        }
        self.is_up = false;
    }

    /// The files that fit, in their order; a directory is none. One that is not
    /// there yet is among them.
    pub(super) fn files(&mut self, patterns: &[&str]) -> Vec<Vec<u8>> {
        let (mut found, mut seen) = (Vec::new(), BTreeSet::new());
        for pattern in patterns {
            for path in self.glob(pattern.as_bytes()) {
                let there = self.tree.stat(&path);
                if there.is_none_or(|(_, meta)| meta.is_file()) && seen.insert(path.clone()) {
                    found.push(path);
                }
            }
        }
        found
    }

    pub(super) fn texts(&mut self, patterns: &[&str]) -> Vec<(Vec<u8>, Vec<u8>)> {
        let files = self.files(patterns).into_iter();
        files
            .filter_map(|path| self.says(&path).map(|bytes| (path, bytes)))
            .collect()
    }

    /// Of files with one name only the first one, all sorted by their names.
    pub(super) fn first_texts(&mut self, places: &[&str], end: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
        let places: Vec<&[u8]> = places.iter().map(|place| place.as_bytes()).collect();
        let files = self
            .tree
            .first_of_each_name(&places, end.as_bytes())
            .into_iter();
        files
            .filter_map(|path| self.says(&path).map(|bytes| (path, bytes)))
            .collect()
    }

    /// Words that are started as they are, without a shell.
    pub(super) fn words(&mut self, by: &[u8], words: Vec<Vec<u8>>, pipe: usize, how: How) {
        let command = Command {
            words,
            pipe,
            went: Some(b"/".to_vec()),
            ..Command::default()
        };
        let command = Arc::new(command);
        self.command(by, &command, how, &mut Variables::at_the_root(), 0);
    }

    /// A setting of the kernel, `kernel/modprobe`, that was given a value.
    pub(super) fn kernel_setting(&mut self, by: &[u8], setting: &[u8], value: &[u8], how: How) {
        if !starts_a_program(setting) {
            return;
        }
        let value = value.trim_ascii();
        let (value, when) = match setting {
            // Without the sign it is the name of a file to write to.
            b"kernel/core_pattern" => match value.strip_prefix(b"|") {
                Some(value) => (value, "a program crashes"),
                None => return,
            },
            b"kernel/modprobe" => (value, "the kernel wants a module"),
            b"kernel/hotplug" => (value, DEVICE),
            FOR_FILES => match interpreter(value) {
                Some(program) => (program, "somebody starts a file of that kind"),
                None => return,
            },
            FOR_GROUPS => (value, "a group of processes has ended"),
            _ => (value, "the kernel shuts the system down"),
        };
        let each = value
            .split(u8::is_ascii_whitespace)
            .filter(|word| !word.is_empty());
        let words: Vec<Vec<u8>> = each.map(<[u8]>::to_vec).collect();
        if !words.is_empty() {
            self.words(by, words, usize::MAX, how.when(when));
        }
    }

    /// Daemons that are told on their own line which script to start, or where
    /// their files are.
    pub(super) fn of_a_daemon(
        &mut self,
        called: &[u8],
        words: &[Vec<u8>],
        how: How,
        known: &mut Variables,
        deep: usize,
    ) {
        let value = |options: &[&str]| -> Option<&[u8]> {
            let mut words = words.iter();
            while let Some(word) = words.next() {
                for option in options {
                    if word == option.as_bytes() {
                        return words.next().map(Vec::as_slice);
                    }
                    let long = word.strip_prefix(option.as_bytes());
                    if let Some(value) = long.and_then(|rest| rest.strip_prefix(b"=")) {
                        return Some(value);
                    }
                }
            }
            None
        };
        let script = match called {
            b"udhcpc" | b"udhcpc6" => value(&["-s", "--script"]),
            b"dhclient" => value(&["-sf"]),
            b"dhcpcd" => value(&["-c", "--script"]),
            b"wpa_cli" | b"hostapd_cli" => value(&["-a"]),
            b"ifplugd" => value(&["-r"]),
            b"openvpn" => value(&["--up"]),
            b"dnsmasq" => value(&["--dhcp-script"]),
            _ => None,
        };
        if let Some(script) = script {
            self.script(script, how.when(NETWORK), known, deep + 1);
        }
        match called {
            b"runsvdir" | b"svscan" | b"s6-svscan" | b"svscanboot" => {
                // The last one knows by itself where they are.
                let own = (called == b"svscanboot").then(|| b"/service".to_vec());
                let told = words.iter().filter(|word| word.starts_with(b"/")).cloned();
                for place in told.chain(own) {
                    for file in [&b"*/run"[..], b"*/log/run", b"*/finish"] {
                        for path in self.glob(&join(&place, file)) {
                            self.script(&path, how, known, deep + 1);
                        }
                    }
                }
            }
            b"sysctl" => {
                for word in words {
                    if let Some(sign) = word.iter().position(|b| *b == b'=') {
                        let setting = with_slashes(&word[..sign]);
                        self.kernel_setting(b"", &setting, &word[sign + 1..], how);
                    }
                }
            }
            b"agetty" | b"getty" | b"mingetty" | b"login" => {
                let user = value(&["-a", "--autologin"]).or_else(|| match called {
                    b"login" => value(&["-f"]),
                    _ => None,
                });
                if let Some(user) = user.map(<[u8]>::to_vec) {
                    let by = self.found.started.last().map(|one| one.by.clone());
                    self.logs_in(&by.unwrap_or_default(), &user, how);
                }
            }
            _ => {}
        }
        let last = self.found.started.last();
        let by = last.map(|one| one.by.clone()).unwrap_or_default();
        let run = words.iter().skip_while(|word| &word[..] != b"run").nth(1);
        if let Some(own) = run.filter(|_| called == b"snap" && how.only_if.is_none()) {
            let says = format!(
                "`{}` starts `{}` out of the image of a snap, and what is in that was not looked at",
                shown(&by),
                shown(own)
            );
            tell(&mut self.found.elsewhere, says);
        }
        let inside = [
            &b"systemd-nspawn"[..],
            b"lxc-start",
            b"lxc-autostart",
            b"runc",
            b"crun",
            b"nerdctl",
        ];
        let runs = |word: &Vec<u8>| [&b"run"[..], b"start"].contains(&&word[..]);
        let container =
            [&b"docker"[..], b"podman", b"ctr"].contains(&called) && words.iter().any(runs);
        if inside.contains(&called) || container {
            self.not_read(
                &by,
                &format!(
                    "starts another system inside of this one, with `{}`; what is started in \
                     that was not looked at",
                    shown(called)
                ),
            );
        }
    }
}

/// `kernel.modprobe` and `kernel/modprobe` are the same.
fn with_slashes(setting: &[u8]) -> Vec<u8> {
    let setting = setting.trim_ascii();
    let first = setting.iter().find(|b| matches!(b, b'.' | b'/'));
    match first {
        Some(b'.') => setting
            .iter()
            .map(|b| if *b == b'.' { b'/' } else { *b })
            .collect(),
        _ => setting.to_vec(),
    }
}

/// `install loop /sbin/x; modprobe --ignore-install loop`
fn modules(reader: &mut Reader<'_>, how: How) {
    let places = [
        "/etc/modprobe.d",
        "/usr/local/lib/modprobe.d",
        "/usr/lib/modprobe.d",
        "/lib/modprobe.d",
    ];
    let mut texts = reader.first_texts(&places, ".conf");
    texts.extend(reader.texts(&["/etc/modprobe.conf"]));
    for (path, bytes) in texts {
        let joined = without_line_ends(&bytes);
        for line in plain_lines(&joined) {
            let mut words = line
                .splitn(3, u8::is_ascii_whitespace)
                .filter(|w| !w.is_empty());
            let kind = words.next().unwrap_or_default();
            if ![&b"install"[..], b"remove"].contains(&kind) {
                continue;
            }
            let rest = line[kind.len()..].trim_ascii_start();
            let end = rest
                .iter()
                .position(u8::is_ascii_whitespace)
                .unwrap_or(rest.len());
            reader.line(
                &path,
                rest[end..].trim_ascii(),
                how,
                &mut Variables::at_the_root(),
                0,
            );
        }
    }
}

/// A `\` at the end of a line goes on in the next one.
pub(super) fn without_line_ends(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some((first, after)) = rest.split_first() {
        if let Some(after) = rest.strip_prefix(b"\\\n") {
            out.push(b' ');
            rest = after;
        } else {
            out.push(*first);
            rest = after;
        }
    }
    out
}

/// Services that are started when somebody asks for them. systemd starts the
/// unit that is named; without it the bus starts the program itself.
fn bus(reader: &mut Reader<'_>, how: How) {
    let places = [
        "/etc/dbus-1/system-services",
        "/usr/local/share/dbus-1/system-services",
        "/usr/share/dbus-1/system-services",
        "/lib/dbus-1/system-services",
    ];
    for (path, bytes) in reader.first_texts(&places, ".service") {
        let value = |key: &str| plain_lines(&bytes).find_map(|line| behind(line, &[key]));
        match value("SystemdService").filter(|_| reader.units.is_some()) {
            Some(unit) => reader.ask(unit.to_vec(), how),
            None => {
                let as_root = value("User").is_none_or(|user| user == b"root");
                let command = words(value("Exec").unwrap_or_default());
                reader.words(&path, command, 0, How { as_root, ..how });
            }
        }
    }
}

/// Of each setting that starts something the value that is set last.
fn settings(reader: &mut Reader<'_>, how: How) {
    let places = [
        "/etc/sysctl.d",
        "/usr/local/lib/sysctl.d",
        "/usr/lib/sysctl.d",
        "/lib/sysctl.d",
    ];
    let mut texts = reader.first_texts(&places, ".conf");
    texts.extend(reader.texts(&["/etc/sysctl.conf"]));
    let mut last: std::collections::BTreeMap<Vec<u8>, (Vec<u8>, Vec<u8>)> = Default::default();
    for (path, bytes) in texts {
        for line in plain_lines(&bytes) {
            let Some(sign) = line.iter().position(|b| *b == b'=') else {
                continue;
            };
            let key = line[..sign].strip_prefix(b"-").unwrap_or(&line[..sign]);
            let key = with_slashes(key);
            if starts_a_program(&key) {
                last.insert(key, (path.clone(), line[sign + 1..].to_vec()));
            }
        }
    }
    for (key, (path, value)) in last {
        reader.kernel_setting(&path, &key, &value, how);
    }
}

/// The same in one text.
pub(super) fn settings_in(reader: &mut Reader<'_>, by: &[u8], text: &[u8], how: How) {
    for line in plain_lines(text) {
        if let Some(sign) = line.iter().position(|b| *b == b'=') {
            let key = line[..sign].strip_prefix(b"-").unwrap_or(&line[..sign]);
            reader.kernel_setting(by, &with_slashes(key), &line[sign + 1..], how);
        }
    }
}

/// `:name:type:offset:magic:mask:interpreter:flags`, with any sign for the
/// colon.
fn interpreters(reader: &mut Reader<'_>, how: How) {
    let places = [
        "/etc/binfmt.d",
        "/usr/local/lib/binfmt.d",
        "/usr/lib/binfmt.d",
        "/lib/binfmt.d",
    ];
    for (path, bytes) in reader.first_texts(&places, ".conf") {
        for (index, line) in plain_lines(&bytes).enumerate() {
            if let Some(program) = interpreter(line) {
                reader.words(&path, vec![program.to_vec()], index, how);
            }
        }
    }
}

/// `create user debug:* * /bin/x %k`
fn keys(reader: &mut Reader<'_>, how: How) {
    for (path, bytes) in reader.texts(&["/etc/request-key.conf", "/etc/request-key.d/*.conf"]) {
        for (index, line) in plain_lines(&bytes).enumerate() {
            let mut command: Vec<Vec<u8>> = words(line).split_off(4.min(words(line).len()));
            if let Some(first) = command.first_mut() {
                // `|/bin/x` is given the key to read.
                *first = first.strip_prefix(b"|").unwrap_or(first).to_vec();
                reader.words(&path, command, index, how);
            }
        }
    }
}

/// `data UUID=1 none luks,keyscript=/usr/bin/x`: `crypttab(5)`. systemd starts
/// a program of its own for each line and leaves the script to the initial
/// memory disk; others start the script.
fn encrypted(reader: &mut Reader<'_>, how: How) {
    let has_systemd = reader.units.is_some();
    for (path, program) in [
        ("/etc/crypttab", "systemd-cryptsetup"),
        ("/etc/veritytab", "systemd-veritysetup"),
        ("/etc/integritytab", "systemd-integritysetup"),
    ] {
        let own = ["/usr/lib/systemd", "/usr/bin", "/lib/systemd"];
        let own = own.map(|place| format!("{place}/{program}"));
        let own = own.iter().find(|own| {
            let found = reader.tree.stat(own.as_bytes());
            has_systemd && found.is_some_and(|(_, meta)| meta.starts())
        });
        for (path, bytes) in reader.texts(&[path]) {
            for (index, line) in plain_lines(&bytes).enumerate() {
                let fields = words(line);
                let options = fields.last().filter(|_| fields.len() > 3).cloned();
                let options = options.unwrap_or_default();
                let mut each = options.split(|b| *b == b',');
                if each.clone().any(|option| option == b"noauto") {
                    continue;
                }
                if let Some(own) = own {
                    let first = [own.clone().into_bytes(), b"attach".to_vec()];
                    let all = first.into_iter().chain(fields.iter().cloned()).collect();
                    reader.words(&path, all, index, how);
                }
                if let Some(script) = each.find_map(|option| option.strip_prefix(b"keyscript=")) {
                    let script = match script.starts_with(b"/") {
                        true => script.to_vec(),
                        false => join(b"/lib/cryptsetup/scripts", script),
                    };
                    let key = fields.get(2).cloned().unwrap_or_default();
                    reader.words(&path, vec![script, key], index, how);
                }
            }
        }
    }
}

/// The program of a file system: `/sbin/mount.<kind>`, or for `fuse` the one
/// that stands in front of the source or behind the kind.
fn mounting(reader: &mut Reader<'_>, how: How) {
    let mut all: Vec<(Vec<u8>, Vec<Vec<u8>>)> = Vec::new();
    if let Some(bytes) = reader.says(b"/etc/fstab") {
        for line in plain_lines(&bytes) {
            let fields = line
                .split(u8::is_ascii_whitespace)
                .filter(|field| !field.is_empty());
            all.push((b"/etc/fstab".to_vec(), fields.map(<[u8]>::to_vec).collect()));
        }
    }
    reader.units_of_the_fstab(&all);
    for unit in reader.found.units.found.values() {
        let value = |key: &str| unit.last("Mount", key).unwrap_or_default().to_vec();
        let fields = vec![value("What"), value("Where"), value("Type")];
        if !fields[1].is_empty() {
            all.push((unit.path.clone(), fields));
        }
    }
    for (index, (by, fields)) in all.into_iter().enumerate() {
        let [source, at, kind, ..] = &fields[..] else {
            continue;
        };
        if kind == b"fuse" {
            if let Some(sign) = source.iter().position(|b| *b == b'#') {
                let words = vec![
                    source[..sign].to_vec(),
                    source[sign + 1..].to_vec(),
                    at.clone(),
                ];
                reader.words(&by, words, index, how);
            }
        } else if let Some(program) = kind.strip_prefix(b"fuse.") {
            reader.words(
                &by,
                vec![program.to_vec(), source.clone(), at.clone()],
                index,
                how,
            );
        } else if !kind.contains(&b'/') {
            // One that mounts it, one that looks for damage before when the last
            // field says so, and one that makes it anew.
            let options = fields.get(3).map(Vec::as_slice).unwrap_or_default();
            let mut options = options.split(|b| *b == b',');
            let looked_at = fields.get(5).is_some_and(|number| number != b"0");
            let made = options.any(|option| option == b"x-systemd.makefs");
            let of_kind = |helper: &str| [helper.as_bytes(), kind].concat();
            let mut helpers = vec![of_kind("/sbin/mount.")];
            helpers.extend(looked_at.then(|| of_kind("fsck.")));
            helpers.extend(made.then(|| of_kind("mkfs.")));
            for helper in helpers {
                if let Some(real) = reader.program(&helper, &Variables::new()) {
                    reader.started_file(&real, &real, how);
                }
            }
        }
    }
}

/// `KEY_POWER 1 /sbin/poweroff`
fn triggers(reader: &mut Reader<'_>, how: How) {
    for (path, bytes) in reader.texts(&["/etc/triggerhappy/triggers.d/*.conf"]) {
        for line in plain_lines(&bytes) {
            let mut rest = line;
            for _ in 0..2 {
                let end = rest
                    .iter()
                    .position(u8::is_ascii_whitespace)
                    .unwrap_or(rest.len());
                rest = rest[end..].trim_ascii_start();
            }
            reader.line(&path, rest, how, &mut Variables::at_the_root(), 0);
        }
    }
}

/// `start program = "/etc/init.d/x start" as uid root`
fn monit(reader: &mut Reader<'_>, how: How) {
    let files = [
        "/etc/monitrc",
        "/etc/monit.conf",
        "/etc/monit/monitrc",
        "/etc/monit.d/*",
        "/etc/monit/conf.d/*",
        "/etc/monit/conf-enabled/*",
        "/etc/monit/monitrc.d/*",
    ];
    for (path, bytes) in reader.texts(&files) {
        for line in plain_lines(&bytes) {
            let mut each = line.split(u8::is_ascii_whitespace);
            let starts = |word: &[u8]| {
                let words = ["start", "stop", "restart", "exec", "path"];
                words
                    .iter()
                    .any(|known| word.eq_ignore_ascii_case(known.as_bytes()))
            };
            if each.any(starts) {
                for command in quoted(line) {
                    reader.line(&path, command, how, &mut Variables::at_the_root(), 0);
                }
            }
        }
    }
}

/// The scripts between `postrotate` and `endscript`.
fn logrotate(reader: &mut Reader<'_>, how: How) {
    for (path, bytes) in reader.texts(&["/etc/logrotate.conf", "/etc/logrotate.d/*"]) {
        let mut script: Option<Vec<u8>> = None;
        for line in bytes.split(|b| *b == b'\n') {
            let plain = line.trim_ascii();
            let begins = [
                &b"postrotate"[..],
                b"prerotate",
                b"firstaction",
                b"lastaction",
                b"preremove",
            ];
            match &mut script {
                Some(text) if plain == b"endscript" => {
                    let text = std::mem::take(text);
                    script = None;
                    reader.line(&path, &text, how, &mut Variables::at_the_root(), 0);
                }
                Some(text) => {
                    text.extend(line);
                    text.push(b'\n');
                }
                None if begins.contains(&plain) => script = Some(Vec::new()),
                None => {}
            }
        }
    }
}

/// `DPkg::Post-Invoke { "x"; };`, also `DPkg { Post-Invoke { "x"; }; };`
fn apt(reader: &mut Reader<'_>, how: How) {
    for (path, bytes) in reader.texts(&["/etc/apt/apt.conf", "/etc/apt/apt.conf.d/*"]) {
        // Inside of how many brackets a list of commands began.
        let (mut deep, mut hook) = (0usize, None);
        for line in bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
            if line.starts_with(b"//") || line.starts_with(b"#") {
                continue;
            }
            for (index, part) in line.split(|b| *b == b'"').enumerate() {
                if index % 2 == 1 {
                    if hook.is_some() {
                        reader.line(&path, part, how, &mut Variables::at_the_root(), 0);
                    }
                    continue;
                }
                let words = part.split_inclusive(|b| b.is_ascii_whitespace() || b"{};".contains(b));
                for word in words {
                    let lower = word.to_ascii_lowercase();
                    let has = |text: &[u8]| lower.windows(text.len()).any(|w| w == text);
                    if has(b"-invoke") || has(b"pre-install-pkgs") {
                        hook = Some(deep);
                    }
                    match word.last() {
                        Some(b'{') => deep += 1,
                        Some(b'}') => {
                            deep = deep.saturating_sub(1);
                            hook = hook.filter(|began| *began < deep);
                        }
                        Some(b';') => hook = hook.filter(|began| *began < deep),
                        _ => {}
                    }
                }
            }
        }
    }
}

/// `/net /etc/auto.net`: a map that may be started is a program.
fn autofs(reader: &mut Reader<'_>, how: How) {
    for (_, bytes) in reader.texts(&[
        "/etc/auto.master",
        "/etc/autofs/auto.master",
        "/etc/auto.master.d/*",
    ]) {
        for line in plain_lines(&bytes) {
            let Some(map) = words(line).into_iter().nth(1) else {
                continue;
            };
            // `program:/etc/auto.net`
            let map = map
                .rsplit(|b| *b == b':')
                .next()
                .unwrap_or_default()
                .to_vec();
            if let Some((real, _)) = reader.tree.stat(&map).filter(|(_, meta)| meta.starts()) {
                reader.started_file(&map, &real, how);
            }
        }
    }
}

/// Containers that are started with the system.
fn containers(reader: &mut Reader<'_>, _: How) {
    const SAYS: &str =
        "starts a container when the system starts; what runs in it was not looked at";
    for (path, bytes) in reader.texts(&["/var/lib/docker/containers/*/hostconfig.json"]) {
        let settings: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let policy = settings["RestartPolicy"]["Name"]
            .as_str()
            .unwrap_or_default();
        if ["always", "unless-stopped"].contains(&policy) {
            reader.not_read(&path, SAYS);
        }
    }
    for path in reader.files(&[
        "/etc/containers/systemd/*",
        "/usr/share/containers/systemd/*",
        "/etc/containers/systemd/*/*",
    ]) {
        let kinds = [&b".container"[..], b".kube", b".pod"];
        if kinds.iter().any(|kind| name(&path).ends_with(kind)) {
            reader.not_read(&path, SAYS);
        }
    }
    for (path, bytes) in reader.texts(&["/var/lib/lxc/*/config"]) {
        if plain_lines(&bytes).any(|line| behind(line, &["lxc.start.auto"]) == Some(b"1")) {
            reader.not_read(&path, SAYS);
        }
    }
}

/// Machines and pods that are started with the system: a file for each.
fn machines(reader: &mut Reader<'_>, _: How) {
    for path in reader.files(&[
        "/etc/libvirt/qemu/autostart/*.xml",
        "/etc/libvirt/lxc/autostart/*.xml",
        "/etc/kubernetes/manifests/*",
        "/var/lib/rancher/k3s/server/manifests/*",
        "/var/lib/rancher/k3s/agent/pod-manifests/*",
    ]) {
        let says = "has a machine or a container start with the system; what runs in it was not \
                    looked at";
        reader.not_read(&path, says);
    }
}
