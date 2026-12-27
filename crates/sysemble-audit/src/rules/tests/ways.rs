//! Every way to have something started, each on a small system of its own that
//! starts `telnetd` in this way and in no other.
//!
//! The table of ways is `facts::startup::WAYS`. A way that is read has to give
//! a finding that names the file the command stands in; one that is only said
//! has to leave the rule without an answer, with the file in its note. Without
//! that file the same system passes, so it is the file that made the
//! difference.

use super::*;
use crate::facts::startup::{Known, WAYS};

const REMOTE: &str = "no-remote-shell-at-boot";
const SERVER: &str = "/usr/sbin/telnetd -l /bin/sh";
const UNITS: &str = "/usr/lib/systemd/system";
const ETC: &str = "/etc/systemd/system";
const GRUB: &str = "/boot/grub/grub.cfg";

/// The programs that read the files of the other ways, as far as they are
/// started by a unit: which file each is, and its unit.
const DAEMONS: &[(&str, &str)] = &[
    ("/usr/lib/systemd/systemd-udevd", "systemd-udevd"),
    ("/usr/sbin/cron", "cron"),
    ("/usr/sbin/atd", "atd"),
    ("/usr/sbin/incrond", "incrond"),
    ("/usr/sbin/anacron", "anacron"),
    ("/usr/sbin/NetworkManager", "NetworkManager"),
    ("/usr/bin/networkd-dispatcher", "networkd-dispatcher"),
    ("/usr/sbin/ifup", "networking"),
    ("/usr/sbin/dhclient", "dhclient"),
    ("/usr/sbin/dhcpcd", "dhcpcd"),
    ("/usr/sbin/udhcpc", "udhcpc"),
    ("/usr/sbin/pppd", "pppd"),
    ("/usr/sbin/acpid", "acpid"),
    ("/usr/bin/dbus-daemon", "dbus"),
    ("/usr/bin/supervisord", "supervisor"),
    ("/usr/bin/monit", "monit"),
    ("/usr/sbin/logrotate", "logrotate"),
    ("/usr/bin/apt-get", "apt"),
    ("/usr/lib/systemd/systemd-binfmt", "systemd-binfmt"),
    ("/usr/lib/systemd/systemd-sysctl", "systemd-sysctl"),
    ("/usr/bin/systemd-tmpfiles", "systemd-tmpfiles-setup"),
    ("/usr/bin/cloud-init", "cloud-init"),
    ("/usr/sbin/automount", "autofs"),
    ("/usr/sbin/watchdog", "watchdog"),
    ("/usr/sbin/thd", "triggerhappy"),
    ("/usr/sbin/gdm3", "gdm"),
    ("/usr/sbin/lightdm", "lightdm"),
    ("/usr/sbin/sshd", "ssh"),
    ("/usr/sbin/rsyslogd", "rsyslog"),
    ("/usr/sbin/syslog-ng", "syslog-ng"),
    ("/usr/sbin/snmpd", "snmpd"),
    ("/usr/lib/postfix/sbin/master", "postfix"),
];

/// A system with systemd in which every one of these is started.
pub(crate) fn systemd() -> Little {
    let little = good();
    little
        .remove("/etc/inittab")
        .remove("/etc/init.d")
        .file("/usr/lib/systemd/systemd", 0o755, linked().bytes())
        .link("/sbin/init", "/usr/lib/systemd/systemd")
        .file(
            "/etc/machine-id",
            0o444,
            "0123456789abcdef0123456789abcdef\n",
        )
        .link(&format!("{UNITS}/default.target"), "multi-user.target");
    for (target, says) in [
        ("multi-user.target", "Requires=basic.target"),
        (
            "basic.target",
            "Requires=sysinit.target\nWants=sockets.target timers.target paths.target",
        ),
        ("sysinit.target", "Wants=local-fs.target"),
        ("local-fs.target", "DefaultDependencies=no"),
        ("sockets.target", ""),
        ("timers.target", ""),
        ("paths.target", ""),
        ("shutdown.target", "DefaultDependencies=no"),
    ] {
        little.file(
            &format!("{UNITS}/{target}"),
            0o644,
            format!("[Unit]\n{says}\n"),
        );
    }
    for (program, unit) in DAEMONS {
        little.file(program, 0o755, linked().bytes());
        service(&little, unit, &format!("ExecStart={program}"));
        enable(&little, &format!("{unit}.service"), "multi-user.target");
    }
    for generator in ["run", "debug", "getty"] {
        let path = format!("/usr/lib/systemd/system-generators/systemd-{generator}-generator");
        little.file(&path, 0o755, linked().bytes());
    }
    little.link("/usr/sbin/telnetd", "/bin/busybox");
    for quiet in ["true", "false", "modprobe", "mount", "sulogin", "agetty"] {
        little.link(&format!("/usr/bin/{quiet}"), "/bin/busybox");
    }
    little
}

fn service(little: &Little, name: &str, lines: &str) {
    little.file(
        &format!("{UNITS}/{name}.service"),
        0o644,
        format!("[Service]\n{lines}\n"),
    );
}

fn enable(little: &Little, unit: &str, target: &str) {
    little.link(
        &format!("{ETC}/{target}.wants/{unit}"),
        &format!("{UNITS}/{unit}"),
    );
}

/// `x.service` with these lines, switched on.
pub(super) fn enabled(little: &Little, lines: &str) {
    service(little, "x", lines);
    enable(little, "x.service", "multi-user.target");
}

/// A terminal where root's own settings start the server, for whoever is
/// logged in there: with programs that know what is kept for them.
fn getty(little: &Little, lines: &str) {
    for (program, knows) in [("agetty", "agetty.autologin"), ("login", "login.noauth")] {
        let text = format!("\0{knows}\0");
        let bytes = [&linked().bytes()[..], text.as_bytes()].concat();
        little.file(&format!("/usr/sbin/{program}"), 0o755, bytes);
    }
    little.file("/root/.profile", 0o644, format!("{SERVER}\n"));
    enabled(
        little,
        &format!("ExecStart=-/usr/sbin/agetty tty1\n{lines}"),
    );
}

/// The only entry of the boot loader, with these words for the kernel.
fn told(little: &Little, words: &str) {
    little.file(
        GRUB,
        0o644,
        format!("linux /vmlinuz root=/dev/vda1 ro {words}\n"),
    );
}

/// A target that asks for `x.service`.
fn asks_for_x(little: &Little, target: &str) {
    idle(little, "x");
    little.file(
        &format!("{UNITS}/{target}"),
        0o644,
        "[Unit]\nDescription=x\n",
    );
    enable(little, "x.service", target);
}

/// A unit nobody has switched on, with the server in it.
fn idle(little: &Little, name: &str) {
    service(little, name, &format!("ExecStart={SERVER}"));
}

/// `x`, which provides `net`, is in no runlevel. `a` is, and has this in it.
fn open_rc(little: &Little, says: &str, settings: &str) {
    let x =
        format!("#!/sbin/openrc-run\ndepend() {{\n\tprovide net\n}}\nstart() {{\n\t{SERVER}\n}}\n");
    little
        .file("/etc/init.d/x", 0o755, x)
        .file(
            "/etc/init.d/a",
            0o755,
            format!("#!/sbin/openrc-run\n{says}\n"),
        )
        .file("/etc/conf.d/a", 0o644, settings)
        .link("/etc/runlevels/default/a", "/etc/init.d/a");
}

fn script(little: &Little, path: &str) {
    little.file(path, 0o755, format!("#!/bin/sh\n{SERVER}\n"));
}

/// A small system with one of the other first programs, and nothing that it
/// starts.
pub(crate) fn with_first(program: &str) -> Little {
    let little = good();
    little
        .remove("/etc/inittab")
        .remove("/etc/init.d")
        .link("/usr/sbin/telnetd", "/bin/busybox");
    if program != "busybox" {
        let path = format!("/usr/sbin/{program}");
        little
            .file(&path, 0o755, linked().bytes())
            .link("/sbin/init", &path);
    }
    little
}

struct Case {
    /// The row of the table it is about.
    way: &'static str,
    /// The first program, or systemd with all of its daemons.
    on: &'static str,
    put: fn(&Little),
    /// The file that has to be named.
    by: &'static str,
}

const fn case(way: &'static str, put: fn(&Little), by: &'static str) -> Case {
    Case {
        way,
        on: "systemd",
        put,
        by,
    }
}

const fn on(first: &'static str, way: &'static str, put: fn(&Little), by: &'static str) -> Case {
    Case {
        way,
        on: first,
        put,
        by,
    }
}

#[rustfmt::skip]
const CASES: &[Case] = &[
    // ---- Units.
    case("a command of a unit", |l| enabled(l, &format!("ExecStart={SERVER}")), "/usr/lib/systemd/system/x.service"),
    case("a command of a unit", |l| enabled(l, &format!("ExecStartPre={SERVER}\nExecStart=true")), "/usr/lib/systemd/system/x.service"),
    case("a command of a unit", |l| enabled(l, &format!("ExecStart=true\nExecStartPost={SERVER}")), "/usr/lib/systemd/system/x.service"),
    case("a command of a unit", |l| enabled(l, &format!("Type=oneshot\nExecCondition={SERVER}\nExecStart=true")), "/usr/lib/systemd/system/x.service"),
    case("a command of a unit", |l| enabled(l, &format!("Type=oneshot\nExecStart=true\nExecStop={SERVER}")), "/usr/lib/systemd/system/x.service"),
    case("a command of a unit", |l| enabled(l, &format!("Type=oneshot\nExecStart=true\nExecStopPost={SERVER}")), "/usr/lib/systemd/system/x.service"),
    case("a command of a unit", |l| enabled(l, &format!("ExecStart=true\nExecReload={SERVER}")), "/usr/lib/systemd/system/x.service"),
    // Two commands on one line, the first of which only speaks.
    case("a command of a unit", |l| enabled(l, &format!("Type=oneshot\nExecStart=echo hello ; -{SERVER}")), "/usr/lib/systemd/system/x.service"),
    // Letters written as numbers.
    case("a command of a unit", |l| enabled(l, "ExecStart=/usr/sbin/tel\\x6eetd -l /bin/sh"), "/usr/lib/systemd/system/x.service"),
    case("a command of a unit", |l| { service(l, "telnetd", "ExecStart=/usr/sbin/%N -l /bin/sh"); enable(l, "telnetd.service", "multi-user.target"); }, "/usr/lib/systemd/system/telnetd.service"),
    // It is only there in the root the unit has for itself.
    case("a command of a unit", |l| { l.remove("/usr/sbin/telnetd"); l.file("/srv/root/usr/sbin/telnetd", 0o755, linked().bytes()); enabled(l, &format!("RootDirectory=/srv/root\nExecStart={SERVER}")); }, "/usr/lib/systemd/system/x.service"),
    // What a shell is given to read, and where it begins; `$$` is one sign.
    case("a command of a unit", |l| enabled(l, &format!("ExecStart=/bin/sh\nStandardInputText={SERVER}")), "/usr/lib/systemd/system/x.service"),
    case("a command of a unit", |l| { l.file("/opt/x", 0o644, format!("{SERVER}\n")); enabled(l, "ExecStart=/bin/sh -s\nStandardInput=file:/opt/x"); }, "/usr/lib/systemd/system/x.service"),
    case("a command of a unit", |l| enabled(l, "WorkingDirectory=/usr/sbin\nExecStart=/bin/sh -c './telnetd -l /bin/sh'"), "/usr/lib/systemd/system/x.service"),
    case("a command of a unit", |l| enabled(l, "ExecStart=/bin/sh -c 'for s in telnetd; do $$s -l /bin/sh; done'"), "/usr/lib/systemd/system/x.service"),
    case("a command of a socket", |l| {
        l.file("/etc/systemd/system/x.socket", 0o644, format!("[Socket]\nListenStream=/run/x\nExecStartPre={SERVER}\n"));
        service(l, "x", "ExecStart=true");
        l.link("/etc/systemd/system/sockets.target.wants/x.socket", "../x.socket");
    }, "/etc/systemd/system/x.socket"),
    case("a command of a socket", |l| {
        l.file("/etc/systemd/system/x.socket", 0o644, format!("[Socket]\nListenStream=/run/x\nExecStopPost={SERVER}\n"));
        service(l, "x", "ExecStart=true");
        l.link("/etc/systemd/system/sockets.target.wants/x.socket", "../x.socket");
    }, "/etc/systemd/system/x.socket"),
    case("a unit another one asks for", |l| { l.file("/etc/systemd/system/x@.service", 0o644, "[Service]\nExecStart=/bin/true\n"); l.link("/etc/systemd/system/multi-user.target.wants/x@.service", "/etc/systemd/system/x@.service"); l.file("/etc/systemd/system/x@multi-user.service.d/x.conf", 0o644, format!("[Service]\nExecStartPre={SERVER}\n")); }, "/etc/systemd/system/x@multi-user.service.d/x.conf"),
    case("a unit another one asks for", |l| { l.file("/usr/lib/systemd/system/x.service", 0o644, "[Unit]\nWants=y.service\n[Service]\nExecStart=true\n"); enable(l, "x.service", "multi-user.target"); idle(l, "y"); }, "/usr/lib/systemd/system/y.service"),
    case("a unit another one asks for", |l| { l.file("/usr/lib/systemd/system/x.service", 0o644, "[Unit]\nBindsTo=y.service\n[Service]\nExecStart=true\n"); enable(l, "x.service", "multi-user.target"); idle(l, "y"); }, "/usr/lib/systemd/system/y.service"),
    case("a unit another one asks for", |l| { l.file("/usr/lib/systemd/system/x.service", 0o644, "[Unit]\nUpholds=y.service\n[Service]\nExecStart=true\n"); enable(l, "x.service", "multi-user.target"); idle(l, "y"); }, "/usr/lib/systemd/system/y.service"),
    case("a unit another one asks for", |l| {
        enabled(l, "ExecStart=true\nSockets=y.socket");
        l.file("/usr/lib/systemd/system/y.socket", 0o644, "[Socket]\nListenStream=23\n");
        idle(l, "y");
    }, "/usr/lib/systemd/system/y.service"),
    // For every service at once.
    case("a unit another one asks for", |l| { idle(l, "y"); l.link("/etc/systemd/system/service.wants/y.service", "/usr/lib/systemd/system/y.service"); }, "/usr/lib/systemd/system/y.service"),
    // A template asks for a template: the same instance.
    case("a unit another one asks for", |l| {
        l.file("/usr/lib/systemd/system/a@.service", 0o644, "[Service]\nExecStart=true\n");
        l.file("/usr/lib/systemd/system/b@.service", 0o644, "[Service]\nExecStart=/usr/sbin/%i -l /bin/sh\n");
        l.link("/etc/systemd/system/multi-user.target.wants/a@telnetd.service", "/usr/lib/systemd/system/a@.service");
        l.link("/etc/systemd/system/a@.service.wants/b@.service", "/usr/lib/systemd/system/b@.service");
    }, "/usr/lib/systemd/system/b@.service"),
    // `sysinit.target` is asked for by every service that does not say otherwise.
    case("a unit another one asks for", |l| {
        l.file("/usr/lib/systemd/system/own.target", 0o644, "[Unit]\nWants=x.service\nDefaultDependencies=no\n");
        l.link("/etc/systemd/system/default.target", "/usr/lib/systemd/system/own.target");
        service(l, "x", "ExecStart=true");
        idle(l, "y");
        enable(l, "y.service", "sysinit.target");
    }, "/usr/lib/systemd/system/y.service"),
    case("a unit started when another one fails or ends", |l| { l.file("/usr/lib/systemd/system/x.service", 0o644, "[Unit]\nOnFailure=y.service\n[Service]\nExecStart=false\n"); enable(l, "x.service", "multi-user.target"); idle(l, "y"); }, "/usr/lib/systemd/system/y.service"),
    case("a unit started when another one fails or ends", |l| { l.file("/usr/lib/systemd/system/x.service", 0o644, "[Unit]\nOnSuccess=y.service\n[Service]\nExecStart=true\n"); enable(l, "x.service", "multi-user.target"); idle(l, "y"); }, "/usr/lib/systemd/system/y.service"),
    case("a unit behind a timer, a path or a socket", |l| {
        l.file("/usr/lib/systemd/system/x.timer", 0o644, "[Timer]\nOnBootSec=1\nUnit=y.service\n"); enable(l, "x.timer", "timers.target"); idle(l, "y");
    }, "/usr/lib/systemd/system/y.service"),
    case("a unit behind a timer, a path or a socket", |l| {
        l.file("/usr/lib/systemd/system/y.path", 0o644, "[Path]\nPathExists=/etc\n"); enable(l, "y.path", "paths.target"); idle(l, "y");
    }, "/usr/lib/systemd/system/y.service"),
    case("a unit behind a timer, a path or a socket", |l| {
        l.file("/usr/lib/systemd/system/y.socket", 0o644, "[Socket]\nListenStream=23\nAccept=yes\n"); enable(l, "y.socket", "sockets.target"); idle(l, "y@");
    }, "/usr/lib/systemd/system/y@.service"),
    case("a file dropped in beside a unit", |l| { l.file("/etc/systemd/system/cron.service.d/x.conf", 0o644, format!("[Service]\nExecStartPre={SERVER}\n")); }, "/etc/systemd/system/cron.service.d/x.conf"),
    case("a file dropped in beside a unit", |l| { l.file("/etc/systemd/system/service.d/x.conf", 0o644, format!("[Service]\nExecStartPre={SERVER}\n")); }, "/etc/systemd/system/service.d/x.conf"),
    case("a file dropped in beside a unit", |l| { l.file("/usr/lib/systemd/system/systemd-.service.d/x.conf", 0o644, format!("[Service]\nExecStartPre={SERVER}\n")); }, "/usr/lib/systemd/system/systemd-.service.d/x.conf"),
    // Beside another name of it.
    case("a file dropped in beside a unit", |l| {
        l.link("/etc/systemd/system/crond.service", "/usr/lib/systemd/system/cron.service");
        l.file("/etc/systemd/system/crond.service.d/x.conf", 0o644, format!("[Service]\nExecStartPre={SERVER}\n"));
    }, "/etc/systemd/system/crond.service.d/x.conf"),
    // Beside a template, for the one that is started from it.
    case("a file dropped in beside a unit", |l| {
        l.file("/usr/lib/systemd/system/a@.service", 0o644, "[Service]\nExecStart=true\n");
        l.link("/etc/systemd/system/multi-user.target.wants/a@1.service", "/usr/lib/systemd/system/a@.service");
        l.file("/etc/systemd/system/a@.service.d/x.conf", 0o644, format!("[Service]\nExecStop={SERVER}\n"));
    }, "/etc/systemd/system/a@.service.d/x.conf"),
    case("a unit switched on by a preset at the first start", |l| {
        l.remove("/etc/machine-id");
        l.file("/usr/lib/systemd/system-preset/90-x.preset", 0o644, "enable y.*\ndisable *\n");
        l.file("/usr/lib/systemd/system/y.service", 0o644, format!("[Service]\nExecStart={SERVER}\n[Install]\nWantedBy=multi-user.target\n"));
    }, "/usr/lib/systemd/system/y.service"),
    case("a unit started over the bus", |l| {
        l.file("/usr/share/dbus-1/system-services/org.x.service", 0o644, "[D-BUS Service]\nName=org.x\nExec=/bin/false\nUser=root\nSystemdService=y.service\n"); idle(l, "y");
    }, "/usr/lib/systemd/system/y.service"),
    case("a unit started by a command", |l| { enabled(l, "ExecStart=/usr/local/sbin/go"); l.file("/usr/local/sbin/go", 0o755, "#!/bin/sh\nsystemctl --no-block start y\n"); idle(l, "y"); }, "/usr/lib/systemd/system/y.service"),
    case("a unit started by a command", |l| { enabled(l, "ExecStart=systemctl enable --now y.service"); idle(l, "y"); }, "/usr/lib/systemd/system/y.service"),
    case("a program for an encrypted disk", |l| { l.file("/usr/sbin/cryptsetup", 0o755, linked().bytes()); l.file("/etc/crypttab", 0o644, "# a comment\ndata UUID=1 x luks,keyscript=/usr/sbin/telnetd,discard\n"); }, "/etc/crypttab"),
    case("a unit for a line of the fstab", |l| { idle(l, "systemd-remount-fs"); l.file("/etc/fstab", 0o644, "LABEL=x / ext4 defaults 0 0\n"); }, "/usr/lib/systemd/system/systemd-remount-fs.service"),
    case("a unit for a line of the fstab", |l| { idle(l, "systemd-fsck@"); l.file("/etc/fstab", 0o644, "LABEL=x /data ext4 defaults 0 2\n"); }, "/usr/lib/systemd/system/systemd-fsck@.service"),
    case("a unit for a line of the fstab", |l| { l.file("/usr/lib/systemd/system/systemd-growfs@.service", 0o644, "[Service]\nExecStart=/bin/true\n"); l.file("/etc/systemd/system/systemd-growfs@srv-a\\x2db.service.d/x.conf", 0o644, format!("[Service]\nExecStart={SERVER}\n")); l.file("/etc/fstab", 0o644, "UUID=1 /srv/a-b ext4 x-systemd.growfs 0 0\n"); }, "/etc/systemd/system/systemd-growfs@srv-a\\x2db.service.d/x.conf"),
    case("a unit whose files are an image", |l| {
        enabled(l, "RootImage=/opt/x.raw\nExecStart=/usr/bin/app"); l.file("/opt/x.raw", 0o644, "x");
    }, "/usr/lib/systemd/system/x.service"),
    case("a generator that is a script", |l| script(l, "/etc/systemd/system-generators/zz"), "/etc/systemd/system-generators/zz"),
    // It does not start the server, it writes a unit that does.
    case("a generator that is a script", |l| { l.file("/usr/lib/systemd/system-generators/zz", 0o755, format!("#!/bin/sh\ncat > $1/x.service <<E\n[Service]\nExecStart={SERVER}\nE\n")); }, "/usr/lib/systemd/system-generators/zz"),
    case("a generator that is a program", |l| { l.file("/etc/systemd/system-generators/zz", 0o755, linked().bytes()); }, "/etc/systemd/system-generators/zz"),
    case("a generator of the environment", |l| script(l, "/etc/systemd/system-environment-generators/50-x"), "/etc/systemd/system-environment-generators/50-x"),
    case("a generator that is a script", |l| script(l, "/etc/systemd/user-generators/x"), "/etc/systemd/user-generators/x"),
    case("a generator of the environment", |l| script(l, "/usr/lib/systemd/user-environment-generators/60-x"), "/usr/lib/systemd/user-environment-generators/60-x"),
    case("a unit for sleeping or shutting down", |l| asks_for_x(l, "reboot.target"), "/usr/lib/systemd/system/x.service"),
    case("a unit for sleeping or shutting down", |l| asks_for_x(l, "sleep.target"), "/usr/lib/systemd/system/x.service"),
    case("a unit for sleeping or shutting down", |l| asks_for_x(l, "final.target"), "/usr/lib/systemd/system/x.service"),
    case("an update that waits for the next start", |l| { asks_for_x(l, "system-update.target"); l.link("/system-update", "/var/lib/x"); }, "/usr/lib/systemd/system/x.service"),
    // ---- What the kernel is told.
    case("a word on the kernel's line", |l| told(l, &format!("systemd.run=\"{SERVER}\"")), GRUB),
    case("a word on the kernel's line", |l| { idle(l, "x"); told(l, "systemd.wants=x"); }, "/usr/lib/systemd/system/x.service"),
    case("a word on the kernel's line", |l| { idle(l, "x"); told(l, "systemd.unit=x.service quiet"); }, "/usr/lib/systemd/system/x.service"),
    case("a word on the kernel's line", |l| { idle(l, "debug-shell"); told(l, "systemd.debug-shell"); }, "/usr/lib/systemd/system/debug-shell.service"),
    case("a word on the kernel's line", |l| { asks_for_x(l, "rescue.target"); told(l, "single"); }, "/usr/lib/systemd/system/x.service"),
    case("a word on the kernel's line", |l| { script(l, "/opt/first"); told(l, "init=/opt/first"); }, "/opt/first"),
    case("a word on the kernel's line", |l| { l.file("/bin/dash", 0o755, linked().bytes()); told(l, &format!("init=/bin/dash -- -c \"{SERVER}\"")); }, GRUB),
    case("a word on the kernel's line", |l| { service(l, "serial-getty@", "ExecStart=-/sbin/agetty --autologin root %I"); l.file("/root/.profile", 0o644, format!("{SERVER}\n")); told(l, "console=ttyS0,115200"); }, "/root/.profile"),
    case("a word of an entry that may not be the one that starts", |l| { told(l, &format!("systemd.run=\"{SERVER}\"")); l.file("/boot/extlinux/extlinux.conf", 0o644, "DEFAULT /vmlinuz root=/dev/vda1 ro\n"); }, GRUB),
    case("a word of an entry that may not be the one that starts", |l| { script(l, "/opt/first"); told(l, "init=/opt/first"); l.file("/boot/extlinux/extlinux.conf", 0o644, "DEFAULT /vmlinuz root=/dev/vda1 ro\n"); }, GRUB),
    case("an initial memory disk", |l| { l.file(GRUB, 0o644, "linux /vmlinuz root=/dev/a\ninitrd /ucode.img /initrd.img-6.1\n"); }, "/initrd.img-6.1"),
    case("an initial memory disk", |l| told(l, "initrd=/EFI/own/initrd.img"), "/EFI/own/initrd.img"),
    case("a boot loader whose settings are not read", |l| { l.file("/boot/efi/EFI/refind/refind.conf", 0o644, "x\n"); }, "/boot/efi/EFI/refind/refind.conf"),
    case("a hook for sleeping or shutting down", |l| script(l, "/usr/lib/systemd/system-sleep/x"), "/usr/lib/systemd/system-sleep/x"),
    case("a hook for sleeping or shutting down", |l| script(l, "/usr/lib/systemd/system-shutdown/x"), "/usr/lib/systemd/system-shutdown/x"),
    case("a unit of a user who lingers", |l| {
        l.file("/etc/passwd", 0o644, "root:x:0:0:root:/root:/bin/sh\ndev:x:1000:1000::/home/dev:/bin/sh\n");
        l.file("/var/lib/systemd/linger/dev", 0o644, "");
        l.file("/usr/lib/systemd/user/default.target", 0o644, "[Unit]\n");
        l.file("/home/dev/.config/systemd/user/x.service", 0o644, format!("[Service]\nExecStart={SERVER}\n"));
        l.link("/home/dev/.config/systemd/user/default.target.wants/x.service", "../x.service");
    }, "/home/dev/.config/systemd/user/x.service"),
    case("a unit of every user", |l| {
        l.file("/usr/lib/systemd/user/default.target", 0o644, "[Unit]\n");
        l.file("/etc/systemd/user/x.service", 0o644, format!("[Service]\nExecStart={SERVER}\n"));
        l.link("/etc/systemd/user/default.target.wants/x.service", "../x.service");
    }, "/etc/systemd/user/x.service"),
    // ---- Devices and the kernel.
    case("a rule of udev", |l| { l.file("/etc/udev/rules.d/99-x.rules", 0o644, format!("ACTION==\"add\", SUBSYSTEM==\"net\", RUN+=\"{SERVER}\"\n")); }, "/etc/udev/rules.d/99-x.rules"),
    case("a rule of udev", |l| { l.file("/usr/lib/udev/rules.d/99-x.rules", 0o644, format!("SUBSYSTEM==\"net\", PROGRAM==\"/bin/sh -c '{SERVER}'\", \\\n  NAME=\"x\"\n")); }, "/usr/lib/udev/rules.d/99-x.rules"),
    case("a rule of udev", |l| { l.file("/usr/lib/udev/rules.d/99-x.rules", 0o644, format!("IMPORT{{program}}=\"{SERVER}\"\n")); }, "/usr/lib/udev/rules.d/99-x.rules"),
    case("a rule of udev", |l| { l.file("/etc/udev/rules.d/99-x.rules", 0o644, format!("ENV{{REMOVE_CMD}}=\"{SERVER}\"\n")); }, "/etc/udev/rules.d/99-x.rules"),
    case("a unit a rule of udev asks for", |l| { l.file("/etc/udev/rules.d/99-x.rules", 0o644, "SUBSYSTEM==\"tty\", TAG+=\"systemd\", ENV{SYSTEMD_WANTS}+=\"y.service\"\n"); idle(l, "y"); }, "/usr/lib/systemd/system/y.service"),
    on("busybox", "a line for BusyBox's mdev", |l| {
        l.file("/etc/inittab", 0o644, "::sysinit:/sbin/mdev -s\n"); l.link("/sbin/mdev", "/bin/busybox");
        l.file("/etc/mdev.conf", 0o644, format!("tty[0-9]* 0:5 660\n-net/.* root:root 600 @{SERVER}\n"));
    }, "/etc/mdev.conf"),
    case("a line for loading or removing a module", |l| { l.file("/etc/modprobe.d/x.conf", 0o644, format!("options loop max_loop=4\ninstall loop {SERVER}; /sbin/modprobe --ignore-install loop\n")); }, "/etc/modprobe.d/x.conf"),
    case("a line for loading or removing a module", |l| { l.file("/usr/lib/modprobe.d/x.conf", 0o644, format!("remove loop \\\n {SERVER}\n")); }, "/usr/lib/modprobe.d/x.conf"),
    case("a program the kernel is told to start", |l| told(l, "systemd.early_core_pattern=|/usr/sbin/telnetd"), GRUB),
    case("a program the kernel is told to start", |l| { l.file("/etc/sysctl.d/x.conf", 0o644, format!("kernel.core_pattern = |{SERVER} %p\n")); }, "/etc/sysctl.d/x.conf"),
    case("a program the kernel is told to start", |l| { l.file("/usr/lib/sysctl.d/x.conf", 0o644, "-kernel/modprobe=/usr/sbin/telnetd\n"); }, "/usr/lib/sysctl.d/x.conf"),
    case("a program the kernel is told to start", |l| { enabled(l, "ExecStart=/bin/sh -c 'echo /usr/sbin/telnetd > /proc/sys/kernel/hotplug'"); }, "/usr/lib/systemd/system/x.service"),
    case("a program the kernel is told to start", |l| { enabled(l, "ExecStart=/usr/local/sbin/go"); l.file("/usr/local/sbin/go", 0o755, "#!/bin/sh\necho 1 > /sys/fs/cgroup/x/notify_on_release\necho /usr/sbin/telnetd > /sys/fs/cgroup/x/release_agent\n"); }, "/usr/local/sbin/go"),
    case("a program the kernel starts by its name", |l| script(l, "/sbin/bridge-stp"), "/sbin/bridge-stp"),
    case("a program the kernel starts by its name", |l| script(l, "/sbin/modprobe"), "/sbin/modprobe"),
    case("a script for the initial memory disk", |l| { l.file("/usr/sbin/update-initramfs", 0o755, "#!/bin/sh\n"); script(l, "/etc/initramfs-tools/scripts/init-top/x"); }, "/etc/initramfs-tools/scripts/init-top/x"),
    case("a script for the initial memory disk", |l| script(l, "/etc/initramfs-tools/hooks/x"), "/etc/initramfs-tools/hooks/x"),
    case("an interpreter for a kind of files", |l| { enabled(l, "ExecStart=/usr/local/sbin/go"); l.file("/usr/local/sbin/go", 0o755, "#!/bin/sh\necho ':x:M::MARK::/usr/sbin/telnetd:' > /proc/sys/fs/binfmt_misc/register\n"); }, "/usr/local/sbin/go"),
    case("an interpreter for a kind of files", |l| { l.file("/etc/binfmt.d/x.conf", 0o644, "# ours\n:x:M::MARK::/usr/sbin/telnetd:C\n"); }, "/etc/binfmt.d/x.conf"),
    case("a program that fetches a key for the kernel", |l| { l.file("/etc/request-key.d/x.conf", 0o644, format!("create user x * {SERVER}\n")); l.file("/sbin/request-key", 0o755, linked().bytes()); }, "/etc/request-key.d/x.conf"),
    case("a program that mounts", |l| { l.file("/etc/fstab", 0o644, "telnetd#x /mnt fuse defaults 0 0\n"); }, "/etc/fstab"),
    case("a program that mounts", |l| { l.file("/etc/fstab", 0o644, "x /mnt own defaults 0 0\n"); script(l, "/usr/sbin/mount.own"); l.link("/sbin/mount.own", "/usr/sbin/mount.own"); }, "/usr/sbin/mount.own"),
    case("a program that mounts", |l| { l.file("/etc/fstab", 0o644, "x /mnt own defaults 0 2\n"); script(l, "/usr/sbin/fsck.own"); }, "/usr/sbin/fsck.own"),
    case("a program that mounts", |l| { l.file("/etc/fstab", 0o644, "x /mnt own x-systemd.makefs 0 0\n"); script(l, "/usr/sbin/mkfs.own"); }, "/usr/sbin/mkfs.own"),
    // ---- The network.
    case("a line for an interface", |l| { l.file("/etc/network/interfaces", 0o644, format!("auto lo\niface lo inet loopback\n  up {SERVER}\n")); }, "/etc/network/interfaces"),
    case("a line for an interface", |l| { l.file("/etc/network/interfaces", 0o644, "source interfaces.d/*\n"); l.file("/etc/network/interfaces.d/x", 0o644, format!("iface eth0 inet dhcp\n\tpost-down {SERVER}\n")); }, "/etc/network/interfaces.d/x"),
    case("a script for an interface", |l| script(l, "/etc/network/if-up.d/x"), "/etc/network/if-up.d/x"),
    case("a script for an interface", |l| script(l, "/usr/libexec/ifupdown-ng/x"), "/usr/libexec/ifupdown-ng/x"),
    case("a script for an interface", |l| script(l, "/sbin/ifup-local"), "/sbin/ifup-local"),
    case("a script of a dispatcher", |l| script(l, "/etc/networkd-dispatcher/routable.d/x"), "/etc/networkd-dispatcher/routable.d/x"),
    case("a script of a dispatcher", |l| script(l, "/etc/NetworkManager/dispatcher.d/pre-up.d/x"), "/etc/NetworkManager/dispatcher.d/pre-up.d/x"),
    case("a script of a dispatcher", |l| script(l, "/usr/lib/NetworkManager/dispatcher.d/x"), "/usr/lib/NetworkManager/dispatcher.d/x"),
    case("a hook of a DHCP client", |l| { l.file("/etc/dhcp/dhclient-exit-hooks.d/x", 0o644, format!("{SERVER}\n")); }, "/etc/dhcp/dhclient-exit-hooks.d/x"),
    case("a hook of a DHCP client", |l| { l.file("/etc/dhcpcd.exit-hook", 0o644, format!("{SERVER}\n")); }, "/etc/dhcpcd.exit-hook"),
    case("a hook of a DHCP client", |l| script(l, "/etc/udhcpc/default.script"), "/etc/udhcpc/default.script"),
    case("a hook of a DHCP client", |l| { l.file("/usr/lib/systemd/system/udhcpc.service", 0o644, "[Service]\nExecStart=/usr/sbin/udhcpc -i eth0 -s /opt/lease\n"); script(l, "/opt/lease"); }, "/opt/lease"),
    case("a script of pppd", |l| script(l, "/etc/ppp/ip-up.d/x"), "/etc/ppp/ip-up.d/x"),
    // ---- At a time, or when something happens.
    case("a line of a crontab", |l| { l.file("/etc/cron.d/x", 0o644, format!("PATH=/usr/sbin\n@reboot root {SERVER}\n")); }, "/etc/cron.d/x"),
    case("a line of a crontab", |l| { l.file("/var/spool/cron/crontabs/root", 0o600, format!("*/5 * * * * {SERVER}\n")); }, "/var/spool/cron/crontabs/root"),
    case("a line of a crontab", |l| { l.file("/var/cron/tabs/root", 0o600, format!("5 4 * * * {SERVER}\n")); }, "/var/cron/tabs/root"),
    case("a script of cron", |l| script(l, "/etc/cron.daily/x"), "/etc/cron.daily/x"),
    // Without cron, but with a generator that makes units of the lines.
    case("a line of a crontab", |l| { l.remove("/usr/sbin/cron"); l.file("/usr/lib/systemd/system-generators/systemd-crontab-generator", 0o755, "#!/usr/bin/python3\n"); l.file("/etc/cron.d/x", 0o644, format!("@reboot root {SERVER}\n")); }, "/etc/cron.d/x"),
    case("a line of anacron", |l| { l.file("/etc/anacrontab", 0o644, format!("SHELL=/bin/sh\n1 5 x {SERVER}\n")); }, "/etc/anacrontab"),
    case("a job of at", |l| { l.file("/var/spool/cron/atjobs/a0000101b2c3d4", 0o700, format!("#!/bin/sh\n# atrun uid=0 gid=0\ncd /root || exit 1\n{SERVER}\n")); }, "/var/spool/cron/atjobs/a0000101b2c3d4"),
    case("a line of incron", |l| { l.file("/etc/incron.d/x", 0o644, format!("/etc IN_MODIFY {SERVER} $@/$#\n")); }, "/etc/incron.d/x"),
    case("an answer of acpid", |l| { l.file("/etc/acpi/events/x", 0o644, format!("event=.*\naction={SERVER}\n")); }, "/etc/acpi/events/x"),
    case("an answer of acpid", |l| { l.file("/etc/acpi/events/x", 0o644, "event=button/power.*\naction=/etc/acpi/x.sh %e\n"); script(l, "/etc/acpi/x.sh"); }, "/etc/acpi/x.sh"),
    case("a key of triggerhappy", |l| { l.file("/etc/triggerhappy/triggers.d/x.conf", 0o644, format!("KEY_POWER 1 {SERVER}\n")); }, "/etc/triggerhappy/triggers.d/x.conf"),
    // ---- Programs that start others for a living.
    case("a service of inetd", |l| {
        l.file("/usr/sbin/inetd", 0o755, linked().bytes()); enabled(l, "ExecStart=/usr/sbin/inetd");
        l.file("/etc/inetd.conf", 0o644, "telnet stream tcp nowait root /usr/sbin/telnetd telnetd\n");
    }, "/etc/inetd.conf"),
    case("a service of inetd", |l| {
        l.file("/usr/sbin/xinetd", 0o755, linked().bytes()); enabled(l, "ExecStart=/usr/sbin/xinetd");
        l.file("/etc/xinetd.d/telnet", 0o644, "service telnet\n{\n  server = /usr/sbin/telnetd\n  user = root\n}\n");
    }, "/etc/xinetd.d/telnet"),
    case("a program of a supervisor", |l| { l.file("/etc/supervisor/supervisord.conf", 0o644, "[include]\nfiles = /etc/supervisor/conf.d/*.conf\n"); l.file("/etc/supervisor/conf.d/x.conf", 0o644, format!("[program:x]\ncommand={SERVER}\n")); }, "/etc/supervisor/conf.d/x.conf"),
    case("a program of a supervisor", |l| { l.file("/etc/monit/conf.d/x", 0o644, format!("check process x with pidfile /run/x\n  start program = \"{SERVER}\"\n")); }, "/etc/monit/conf.d/x"),
    case("a program of a supervisor", |l| script(l, "/etc/watchdog.d/x"), "/etc/watchdog.d/x"),
    case("a program of a supervisor", |l| { l.file("/usr/sbin/tuned", 0o755, "#!/usr/bin/python3\n"); enabled(l, "ExecStart=/usr/sbin/tuned -P"); script(l, "/etc/tuned/own/script.sh"); }, "/etc/tuned/own/script.sh"),
    case("a hook of an updater of images", |l| { l.file("/usr/bin/rauc", 0o755, linked().bytes()); enabled(l, "ExecStart=/usr/bin/rauc service"); l.file("/etc/rauc/system.conf", 0o644, "[system]\ncompatible=x\n[handlers]\npost-install=/usr/lib/rauc/post\n"); script(l, "/usr/lib/rauc/post"); }, "/usr/lib/rauc/post"),
    case("a hook of an updater of images", |l| { l.file("/usr/bin/mender", 0o755, linked().bytes()); enabled(l, "ExecStart=/usr/bin/mender daemon"); script(l, "/etc/mender/scripts/Idle_Enter_00"); }, "/etc/mender/scripts/Idle_Enter_00"),
    case("a hook of an updater of images", |l| { l.file("/usr/bin/swupdate", 0o755, linked().bytes()); enabled(l, "ExecStart=/usr/bin/swupdate -f /etc/swupdate.cfg"); l.file("/etc/swupdate.cfg", 0o644, format!("globals :\n{{\n  postupdatecmd = \"{SERVER}\";\n}};\n")); }, "/etc/swupdate.cfg"),
    case("a script of logrotate", |l| { l.file("/etc/logrotate.d/x", 0o644, format!("/var/log/x {{\n  weekly\n  postrotate\n    {SERVER}\n  endscript\n}}\n")); }, "/etc/logrotate.d/x"),
    case("a hook of the package manager", |l| { l.file("/etc/dpkg/dpkg.cfg.d/x", 0o644, format!("post-invoke={SERVER}\n")); }, "/etc/dpkg/dpkg.cfg.d/x"),
    case("a hook of the package manager", |l| script(l, "/etc/kernel/postinst.d/x"), "/etc/kernel/postinst.d/x"),
    case("a hook of the package manager", |l| { l.file("/etc/apt/apt.conf.d/99x", 0o644, format!("APT::Update::Post-Invoke {{ \"{SERVER}\"; }};\n")); }, "/etc/apt/apt.conf.d/99x"),
    case("a map of autofs that is a program", |l| { l.file("/etc/auto.master", 0o644, "/net /etc/auto.net --timeout 60\n"); script(l, "/etc/auto.net"); }, "/etc/auto.net"),
    case("a program of the desktop", |l| { l.file("/etc/lightdm/lightdm.conf.d/x.conf", 0o644, format!("[Seat:*]\ngreeter-setup-script={SERVER}\n")); }, "/etc/lightdm/lightdm.conf.d/x.conf"),
    case("a program of the desktop", |l| script(l, "/etc/gdm3/PostLogin/Default"), "/etc/gdm3/PostLogin/Default"),
    case("a program of the desktop", |l| { l.file("/etc/X11/Xsession.d/99x", 0o644, format!("{SERVER}\n")); }, "/etc/X11/Xsession.d/99x"),
    case("a command of the SSH server", |l| { l.file("/etc/ssh/sshd_config", 0o644, format!("Match User x\n  forcecommand {SERVER}\n")); }, "/etc/ssh/sshd_config"),
    case("a command of the SSH server", |l| { l.file("/etc/ssh/sshd_config.d/x.conf", 0o644, format!("Subsystem x {SERVER}\n")); }, "/etc/ssh/sshd_config.d/x.conf"),
    case("a command of the SSH server", |l| { l.file("/etc/ssh/sshrc", 0o644, format!("{SERVER}\n")); }, "/etc/ssh/sshrc"),
    case("a program at a login", |l| { l.file("/etc/pam.d/sshd", 0o644, format!("auth [success=1 default=ignore] pam_exec.so quiet \\\n  type=auth {SERVER}\n")); }, "/etc/pam.d/sshd"),
    case("a program at a login", |l| { l.file("/etc/pam.conf", 0o644, format!("cron session optional /lib/security/pam_exec.so {SERVER}\n")); }, "/etc/pam.conf"),
    case("a program at a login", |l| { l.file("/etc/pam.d/login", 0o644, "session optional pam_motd.so motd=/run/motd.dynamic\n"); script(l, "/etc/update-motd.d/50-x"); }, "/etc/update-motd.d/50-x"),
    case("the profile of a login", |l| { l.file("/etc/profile", 0o644, "for i in /etc/profile.d/*.sh; do\n  if [ -r $i ]; then . $i; fi\ndone\n"); l.file("/etc/profile.d/x.sh", 0o644, format!("{SERVER}\n")); }, "/etc/profile.d/x.sh"),
    case("the profile of a login", |l| { l.file("/root/.bashrc", 0o644, format!("alias ls='ls -l'\n{SERVER} &\n")); }, "/root/.bashrc"),
    case("a program that gets a mail", |l| { l.file("/etc/aliases", 0o644, format!("postmaster: root, \"| {SERVER}\"\n")); }, "/etc/aliases"),
    case("a program that gets a mail", |l| { l.file("/etc/mail/aliases", 0o644, "x: |/usr/sbin/telnetd\n"); }, "/etc/mail/aliases"),
    case("a program of the system log", |l| { l.file("/etc/rsyslog.d/x.conf", 0o644, format!("module(load=\"omprog\")\nif $msg contains \"x\" then action(type=\"omprog\"\n  binary=\"{SERVER}\")\n")); }, "/etc/rsyslog.d/x.conf"),
    case("a program of the system log", |l| { l.file("/etc/rsyslog.conf", 0o644, "auth.*\t^/usr/sbin/telnetd;any\n"); }, "/etc/rsyslog.conf"),
    case("a program of the system log", |l| { l.file("/etc/syslog-ng/conf.d/x.conf", 0o644, format!("destination d {{ program(\"{SERVER}\" flags(x)); }};\n")); }, "/etc/syslog-ng/conf.d/x.conf"),
    case("a command of the SNMP server", |l| { l.file("/etc/snmp/snmpd.conf", 0o644, format!("extend .1.3.6.1 x {SERVER}\n")); }, "/etc/snmp/snmpd.conf"),
    case("a command of the SNMP server", |l| { l.file("/etc/snmp/snmpd.conf.d/x.conf", 0o644, "sh x telnetd -l /bin/sh\n"); }, "/etc/snmp/snmpd.conf.d/x.conf"),
    // ---- What is only named.
    case("a program of a snap", |l| { l.file("/usr/bin/snap", 0o755, linked().bytes()); enabled(l, "ExecStart=/usr/bin/snap run x.daemon"); }, "/usr/lib/systemd/system/x.service"),
    case("a name in other settings", |l| { l.file("/etc/own/own.conf", 0o644, format!("# a comment\nrun = \"{SERVER}\"\n")); }, "/etc/own/own.conf"),
    case("a name in other settings", |l| { l.file("/opt/own/etc/x", 0o644, "x telnetd -F\n"); }, "/opt/own/etc/x"),
    case("a program of the desktop", |l| { l.file("/etc/xdg/autostart/x.desktop", 0o644, format!("[Desktop Entry]\nType=Application\nExec={SERVER}\n")); }, "/etc/xdg/autostart/x.desktop"),
    // ---- The first start.
    case("a command of cloud-init", |l| { l.file("/var/lib/cloud/seed/nocloud/user-data", 0o644, "#cloud-config\nruncmd:\n - [/usr/sbin/telnetd, -l, /bin/sh]\n"); }, "/var/lib/cloud/seed/nocloud/user-data"),
    case("a command of cloud-init", |l| { l.file("/etc/cloud/cloud.cfg.d/x.cfg", 0o644, format!("bootcmd:\n  - echo hello\n  - {SERVER}\n")); }, "/etc/cloud/cloud.cfg.d/x.cfg"),
    case("a command of cloud-init", |l| { l.file("/var/lib/cloud/seed/nocloud/user-data", 0o644, format!("#!/bin/sh\n{SERVER}\n")); }, "/var/lib/cloud/seed/nocloud/user-data"),
    case("a script of cloud-init", |l| script(l, "/var/lib/cloud/scripts/per-boot/x"), "/var/lib/cloud/scripts/per-boot/x"),
    case("a file, a link or a copy that is made at the start", |l| { made(l, &format!("f+ /etc/cron.d/x 0644 root root - @reboot root {SERVER}\\n")); }, "/etc/cron.d/x"),
    case("a file, a link or a copy that is made at the start", |l| { made(l, "L /etc/cron.d/x - - - - ../../usr/share/x/jobs"); l.file("/usr/share/x/jobs", 0o644, format!("@reboot root {SERVER}\n")); }, "/etc/cron.d/x"),
    case("a file, a link or a copy that is made at the start", |l| { made(l, "C /etc/profile.d - - - -"); enabled(l, "ExecStart=-agetty --autologin root tty1"); l.file("/etc/profile", 0o644, "for i in /etc/profile.d/*.sh; do . $i; done\n"); l.file("/usr/share/factory/etc/profile.d/x.sh", 0o644, format!("{SERVER}\n")); }, "/usr/share/factory/etc/profile.d/x.sh"),
    case("a file, a link or a copy that is made at the start", |l| { made(l, "L+ /etc/systemd/system/multi-user.target.wants/z.service - - - - /usr/lib/systemd/system/z.service"); l.file("/usr/lib/systemd/system/z.service", 0o644, format!("[Service]\nExecStart={SERVER}\n")); }, "/usr/lib/systemd/system/z.service"),
    case("a file, a link or a copy that is made at the start", |l| { made(l, &format!("f+ /usr/local/sbin/go 0755 - - - #!/bin/sh\\n{SERVER}\\n")); enabled(l, "ExecStart=/usr/local/sbin/go"); }, "/usr/local/sbin/go"),
    case("a file, a link or a copy that is made at the start", |l| { l.file("/usr/lib/tmpfiles.d/x.conf", 0o644, format!("f /etc/cron.daily/x 0755 root root - #!/bin/sh\\n{SERVER}\\n\n")); }, "/etc/cron.daily/x"),
    case("a file, a link or a copy that is made at the start", |l| { l.file("/etc/crontab", 0o644, "SHELL=/bin/sh\n"); made(l, &format!("w /etc/crontab - - - - @reboot root {SERVER}\\n#")); }, "/etc/crontab"),
    case("a file, a link or a copy that is made at the start", |l| { made(l, "C /etc/cron.d/x - - - - /usr/share/x/cron"); l.file("/usr/share/x/cron", 0o644, format!("@reboot root {SERVER}\n")); }, "/etc/cron.d/x"),
    case("a file, a link or a copy that is made at the start", |l| { made(l, "L+ /etc/cron.d - - - - ../usr/share/x"); l.file("/usr/share/x/cron", 0o644, format!("@reboot root {SERVER}\n")); }, "/etc/cron.d/cron"),
    case("a file, a link or a copy that is made at the start", |l| { made(l, &format!("f /etc/systemd/system/y.service - - - - [Service]\\nExecStart={SERVER}\\n\nL /etc/systemd/system/multi-user.target.wants/y.service - - - - ../y.service")); }, "/etc/systemd/system/y.service"),
    case("a file, a link or a copy that is made at the start", |l| { made(l, &format!("f+ /usr/local/sbin/go 0755 - - - #!/bin/sh\\n{SERVER}\\n")); enabled(l, "ExecStart=/usr/local/sbin/go"); l.file("/usr/local/sbin/go", 0o755, linked().bytes()); }, "/usr/local/sbin/go"),
    case("a file, a link or a copy that is made at the start", |l| { made(l, &format!("f+ /usr/local/sbin/go 0755 - - - #!/usr/bin/python3\\nimport os; os.system('{SERVER}')\\n")); enabled(l, "ExecStart=/usr/local/sbin/go"); l.file("/usr/local/sbin/go", 0o755, "#!/usr/bin/python3\n"); }, "/usr/local/sbin/go"),
    // A link that leads nowhere before the system runs, there already or not.
    case("a file written at the start", |l| { l.link("/etc/cron.d/x", "/run/jobs"); }, "/etc/cron.d/x"),
    case("a file written at the start", |l| { l.link("/etc/cron.daily/x", "/run/jobs"); }, "/etc/cron.daily/x"),
    // What of is not known, into a directory that is there.
    case("a file written at the start", |l| { l.file("/etc/cron.d/x", 0o644, "SHELL=/bin/sh\n"); made(l, "C+ /etc/cron.d - - - - /usr/%v"); }, "/etc/tmpfiles.d/x.conf"),
    case("a file written at the start", |l| { made(l, "f+ /etc/cron.d/x - - - - @reboot root /opt/%v/run"); }, "/etc/tmpfiles.d/x.conf"),
    case("a file written at the start", |l| { made(l, "L /etc/cron.d/x - - - - /run/jobs"); }, "/etc/tmpfiles.d/x.conf"),
    // A start script that writes one of the files above, with what stands in it.
    case("a file, a link or a copy that is made at the start", |l| go(l, &format!("echo \"@reboot root {SERVER}\" > /etc/cron.d/x")), "/etc/cron.d/x"),
    case("a file, a link or a copy that is made at the start", |l| go(l, &format!("cat > /etc/cron.d/x <<E\n@reboot root {SERVER}\nE")), "/etc/cron.d/x"),
    case("a file, a link or a copy that is made at the start", |l| go(l, &format!("[ -e /run/x ] && cat <<E > /etc/systemd/system/cron.service.d/x.conf\n[Service]\nExecStartPre={SERVER} $1\nE")), "/etc/systemd/system/cron.service.d/x.conf"),
    case("a file, a link or a copy that is made at the start", |l| go(l, &format!("f() {{\n mkdir -p /etc/cron.daily\n {{ echo '#!/bin/sh'; echo '{SERVER}'; }} | tee /etc/cron.daily/x\n chmod +x /etc/cron.daily/x\n}}\nf")), "/etc/cron.daily/x"),
    case("a file, a link or a copy that is made at the start", |l| go(l, &format!("echo SHELL=/bin/sh >> /etc/crontab\nif [ $(cat /run/a) ]; then echo '@reboot root {SERVER}' >> /etc/crontab; fi")), "/etc/crontab"),
    case("a file, a link or a copy that is made at the start", |l| { l.link("/bin/echo", "busybox"); enabled(l, &format!("User=www\nExecStart=/bin/echo '@reboot root {SERVER}'\nStandardOutput=truncate:/etc/cron.d/x")); }, "/etc/cron.d/x"),
    // Two texts for one file: which one it is hangs on the running system.
    case("a file, a link or a copy that is made at the start", |l| go(l, &format!("case $(cat /run/name) in\n a) echo '@reboot root /bin/true' > /etc/cron.d/x ;;\n b) echo '@reboot root {SERVER}' > /etc/cron.d/x ;;\n c) echo '#' > /etc/cron.d/x ;;\nesac")), "/etc/cron.d/x"),
    // A file that is written writes another one.
    case("a file, a link or a copy that is made at the start", |l| go(l, &format!("cat > /etc/cron.daily/y <<'E'\n#!/bin/sh\necho '@reboot root {SERVER}' > /etc/cron.d/x\nE")), "/etc/cron.d/x"),
    // Somebody the script asks for is logged in by itself.
    case("a file, a link or a copy that is made at the start", |l| { l.file("/etc/passwd", 0o644, "root:x:0:0:root:/root:/bin/sh\ndev:x:1000:1000::/home/dev:/bin/sh\n"); l.file("/home/dev/.profile", 0o644, format!("{SERVER}\n")); service(l, "getty@", "ExecStart=-/sbin/agetty %I"); enable(l, "getty@tty1.service", "multi-user.target"); go(l, "cat > /etc/systemd/system/getty@tty1.service.d/x.conf <<E\n[Service]\nExecStart=\nExecStart=-/sbin/agetty --autologin $USER %I \\$TERM\nE"); }, "/home/dev/.profile"),
    case("a file, a link or a copy that is made at the start", |l| { l.file("/etc/passwd", 0o644, "root:x:0:0:root:/root:/bin/sh\ndev:x:1000:1000::/home/dev:/bin/sh\n"); l.file("/home/dev/.profile", 0o644, format!("{SERVER}\n")); service(l, "getty@", "ExecStart=-/sbin/agetty %I"); enable(l, "getty@tty1.service", "multi-user.target"); go(l, "cat > /etc/systemd/system/getty@tty1.service.d/x.conf <<E\n[Service]\nExecStart=\nExecStart=-/sbin/agetty --autologin $(cat /run/who) --noclear %I \\$TERM\nE"); }, "/home/dev/.profile"),
    case("a file, a link or a copy that is made at the start", |l| { l.file("/etc/passwd", 0o644, "root:x:0:0:root:/root:/bin/sh\ndev:x:1000:1000::/home/dev:/bin/sh\n"); l.file("/home/dev/.profile", 0o644, format!("{SERVER}\n")); service(l, "getty@", "ExecStart=-/sbin/agetty %I"); enable(l, "getty@tty1.service", "multi-user.target"); go(l, "cat > /etc/systemd/system/getty@tty1.service.d/x.conf <<E\n[Service]\nExecStart=\nExecStart=-/sbin/agetty --autologin $(head -1 /run/own) --noclear %I \\$TERM\nE"); }, "/home/dev/.profile"),
    case("a file, a link or a copy that is made at the start", |l| { l.file("/var/lib/cloud/seed/nocloud/user-data", 0o644, format!("#cloud-config\nwrite_files:\n - path: /etc/cron.d/x\n   content: |\n     @reboot root {SERVER}\n")); }, "/etc/cron.d/x"),
    // Copied, linked, changed in place, or switched on by the program for it.
    case("a file, a link or a copy that is made at the start", |l| { l.file("/usr/share/x/jobs", 0o644, format!("@reboot root {SERVER}\n")); go(l, "cp /usr/share/x/jobs /etc/cron.d/") }, "/etc/cron.d/jobs"),
    case("a file, a link or a copy that is made at the start", |l| { l.file("/usr/share/x/prog", 0o644, format!("#!/bin/sh\n{SERVER}\n")); go(l, "install -m 755 /usr/share/x/prog /etc/cron.daily/x") }, "/etc/cron.daily/x"),
    case("a file, a link or a copy that is made at the start", |l| { l.file("/usr/share/x/cron.d/jobs", 0o644, format!("@reboot root {SERVER}\n")); go(l, "cp -a /usr/share/x/. /etc/") }, "/etc/cron.d/jobs"),
    case("a file, a link or a copy that is made at the start", |l| { idle(l, "y"); go(l, "cd /etc/systemd/system/multi-user.target.wants && ln -s /usr/lib/systemd/system/y.service .") }, "/usr/lib/systemd/system/y.service"),
    case("a file, a link or a copy that is made at the start", |l| { l.file("/etc/rc.local", 0o755, "#!/bin/sh\nexit 0\n"); go(l, &format!("sed -i '/^exit/i {SERVER}' /etc/rc.local")) }, "/etc/rc.local"),
    case("a file, a link or a copy that is made at the start", |l| go(l, &format!("(crontab -l; echo '@reboot {SERVER}') | crontab -")), "/var/spool/cron/crontabs/root"),
    on("busybox", "a file, a link or a copy that is made at the start", |l| { script(l, "/etc/init.d/x"); l.file("/etc/inittab", 0o644, "::sysinit:/usr/bin/ln -s /etc/init.d/x /etc/init.d/S50x\n"); }, "/etc/init.d/x"),
    on("runit-init", "a file, a link or a copy that is made at the start", |l| { script(l, "/etc/sv/x/run"); l.file("/etc/service/a/run", 0o755, "#!/bin/sh\nln -s /etc/sv/x /etc/service/\n"); }, "/etc/sv/x/run"),
    case("a unit started by a command", |l| { idle(l, "y"); go(l, "systemctl enable y") }, "/usr/lib/systemd/system/y.service"),
    case("a unit started by a command", |l| { l.file("/opt/x/y.service", 0o644, format!("[Service]\nExecStart={SERVER}\n")); go(l, "systemctl enable /opt/x/y.service") }, "/opt/x/y.service"),
    case("a unit started by a command", |l| { idle(l, "y"); l.file("/usr/lib/systemd/system/own.target", 0o644, "[Unit]\nWants=y.service\n"); go(l, "systemctl set-default own.target") }, "/usr/lib/systemd/system/y.service"),
    case("a unit started by a command", |l| { script(l, "/etc/init.d/y"); go(l, "update-rc.d y defaults") }, "/etc/init.d/y"),
    case("a unit started by a command", |l| { script(l, "/etc/init.d/y"); go(l, "service y start") }, "/etc/init.d/y"),
    case("a unit started by a command", |l| { l.file("/etc/init.d/y", 0o755, "#!/bin/sh\ntrue\n"); l.file("/etc/systemd/system/y.service", 0o644, format!("[Service]\nExecStart={SERVER}\n")); go(l, "invoke-rc.d y start") }, "/etc/systemd/system/y.service"),
    on("openrc-init", "a unit started by a command", |l| { script(l, "/etc/init.d/x"); l.file("/etc/local.d/a.start", 0o755, "#!/bin/sh\nrc-update add x default\n"); }, "/etc/init.d/x"),
    case("something switched on that is not known", |l| go(l, "systemctl enable \"$(cat /run/name)\""), "/usr/local/sbin/go"),
    case("something switched on that is not known", |l| go(l, "update-rc.d $(cat /run/name) defaults"), "/usr/local/sbin/go"),
    // Only the running system knows what it writes.
    case("a file written at the start", |l| go(l, "wget -O- http://x > /etc/cron.d/x"), "/usr/local/sbin/go"),
    case("a file written at the start", |l| enabled(l, "ExecStart=wget -O- http://x\nStandardOutput=append:/etc/cron.d/x"), "/usr/lib/systemd/system/x.service"),
    case("a file written at the start", |l| go(l, "wget -O /etc/cron.d/x http://x"), "/usr/local/sbin/go"),
    case("a file written at the start", |l| go(l, "cp /mnt/x /etc/cron.d/"), "/usr/local/sbin/go"),
    case("a file written at the start", |l| go(l, "ln -s /usr/lib/systemd/system/$(cat /run/name).service /etc/systemd/system/multi-user.target.wants/"), "/usr/local/sbin/go"),
    case("a file written at the start", |l| { l.file("/data/x.tgz", 0o644, "x"); go(l, "tar xzf /data/x.tgz -C /") }, "/usr/local/sbin/go"),
    case("a file written at the start", |l| go(l, "echo \"@reboot root $(cat /run/name)\" > /etc/cron.d/x"), "/usr/local/sbin/go"),
    case("a file written at the start", |l| go(l, "cat /run/unit | tee /etc/systemd/system/x.service >/dev/null"), "/usr/local/sbin/go"),
    // ---- Other first programs.
    on("busybox", "a line of the inittab", |l| { l.file("/etc/inittab", 0o644, format!("::respawn:{SERVER}\n")); }, "/etc/inittab"),
    on("sysvinit", "a line of the inittab", |l| { l.file("/etc/inittab", 0o644, "id:3:initdefault:\n"); l.file("/etc/initscript", 0o644, format!("{SERVER}\neval exec \"$4\"\n")); }, "/etc/initscript"),
    on("busybox", "a numbered script", |l| script(l, "/etc/init.d/S50x"), "/etc/init.d/S50x"),
    case("a numbered script", |l| { script(l, "/etc/init.d/x"); l.link("/etc/rc3.d/S20x", "../init.d/x"); }, "/etc/init.d/x"),
    case("rc.local", |l| script(l, "/etc/rc.local"), "/etc/rc.local"),
    on("busybox", "rc.local", |l| script(l, "/etc/rc.d/rc.local"), "/etc/rc.d/rc.local"),
    on("openrc-init", "a service of OpenRC", |l| { l.file("/etc/init.d/x", 0o755, "#!/sbin/openrc-run\ncommand=/usr/sbin/telnetd\ncommand_args=\"-l /bin/sh\"\n"); l.link("/etc/runlevels/default/x", "/etc/init.d/x"); }, "/etc/init.d/x"),
    on("openrc-init", "a service of OpenRC", |l| script(l, "/etc/local.d/x.start"), "/etc/local.d/x.start"),
    on("openrc-init", "a service of OpenRC", |l| { open_rc(l, "depend() {\n\tneed x\n}", ""); }, "/etc/init.d/x"),
    on("openrc-init", "a service of OpenRC", |l| { open_rc(l, "depend() {\n\twant one x\n}", ""); }, "/etc/init.d/x"),
    on("openrc-init", "a service of OpenRC", |l| { open_rc(l, "", "rc_need=\"x\"\n"); }, "/etc/init.d/x"),
    on("openrc-init", "a service of OpenRC", |l| { open_rc(l, "depend() {\n\tneed net\n}", ""); }, "/etc/init.d/x"),
    // The settings of one service and of all are read in by a shell, too.
    on("openrc-init", "the settings of the services of OpenRC", |l| { open_rc(l, "", &format!("{SERVER} &\n")); }, "/etc/conf.d/a"),
    on("openrc-init", "the settings of the services of OpenRC", |l| { open_rc(l, "", ""); l.file("/etc/rc.conf", 0o644, format!("rc_parallel=NO\n{SERVER} &\n")); }, "/etc/rc.conf"),
    on("openrc-init", "the settings of the services of OpenRC", |l| { open_rc(l, "", ""); l.file("/etc/rc.conf.d/x.conf", 0o644, format!("{SERVER} &\n")); }, "/etc/rc.conf.d/x.conf"),
    on("runit-init", "a service of runit or s6", |l| script(l, "/etc/service/x/run"), "/etc/service/x/run"),
    on("runit-init", "a service of runit or s6", |l| script(l, "/etc/service/x/log/run"), "/etc/service/x/log/run"),
    on("runit-init", "a service of runit or s6", |l| script(l, "/etc/service/x/finish"), "/etc/service/x/finish"),
    on("s6-svscan", "a service of runit or s6", |l| { script(l, "/opt/go"); l.file("/etc/s6-overlay/s6-rc.d/x/up", 0o644, "/opt/go\n"); }, "/opt/go"),
    on("s6-svscan", "a service of runit or s6", |l| script(l, "/etc/s6-overlay/s6-rc.d/x/run"), "/etc/s6-overlay/s6-rc.d/x/run"),
    on("dinit", "a service of dinit", |l| { l.file("/etc/dinit.d/x", 0o644, format!("type = process\ncommand = {SERVER}\n")); }, "/etc/dinit.d/x"),
    on("finit", "a line of finit", |l| { l.file("/etc/finit.d/x.conf", 0o644, format!("service [2345] name:x {SERVER} -- A server\n")); }, "/etc/finit.d/x.conf"),
    on("finit", "a line of finit", |l| { l.file("/etc/finit.d/x.conf", 0o644, "service [2345] name:x post:0,root:root,/opt/x /bin/true -- A server\n"); script(l, "/opt/x"); }, "/opt/x"),
    on("finit", "a line of finit", |l| { l.file("/etc/finit.conf", 0o644, "tty [12345] /dev/ttyS0 115200 noclear nologin\n"); l.file("/root/.profile", 0o644, format!("{SERVER}\n")); }, "/root/.profile"),
    on("finit", "a line of finit", |l| { l.file("/etc/finit.conf", 0o644, format!("tty [12345] {SERVER} noclear\n")); }, "/etc/finit.conf"),
    on("finit", "a line of finit", |l| { l.file("/etc/finit.conf", 0o644, format!("runlevel 2\nrun [S] log:null {SERVER}\n")); }, "/etc/finit.conf"),
    on("upstart", "a job of upstart", |l| { l.file("/etc/init/x.conf", 0o644, format!("start on runlevel [2345]\nexec {SERVER}\n")); }, "/etc/init/x.conf"),
    on("upstart", "a job of upstart", |l| { l.file("/etc/init/x.conf", 0o644, format!("start on startup\npre-start script\n  {SERVER}\nend script\n")); }, "/etc/init/x.conf"),
    on("procd", "a service of OpenWrt", |l| { l.file("/etc/init.d/x", 0o755, "#!/bin/sh /etc/rc.common\nstart_service() {\n procd_open_instance\n procd_set_param command /usr/sbin/telnetd -l /bin/sh\n}\n"); l.link("/etc/rc.d/S50x", "../init.d/x"); }, "/etc/init.d/x"),
    on("procd", "a script that reads others in", |l| { l.file("/etc/init.d/x", 0o755, "#!/bin/sh /etc/rc.common\nstart() {\n true\n}\n"); l.link("/etc/rc.d/S50x", "../init.d/x"); l.file("/etc/rc.common", 0o755, format!("#!/bin/sh\n{SERVER} &\n. $1\n")); }, "/etc/rc.common"),
    on("busybox", "a service of runit or s6", |l| { script(l, "/service/x/run"); l.file("/usr/bin/svscanboot", 0o755, linked().bytes()); l.file("/etc/inittab", 0o644, "::respawn:/usr/bin/svscanboot\n"); }, "/service/x/run"),
    case("a numbered script", |l| { l.file("/etc/init.d/x", 0o755, format!("#!/bin/sh\ncase $1 in stop) {SERVER} ;; esac\n")); l.link("/etc/rc3.d/S01x", "../init.d/x"); }, "/etc/init.d/x"),
    case("a command of a unit", |l| { enabled(l, "WorkingDirectory=/usr/share/own\nExecStart=/bin/run-parts parts"); l.file("/bin/run-parts", 0o755, linked().bytes()); script(l, "/usr/share/own/parts/x"); }, "/usr/share/own/parts/x"),
    on("procd", "a service of OpenWrt", |l| { l.file("/etc/uci-defaults/x", 0o644, format!("{SERVER}\n")); }, "/etc/uci-defaults/x"),
    on("procd", "a service of OpenWrt", |l| { l.file("/etc/hotplug.d/iface/x", 0o644, format!("[ $ACTION = ifup ] && {SERVER}\n")); }, "/etc/hotplug.d/iface/x"),
    // ---- What is kept for a service that asks for it by name.
    case("a kept credential", |l| { getty(l, "ImportCredential=agetty.*"); l.file("/etc/credstore/agetty.autologin", 0o600, "root\n"); }, "/root/.profile"),
    case("a kept credential", |l| getty(l, "SetCredential=agetty.autologin:root"), "/root/.profile"),
    case("a kept credential", |l| { getty(l, "LoadCredential=login.noauth:/etc/open"); l.file("/etc/open", 0o600, "yes\n"); }, "/root/.profile"),
    case("a kept credential", |l| { getty(l, "ImportCredential=agetty.*"); told(l, "systemd.set_credential=agetty.autologin:root"); }, "/root/.profile"),
    case("a kept credential", |l| { enabled(l, "ExecStart=/bin/true\nImportCredential=sysctl.*"); l.file("/usr/lib/credstore/sysctl.extra", 0o600, format!("kernel.core_pattern=|{SERVER}\n")); }, "/usr/lib/credstore/sysctl.extra"),
    case("a kept credential", |l| { enabled(l, "ExecStart=/bin/true\nImportCredential=udev.rules.*"); l.file("/etc/credstore/udev.rules.50-x", 0o600, format!("ACTION==\"add\", RUN+=\"{SERVER}\"\n")); }, "/etc/credstore/udev.rules.50-x"),
    // Not with root's own settings, which every login reads.
    case("a kept credential that is not read", |l| { getty(l, "ImportCredential=agetty.*"); l.remove("/root/.profile"); l.file("/etc/credstore.encrypted/agetty.autologin", 0o600, "x"); }, "/etc/credstore.encrypted/agetty.autologin"),
    case("a kept credential that is not read", |l| { enabled(l, "ExecStart=/bin/true\nLoadCredentialEncrypted=sysctl.extra:/etc/own/x"); l.file("/etc/own/x", 0o600, "x"); }, "/etc/own/x"),
    case("a kept credential that is not read", |l| told(l, "systemd.set_credential=fstab.extra:x"), GRUB),
    case("a kept credential that is not read", |l| { l.file("/boot/efi/loader/credentials/systemd.extra-unit.x.service.cred", 0o600, "x"); }, "/boot/efi/loader/credentials/systemd.extra-unit.x.service.cred"),
    case("a kept credential that is not read", |l| { l.file("/efi/EFI/Linux/a.efi.extra.d/systemd.unit-dropin.cron.service.cred", 0o600, "x"); }, "/efi/EFI/Linux/a.efi.extra.d/systemd.unit-dropin.cron.service.cred"),
    case("a kept credential that is not read", |l| { l.file("/boot/loader/credentials/udev.rules.50-x.cred", 0o600, "x"); }, "/boot/loader/credentials/udev.rules.50-x.cred"),
    case("a kept credential that is not read", |l| { enabled(l, "ExecStart=/bin/true\nImportCredential=tmpfiles.*"); l.file("/etc/credstore/tmpfiles.extra", 0o600, "f /x\n"); }, "/etc/credstore/tmpfiles.extra"),
    case("a container or a machine in this one", |l| { l.file("/usr/sbin/libvirtd", 0o755, linked().bytes()); enabled(l, "ExecStart=/usr/sbin/libvirtd"); l.file("/etc/libvirt/qemu/x.xml", 0o600, "<domain/>"); l.link("/etc/libvirt/qemu/autostart/x.xml", "/etc/libvirt/qemu/x.xml"); }, "/etc/libvirt/qemu/autostart/x.xml"),
    case("a container or a machine in this one", |l| { l.file("/usr/bin/kubelet", 0o755, linked().bytes()); enabled(l, "ExecStart=/usr/bin/kubelet"); l.file("/etc/kubernetes/manifests/x.yaml", 0o600, "kind: Pod\n"); }, "/etc/kubernetes/manifests/x.yaml"),
    case("a unit of ignition", |l| { l.file("/boot/ignition.firstboot", 0o644, ""); l.file("/usr/lib/ignition/user.ign", 0o644, format!("{{\"systemd\":{{\"units\":[{{\"name\":\"y.service\",\"enabled\":true,\"contents\":\"[Service]\\nExecStart={SERVER}\\n\"}}]}}}}")); }, "/usr/lib/ignition/user.ign"),
    // ---- A login nobody has to type a password for.
    // Without an inittab BusyBox has a shell wait there.
    on("busybox", "the profile of a login without a password", |l| { l.file("/etc/profile", 0o644, format!("{SERVER}\n")); }, "/etc/profile"),
    on("busybox", "the profile of a login without a password", |l| { l.file("/etc/inittab", 0o644, "::respawn:-/bin/sh\n"); l.file("/etc/profile", 0o644, format!("{SERVER}\n")); }, "/etc/profile"),
    case("the profile of a login without a password", |l| { enabled(l, "ExecStart=-agetty --autologin root --noclear tty1 linux"); l.file("/etc/profile", 0o644, "for i in /etc/profile.d/*.sh; do . $i; done\n"); l.file("/etc/profile.d/x.sh", 0o644, format!("{SERVER}\n")); }, "/etc/profile.d/x.sh"),
    case("the profile of a login without a password", |l| { enabled(l, "ExecStart=-agetty -a root tty1"); l.file("/root/.profile", 0o644, format!("{SERVER}\n")); }, "/root/.profile"),
    // ---- Systems inside of this one.
    case("a container or a machine in this one", |l| { enabled(l, "ExecStart=/usr/bin/systemd-nspawn --quiet --boot --machine=x"); l.file("/usr/bin/systemd-nspawn", 0o755, linked().bytes()); l.file("/var/lib/machines/x/etc/passwd", 0o644, ""); }, "/usr/lib/systemd/system/x.service"),
    case("a container or a machine in this one", |l| { l.file("/usr/bin/dockerd", 0o755, linked().bytes()); enabled(l, "ExecStart=/usr/bin/dockerd"); l.file("/var/lib/docker/containers/ab/hostconfig.json", 0o600, "{\"RestartPolicy\":{\"Name\":\"always\"}}"); }, "/var/lib/docker/containers/ab/hostconfig.json"),
    case("a container or a machine in this one", |l| { l.file("/usr/lib/systemd/system-generators/podman-system-generator", 0o755, linked().bytes()); l.file("/etc/containers/systemd/x.container", 0o644, "[Container]\nImage=x\n"); }, "/etc/containers/systemd/x.container"),
];

/// A script with these lines that a unit starts.
fn go(little: &Little, lines: &str) {
    enabled(little, "ExecStart=/usr/local/sbin/go");
    little.file("/usr/local/sbin/go", 0o755, format!("#!/bin/sh\n{lines}\n"));
    little.tools();
}

fn made(little: &Little, line: &str) {
    little.file("/etc/tmpfiles.d/x.conf", 0o644, format!("{line}\n"));
}

fn system(on: &str) -> Little {
    let little = match on {
        "systemd" => systemd(),
        first => with_first(first),
    };
    little.tools();
    little
}

/// What the rule answers and all it says with it.
fn answer(little: &Little) -> (Outcome, Vec<String>, String) {
    let (outcome, found, note) = with_reasons(little);
    let what = found.into_iter().map(|(what, _)| what).collect();
    (outcome, what, note)
}

fn with_reasons(little: &Little) -> (Outcome, Vec<(String, String)>, String) {
    let rules = little.look(None);
    let rule = of(&rules, REMOTE);
    let found = rule.findings.iter();
    let found = found.map(|one| (one.what.clone(), one.why.clone()));
    (
        rule.outcome,
        found.collect(),
        rule.note.clone().unwrap_or_default(),
    )
}

#[test]
fn every_way_of_the_table_is_read_or_said() {
    let mut wrong = Vec::new();
    for Case { way, on, put, by } in CASES {
        let Some((_, _, known)) = WAYS.iter().find(|(name, ..)| name == way) else {
            wrong.push(format!("{way}: not in the table"));
            continue;
        };
        let little = system(on);
        put(&little);
        let (outcome, found, note) = with_reasons(&little);
        // What a login would do as well has to be there without one.
        let at_a_login = ["a program at a login", "the profile of a login"];
        let waits = found
            .iter()
            .any(|(_, why)| why.contains("when somebody logs in."));
        let of_a_user = by.contains("/user");
        let found: Vec<String> = found.into_iter().map(|(what, _)| what).collect();
        if waits != at_a_login.contains(way) && !of_a_user {
            wrong.push(format!("{way} ({by}): waits for a login: {waits}"));
        }
        let right = match known {
            Known::Read => found == [format!("{by}: telnetd")],
            Known::Said => outcome == Outcome::NotAnswered && note.contains(by),
            Known::Noted => outcome == Outcome::Pass && note.contains(by),
        };
        if !right {
            wrong.push(format!(
                "{way} ({by}): {} {found:?} {note}",
                outcome.as_str()
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {}:\n{}",
        wrong.len(),
        CASES.len(),
        wrong.join("\n")
    );
}

#[test]
fn every_way_of_the_table_has_a_test() {
    for (way, place, _) in WAYS {
        assert!(!place.is_empty(), "{way}");
        assert!(CASES.iter().any(|case| case.way == *way), "{way}");
    }
}

/// The systems the ways are tried on start nothing of the kind by themselves,
/// and nothing about them is unknown.
#[test]
fn without_the_file_the_same_systems_pass() {
    for on in [
        "systemd",
        "busybox",
        "openrc-init",
        "runit-init",
        "s6-svscan",
        "dinit",
        "finit",
        "upstart",
        "procd",
        "sysvinit",
    ] {
        let little = system(on);
        // One command, so that something was seen to be started.
        match on {
            "systemd" => {}
            "openrc-init" => {
                little.file("/etc/local.d/a.start", 0o755, "#!/bin/sh\ntrue\n");
            }
            "runit-init" | "s6-svscan" => {
                little.file("/etc/service/a/run", 0o755, "#!/bin/sh\ntrue\n");
            }
            "dinit" => {
                little.file("/etc/dinit.d/a", 0o644, "command = /bin/sh\n");
            }
            "finit" => {
                little.file("/etc/finit.conf", 0o644, "run /bin/sh\n");
            }
            "upstart" => {
                little.file(
                    "/etc/init/a.conf",
                    0o644,
                    "start on startup\nexec /bin/sh\n",
                );
            }
            "procd" => {
                little.file("/etc/rc.d/S10a", 0o755, "#!/bin/sh /etc/rc.common\ntrue\n");
            }
            _ => {
                little.file("/etc/inittab", 0o644, "::respawn:/bin/sh\n");
            }
        }
        let (outcome, found, note) = answer(&little);
        assert_eq!(
            (outcome, found),
            (Outcome::Pass, Vec::new()),
            "{on}: {note}"
        );
        // Nothing but what was looked for.
        let only = note.starts_with("Looked for were ") && note.matches(". ").count() == 0;
        assert!(only, "{on}: {note}");
    }
}
