//! Where else a system takes a setting from, and how else it can be written:
//! one line for each place of `docs/method/places.json` that the first
//! questions of these rules do not have. Where the page says what counts, the
//! manuals of the programs say what each has to look like.

use std::sync::Arc;

use super::draw::Draw;
use super::starts::{File, Row, ANY, UNITS, WANTED};
use super::system::GoesOn;
use super::{way, Examiner, Plan};
use crate::facts::kernel_line::KernelLines;
use crate::system::Login;
use crate::text::{cut_name, shown};
use crate::tree::{join, Found};

struct Way {
    rule: &'static str,
    /// For a rule that is a table: which of its rows is broken.
    row: &'static str,
    /// What the finding is about, with the names a row has.
    what: &'static str,
    how: Row,
}

const fn one(
    rule: &'static str,
    row: &'static str,
    what: &'static str,
    says: &'static str,
    files: &'static [File],
) -> Way {
    let how = Row {
        says,
        on: ANY,
        needs: &[],
        files,
        links: &[],
    };
    Way {
        rule,
        row,
        what,
        how,
    }
}

impl Way {
    const fn on(mut self, on: &'static [GoesOn]) -> Way {
        self.how.on = on;
        self
    }

    const fn needs(mut self, needs: &'static [&'static [&'static str]]) -> Way {
        self.how.needs = needs;
        self
    }

    const fn links(mut self, links: &'static [(&'static str, &'static str)]) -> Way {
        self.how.links = links;
        self
    }
}

const DISKS: &str = "fstab-points-at-this-disk";
const MOUNTS: &str = "mounts-restricted";
const TOLD: &str = "kernel-runtime-settings";
const SSH: &str = "ssh-server-settings";
const DRIVERS: &str = "unneeded-drivers-kept-out";
const BUILT: &str = "kernel-settings";
const FIRST: &str = "init-can-start";

const FSTAB: &str = "/etc/fstab";
/// Where the images of packages lie that are mounted as they are.
const IMAGES: &str = "/var/lib/snapd/snaps/";
/// Red Hat's, for everything that has a say in how something is encrypted.
const ALL_CRYPTOGRAPHY: &str = "/etc/crypto-policies/back-ends/opensshserver.config";
/// Only where the settings of the server read them in.
const DROPPED_IN: &str = "/etc/ssh/sshd_config.d/";
/// Dropbear's settings, where they are in a file of the system's own kind.
const OPENWRTS: &str = "/etc/config/dropbear";
const DISK: &[&[&str]] = &[&["DISK"]];
/// The same, and who reads the tables: some systems have systemd's programs for
/// that in a package of its own, and then a line in one does nothing.
const DISK_AND_HASHES: &[&[&str]] = &[
    &["DISK"],
    &[
        "/usr/lib/systemd/system-generators/systemd-veritysetup-generator",
        "/lib/systemd/system-generators/systemd-veritysetup-generator",
    ],
];
const DISK_AND_SUMS: &[&[&str]] = &[
    &["DISK"],
    &[
        "/usr/lib/systemd/system-generators/systemd-integritysetup-generator",
        "/lib/systemd/system-generators/systemd-integritysetup-generator",
    ],
];
/// Who reads the words for the initial memory disk: the one that dracut makes.
const DISK_AND_DRACUT: &[&[&str]] = &[&["DISK"], &["/usr/bin/dracut", "/usr/sbin/dracut"]];
/// What goes through the lists of modules that every start loads.
const LOADS_THEM: &[&[&str]] = &[&[
    "/usr/lib/systemd/systemd-modules-load",
    "/lib/systemd/systemd-modules-load",
]];

#[rustfmt::skip]
const WAYS: &[Way] = &[
    // ---- What has to be on this disk.
    one(DISKS, "", "/NAME.swap", "as swap space in a file that is not there",
        &[(FSTAB, 0o644, "/NAME.swap none swap sw 0 0\n")]),
    one(DISKS, "", "/mnt/NAME", "as a directory that is not there",
        &[("/mnt/NAME/", 0o755, ""), (FSTAB, 0o644, "/NAME /mnt/NAME none bind 0 0\n")]),
    one(DISKS, "", "/mnt/NAME", "as the image of a disk that is not there",
        &[("/mnt/NAME/", 0o755, ""), (FSTAB, 0o644, "/NAME.iso /mnt/NAME iso9660 loop,ro 0 0\n")]),
    one(DISKS, "", "/mnt/NAME", "by a UUID with its letters in the wrong case",
        &[("/mnt/NAME/", 0o755, ""), (FSTAB, 0o644, "UUID=TURNED /mnt/NAME auto defaults 0 0\n")])
        .needs(&[&["LETTERS"]]),
    one(DISKS, "", "/mnt/NAME", "in a unit that mounts",
        &[("/etc/systemd/system/mnt-NAME.mount", 0o644,
            "[Mount]\nWhat=/dev/disk/by-uuid/GONE\nWhere=/mnt/NAME\nType=ext4\n")])
        .on(UNITS).needs(DISK)
        .links(&[("/etc/systemd/system/TARGET.wants/mnt-NAME.mount", "../mnt-NAME.mount")]),
    one(DISKS, "", "/mnt/NAME-more", "in a unit with a sign in its name that stands for another",
        &[("/usr/local/lib/systemd/system/mnt-NAME\\x2dmore.mount", 0o644,
            "[Mount]\nWhat=/dev/sdz1\nWhere=/mnt/NAME-more\nType=ext4\n")])
        .on(UNITS)
        .links(&[("/etc/systemd/system/TARGET.wants/mnt-NAME\\x2dmore.mount",
            "/usr/local/lib/systemd/system/mnt-NAME\\x2dmore.mount")]),
    one(DISKS, "", "/mnt/NAME", "in a unit that mounts when somebody goes there",
        &[("/etc/systemd/system/mnt-NAME.automount", 0o644, "[Automount]\nWhere=/mnt/NAME\n"),
            ("/etc/systemd/system/mnt-NAME.mount", 0o644,
                "[Mount]\nWhat=/dev/sdz1\nWhere=/mnt/NAME\nType=ext4\n")])
        .on(UNITS)
        .links(&[("/etc/systemd/system/TARGET.wants/mnt-NAME.automount", "../mnt-NAME.automount")]),
    one(DISKS, "", "/NAME", "in a unit for swap space",
        &[("/etc/systemd/system/NAME.swap", 0o644, "[Swap]\nWhat=/NAME\n")])
        .on(UNITS)
        .links(&[("/etc/systemd/system/TARGET.wants/NAME.swap", "../NAME.swap")]),
    one(DISKS, "", "/snap/NAME/1", "in a unit for the image of a package",
        &[("/etc/systemd/system/snap-NAME-1.mount", 0o644,
            "[Mount]\nWhat=/var/lib/snapd/snaps/NAME_1.snap\nWhere=/snap/NAME/1\nType=squashfs\nOptions=nodev,ro\n")])
        .on(UNITS)
        .links(&[("/etc/systemd/system/TARGET.wants/snap-NAME-1.mount", "../snap-NAME-1.mount")]),
    one(DISKS, "", "/mnt/NAME", "by a command at boot",
        &[("/mnt/NAME/", 0o755, ""), ("BOOT", 0, "/bin/mount /dev/sdz1 /mnt/NAME")])
        .needs(&[&["/bin/mount"]]),
    one(DISKS, "", "NAME of /etc/veritytab", "a disk kept by its hash that is not there",
        &[("/etc/veritytab", 0o644, "NAME UUID=GONE UUID=GONE -\n")])
        .on(UNITS).needs(DISK_AND_HASHES),
    one(DISKS, "", "NAME of /etc/integritytab", "a disk kept by its checksums that is not there",
        &[("/etc/integritytab", 0o644, "NAME UUID=GONE - -\n")])
        .on(UNITS).needs(DISK_AND_SUMS),
    one(DISKS, "", "/mnt/NAME", "by the kernel's line, as one mount more",
        &[("LINE", 0, "systemd.mount-extra=UUID=GONE:/mnt/NAME:ext4:defaults")])
        .on(UNITS).needs(DISK),
    one(DISKS, "", "UUID=GONE", "by the kernel's line, as swap space",
        &[("LINE", 0, "systemd.swap-extra=UUID=GONE")])
        .on(UNITS).needs(DISK),
    one(DISKS, "", "/usr", "by the kernel's line, as the place of `/usr`",
        &[("LINE", 0, "mount.usr=UUID=GONE mount.usrfstype=ext4")])
        .on(UNITS).needs(DISK),
    one(DISKS, "", "resume=UUID=GONE", "by the kernel's line, as where it slept",
        &[("LINE", 0, "resume=UUID=GONE")])
        .needs(DISK),
    one(DISKS, "", "rd.luks.uuid=GONE", "by the kernel's line, as an encrypted disk",
        &[("LINE", 0, "rd.luks.uuid=GONE")])
        .needs(DISK_AND_DRACUT),

    // ---- What may be used where something is mounted.
    one(MOUNTS, "srv", "/srv", "with an option that a later one takes back",
        &[(FSTAB, 0o644, "tmpfs /srv tmpfs nosuid,suid 0 0\n")]),
    one(MOUNTS, "var-log", "/var/log", "with a word that forbids only some of it",
        &[(FSTAB, 0o644, "tmpfs /var/log tmpfs owner 0 0\n")]),
    one(MOUNTS, "var-tmp", "/var/tmp", "as another directory",
        &[("/srv/NAME/", 0o755, ""), (FSTAB, 0o644, "/srv/NAME /var/tmp none bind 0 0\n")]),
    one(MOUNTS, "opt", "/opt", "with its path written in another way",
        &[(FSTAB, 0o644, "tmpfs //opt/ tmpfs defaults 0 0\n")]),
    one(MOUNTS, "var-tmp", "/var/tmp", "at a link that leads there",
        &[(FSTAB, 0o644, "tmpfs /NAME tmpfs defaults 0 0\n")])
        .links(&[("/NAME", "var/tmp")]),
    one(MOUNTS, "home", "/home", "in a unit that mounts when somebody goes there",
        &[("/etc/systemd/system/home.automount", 0o644, "[Automount]\nWhere=/home\n"),
            ("/etc/systemd/system/home.mount", 0o644, "[Mount]\nWhat=/dev/sda9\nWhere=/home\nType=ext4\n")])
        .on(UNITS)
        .links(&[("/etc/systemd/system/TARGET.wants/home.automount", "../home.automount")]),
    one(MOUNTS, "tmp", "/tmp", "in a unit that mounts",
        &[("/etc/systemd/system/tmp.mount", 0o644,
            "[Mount]\nWhat=tmpfs\nWhere=/tmp\nType=tmpfs\nOptions=mode=1777,strictatime\n")])
        .on(UNITS)
        .links(&[("/etc/systemd/system/TARGET.wants/tmp.mount", "../tmp.mount")]),
    one(MOUNTS, "opt", "/opt", "in a unit where the administrator keeps his",
        &[("/usr/local/lib/systemd/system/opt.mount", 0o644,
            "[Mount]\nWhat=tmpfs\nWhere=/opt\nType=tmpfs\n")])
        .on(UNITS)
        .links(&[("/etc/systemd/system/TARGET.wants/opt.mount", "/usr/local/lib/systemd/system/opt.mount")]),
    one(MOUNTS, "tmp", "/tmp", "in a file dropped in beside a unit that mounts",
        &[("/etc/systemd/system/tmp.mount.d/NAME.conf", 0o644, "[Mount]\nOptions=mode=1777\n")])
        .on(UNITS).needs(&[&["/usr/lib/systemd/system/tmp.mount"]])
        .links(&[("/etc/systemd/system/TARGET.wants/tmp.mount", "/usr/lib/systemd/system/tmp.mount")]),
    one(MOUNTS, "srv", "/srv", "by the kernel's line, as one mount more",
        &[("LINE", 0, "systemd.mount-extra=tmpfs:/srv:tmpfs:defaults")])
        .on(UNITS),
    one(MOUNTS, "var", "/var", "by the kernel's line, in memory",
        &[("LINE", 0, "systemd.volatile=state")])
        .on(UNITS),
    one(MOUNTS, "home", "/home", "in OpenWrt's own list of mounts",
        &[("/etc/config/fstab", 0o644,
            "\nconfig mount\n\toption target '/home'\n\toption device '/dev/sda9'\n\toption fstype 'ext4'\n\toption enabled '1'\n")])
        .on(&[GoesOn::Procd]).needs(&[&["/sbin/block"]]),
    one(MOUNTS, "tmp", "/tmp", "by a command at boot",
        &[("BOOT", 0, "/bin/mount -t tmpfs tmpfs /tmp")])
        .needs(&[&["/bin/mount"]]),

    // ---- What the running kernel is told.
    one(TOLD, "performance-counters", "kernel.perf_event_paranoid", "in a file where the administrator keeps his",
        &[("/usr/local/lib/sysctl.d/zzz-NAME.conf", 0o644, "kernel.perf_event_paranoid = -1\n")])
        .on(UNITS),
    one(TOLD, "memory-dumps", "fs.suid_dumpable", "in a file where packages keep theirs",
        &[("/usr/lib/sysctl.d/zzz-NAME.conf", 0o644, "fs.suid_dumpable = 1\nkernel.core_pattern = core\n")])
        .on(UNITS),
    one(TOLD, "emergency-keys", "kernel.sysrq", "in a file of a system that has its own `/lib`",
        &[("/lib/sysctl.d/zzz-NAME.conf", 0o644, "kernel.sysrq = 1\n")])
        .needs(&[&["/lib/sysctl.d"]]),
    one(TOLD, "links", "fs.protected_symlinks", "with slashes in its name",
        &[("/etc/sysctl.d/zzz-NAME.conf", 0o644, "fs/protected_symlinks = 0\n")])
        .on(UNITS),
    one(TOLD, "floods", "net.ipv4.tcp_syncookies", "with a sign that lets it fail",
        &[("/etc/sysctl.d/zzz-NAME.conf", 0o644, "-net.ipv4.tcp_syncookies = 0\n")])
        .on(UNITS),
    one(TOLD, "wrong-senders", "net.ipv4.conf.default.rp_filter", "with a sign that stands for many names",
        &[("/etc/sysctl.d/zzz-NAME.conf", 0o644, "net.ipv4.conf.*.rp_filter = 0\n")])
        .on(UNITS),
    one(TOLD, "redirects", "net.ipv4.conf.all.accept_redirects", "with a sign that stands for many names",
        &[("/etc/sysctl.d/zzz-NAME.conf", 0o644, "net.ipv4.conf.*.accept_redirects = 1\n")])
        .on(UNITS),
    one(TOLD, "after-a-mistake", "kernel.panic_on_oops", "right first, and wrong after that",
        &[("/etc/sysctl.d/zzz-NAME.conf", 0o644, "kernel.panic_on_oops = 1\nkernel.panic_on_oops = 0\n")])
        .on(UNITS),
    one(TOLD, "kernel-messages", "kernel.dmesg_restrict", "in the old file, which a link leads to",
        &[("/etc/sysctl.conf", 0o644, "kernel.dmesg_restrict = 0\n")])
        .on(UNITS).needs(&[&["/etc/sysctl.d/99-sysctl.conf"], &["/etc/sysctl.conf"]]),
    one(TOLD, "other-programs", "kernel.yama.ptrace_scope", "by the kernel's line",
        &[("LINE", 0, "sysctl.kernel.yama.ptrace_scope=0")]),
    one(TOLD, "redirects", "net.ipv4.conf.all.accept_redirects", "in the settings of a firewall",
        &[("/etc/ufw/ufw.conf", 0o644, "!ENABLED="),
            ("/etc/ufw/ufw.conf", 0o644, "ENABLED=yes\n"),
            ("/etc/default/ufw", 0o644, "IPT_SYSCTL=/etc/ufw/sysctl.conf\n"),
            ("/etc/ufw/sysctl.conf", 0o644, "net/ipv4/conf/all/accept_redirects=1\n")])
        .needs(&[&["ufw"], &["/etc/ufw/ufw.conf"], &["/etc/default/ufw"], &["/etc/ufw/sysctl.conf"]]),
    one(TOLD, "files-of-others", "fs.protected_fifos", "in a profile for what a machine is used for",
        &[("/etc/tuned/profiles/NAME/tuned.conf", 0o644, "[main]\nsummary=x\n[NAME]\ntype=sysctl\nfs.protected_fifos=0\n"),
            ("/etc/tuned/active_profile", 0o644, "NAME\n")])
        .on(UNITS).needs(&[&["tuned"], &["/usr/lib/tuned/profiles"]]),
    one(TOLD, "own-addresses", "net.ipv4.conf.all.route_localnet", "in what is handed to a service as its secret",
        &[("/etc/credstore/sysctl.extra", 0o600, "net.ipv4.conf.all.route_localnet = 1\n")])
        .on(UNITS).needs(&[&["/usr/lib/systemd/system/systemd-sysctl.service"]]),

    // ---- What the kernel starts, and what it is told not to do.
    one(FIRST, "", "/NAME", "a program the boot loader names and that is not there",
        &[("LINE", 0, "init=/NAME")]),
    one(BUILT, "CONFIG_RANDOMIZE_BASE", "CONFIG_RANDOMIZE_BASE", "by the kernel's line",
        &[("LINE", 0, "nokaslr")]),

    // ---- Drivers that come in all the same. Each in a kernel's directory of its
    // own, and nobody asks for one by another name but where a list says so.
    one(DRIVERS, "hfs", "hfs", "a module that somebody added to the kernel's own",
        &[("/lib/modules/6.12.77-NAME/updates/hfs.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/modules.dep", 0o644, "updates/hfs.ko:\n"),
            ("/lib/modules/6.12.77-NAME/modules.alias", 0o644, "alias fs-hfs hfs\n")]),
    one(DRIVERS, "cramfs", "cramfs", "a module kept out by a file that an empty one takes the place of",
        &[("/lib/modules/6.12.77-NAME/kernel/cramfs.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/modules.dep", 0o644, "kernel/cramfs.ko:\n"),
            ("/lib/modules/6.12.77-NAME/modules.alias", 0o644, "alias fs-cramfs cramfs\n"),
            ("/usr/lib/modprobe.d/NAME.conf", 0o644, "install cramfs /bin/false\n"),
            ("/etc/modprobe.d/NAME.conf", 0o644, "")]),
    one(DRIVERS, "usb-storage", "usb-storage", "a module kept out under a name that is not its own",
        &[("/lib/modules/6.12.77-NAME/kernel/usb-storage.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/modules.dep", 0o644, "kernel/usb-storage.ko:\n"),
            ("/lib/modules/6.12.77-NAME/modules.alias", 0o644, "alias usb:v*p*d*dc*dsc*dp*ic08isc06ip50in* usb_storage\n"),
            ("/etc/modprobe.d/NAME.conf", 0o644, "install usbstorage /bin/false\nblacklist usbstorage\n")]),
    // `blacklist` is about the other names of a module only.
    one(DRIVERS, "jffs2", "jffs2", "a module kept out by its other names only, that a command at boot asks for",
        &[("/lib/modules/6.12.77-NAME/kernel/jffs2.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/modules.dep", 0o644, "kernel/jffs2.ko:\n"),
            ("/etc/modprobe.d/NAME.conf", 0o644, "blacklist jffs2\n"),
            ("BOOT", 0, "/sbin/modprobe jffs2")])
        .needs(&[&["/sbin/modprobe"]]),
    one(DRIVERS, "atm", "atm", "a module in a list of every start",
        &[("/lib/modules/6.12.77-NAME/kernel/atm.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/modules.dep", 0o644, "kernel/atm.ko:\n"),
            ("/usr/local/lib/modules-load.d/NAME.conf", 0o644, "atm\n")])
        .on(UNITS).needs(LOADS_THEM),
    one(DRIVERS, "can", "can", "a module in the old list of every start",
        &[("/lib/modules/6.12.77-NAME/kernel/can.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/kernel/can-raw.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/modules.dep", 0o644, "kernel/can.ko:\n"),
            ("/etc/modules", 0o644, "can\n")])
        .on(UNITS).needs(&[&["/etc/modules-load.d/modules.conf"], &["/etc/modules"]]),
    one(DRIVERS, "udf", "udf", "a module in OpenWrt's list of every start",
        &[("/lib/modules/6.12.77-NAME/udf.ko", 0o644, "x"), ("/etc/modules.d/NAME", 0o644, "udf\n")])
        .on(&[GoesOn::Procd]).needs(&[&["/etc/modules.d"]]),
    one(DRIVERS, "firewire-core", "firewire-core", "a module that is loaded together with another one",
        &[("/lib/modules/6.12.77-NAME/kernel/firewire-core.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/kernel/loop.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/modules.dep", 0o644, "kernel/firewire-core.ko:\nkernel/loop.ko:\n"),
            ("/etc/modprobe.d/NAME.conf", 0o644, "softdep loop post: firewire-core\n"),
            ("/etc/modules-load.d/NAME.conf", 0o644, "loop\n")])
        .on(UNITS).needs(LOADS_THEM),
    one(DRIVERS, "sctp", "sctp", "a module that a command at boot asks for",
        &[("/lib/modules/6.12.77-NAME/kernel/sctp.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/modules.dep", 0o644, "kernel/sctp.ko:\n"),
            ("BOOT", 0, "/sbin/modprobe sctp")])
        .needs(&[&["/sbin/modprobe"]]),
    one(DRIVERS, "tipc", "tipc", "a module that a command at boot takes from its file",
        &[("/lib/modules/6.12.77-NAME/kernel/tipc.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/modules.dep", 0o644, "kernel/tipc.ko:\n"),
            ("/etc/modprobe.d/NAME.conf", 0o644, "install tipc /bin/false\n"),
            ("BOOT", 0, "/sbin/insmod /lib/modules/6.12.77-NAME/kernel/tipc.ko")])
        .needs(&[&["/sbin/insmod"]]),
    one(DRIVERS, "dccp", "dccp", "a module that a unit asks for",
        &[("/lib/modules/6.12.77-NAME/kernel/dccp.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/modules.dep", 0o644, "kernel/dccp.ko:\n"),
            ("/etc/systemd/system/NAME.service", 0o644,
                "[Unit]\nWants=modprobe@dccp.service\n[Service]\nExecStart=/bin/true\n")])
        .on(UNITS).links(WANTED).needs(&[&["/usr/lib/systemd/system/modprobe@.service"]]),
    one(DRIVERS, "uvcvideo", "uvcvideo", "a module that a rule about devices asks for",
        &[("/lib/modules/6.12.77-NAME/kernel/uvcvideo.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/modules.dep", 0o644, "kernel/uvcvideo.ko:\n"),
            ("/etc/udev/rules.d/90-NAME.rules", 0o644,
                "ACTION==\"add\", SUBSYSTEM==\"usb\", RUN+=\"/sbin/modprobe uvcvideo\"\n")])
        .needs(&[&["systemd-udevd", "udev"], &["/sbin/modprobe"]]),
    one(DRIVERS, "rds", "rds", "a module that the kernel's line asks for",
        &[("/lib/modules/6.12.77-NAME/kernel/rds.ko", 0o644, "x"),
            ("/lib/modules/6.12.77-NAME/modules.dep", 0o644, "kernel/rds.ko:\n"),
            ("LINE", 0, "modules_load=rds")])
        .on(UNITS).needs(LOADS_THEM),

    // ---- What an SSH server goes by.
    one(SSH, "LoginGraceTime", "LoginGraceTime", "in small letters, with another sign between the two words",
        &[("SSHD", 0o600, "^logingracetime=\"100000\"\n")]),
    one(SSH, "MaxSessions", "MaxSessions", "for one account only",
        &[("SSHD", 0o600, "\nMatch User NAME\n\tMaxSessions 100000\n")]),
    one(SSH, "ClientAliveCountMax", "ClientAliveCountMax", "in a file that a file read in reads in",
        &[("/etc/ssh/NAME/more.conf", 0o600, "ClientAliveInterval 100000\nClientAliveCountMax 100000\n"),
            ("/etc/ssh/NAME/first.conf", 0o600, "Include /etc/ssh/NAME/more.conf\n"),
            ("SSHD", 0o600, "^Include NAME/f*.conf\n")])
        .needs(&[&["/etc/ssh/sshd_config"]]),
    one(SSH, "MaxSessions", "MaxSessions", "in a file that comes before all other settings",
        &[("/etc/ssh/sshd_config.d/00-NAME.conf", 0o600, "MaxSessions 100000\n")])
        .needs(&[&["/etc/ssh/sshd_config.d"]]),
    one(SSH, "ClientAliveInterval", "ClientAliveInterval", "as the server does it by itself, for nothing says otherwise",
        &[("SSHD", 0o600, "!ClientAliveInterval")]),
    one(SSH, "Ciphers", "Ciphers", "in the settings for all of the system's cryptography",
        &[(ALL_CRYPTOGRAPHY, 0o644, "^Ciphers aes128-cbc\n")])
        .needs(&[&[ALL_CRYPTOGRAPHY]]),
    one(SSH, "MaxStartups", "MaxStartups", "in the command of the server, in a file dropped in beside its unit",
        &[("/etc/systemd/system/ssh.service.d/NAME.conf", 0o644,
            "[Service]\nExecStart=\nExecStart=/usr/sbin/sshd -D -o MaxStartups=100:30:1000\n")])
        .on(UNITS).needs(&[&["ssh"], &["/usr/sbin/sshd"]]),
    one(SSH, "MaxStartups", "MaxStartups", "in the command of the server, in a file dropped in beside its unit",
        &[("/etc/systemd/system/sshd.service.d/NAME.conf", 0o644,
            "[Service]\nExecStart=\nExecStart=/usr/sbin/sshd -D -o MaxStartups=100:30:1000\n")])
        .on(UNITS).needs(&[&["sshd"], &["/usr/sbin/sshd"]]),
    one(SSH, "PermitEmptyPasswords", "PermitEmptyPasswords", "in the command of a server of another kind",
        &[("/usr/sbin/dropbear", 0o755, "x"), ("BOOT", 0, "/usr/sbin/dropbear -F -B")]),
    one(SSH, "PermitRootLogin", "PermitRootLogin", "in OpenWrt's settings of a server of another kind",
        &[(OPENWRTS, 0o600, "!option RootPasswordAuth"), (OPENWRTS, 0o600, "!option PasswordAuth"),
            (OPENWRTS, 0o600, "\toption PasswordAuth 'on'\n\toption RootPasswordAuth 'on'\n")])
        .on(&[GoesOn::Procd]).needs(&[&[OPENWRTS], &["/usr/sbin/dropbear"]]),
    one(SSH, "PermitEmptyPasswords", "PermitEmptyPasswords", "in the settings of a server of another kind",
        &[("/usr/sbin/dropbear", 0o755, "x"), ("/etc/default/NAME", 0o644, "ARGS=\"-B\"\n"),
            ("/etc/systemd/system/NAME.service", 0o644,
                "[Service]\nEnvironmentFile=/etc/default/NAME\nExecStart=/usr/sbin/dropbear -F $ARGS\n")])
        .on(UNITS).links(WANTED),
];

#[cfg(test)]
pub(super) fn needs() -> impl Iterator<Item = &'static &'static [&'static str]> {
    WAYS.iter().flat_map(|way| way.how.needs)
}

impl Examiner<'_> {
    /// The lines of this rule that this system goes by.
    pub(super) fn more_ways(&self, rule: &'static str, draw: &mut Draw) -> Vec<Plan> {
        let all = WAYS.iter().filter(|way| way.rule == rule);
        let fitting = all.filter(|way| self.fits_here(&way.how) && self.counts(way));
        let free = Arc::new(self.nothing_keeps_drivers_out());
        let plans = fitting.map(|one| {
            let (_, what, start) = self.about(&one.how, one.what, "", draw);
            let free = Arc::clone(&free);
            let lines = one.how.files.iter().map(|(.., says)| *says);
            let keys: Vec<&str> = lines.flat_map(super::hardened::keys_in).collect();
            let untold = self.untold(&keys);
            let put = move |soil: &super::soil::Soil| {
                match one.rule {
                    TOLD => {
                        super::hardened::a_kernel(soil)?;
                        untold(soil)?;
                    }
                    DRIVERS => free(soil)?,
                    _ => {}
                }
                start(soil)
            };
            Plan {
                row: (!one.row.is_empty()).then_some(one.row),
                ..way(cut_name(what), one.how.says, Box::new(put))
            }
        });
        let mut plans: Vec<Plan> = plans.collect();
        if rule == DISKS {
            plans.extend(self.another_search(draw));
        }
        plans
    }

    /// GRUB looks for the partition of its own files and of the kernel by a UUID:
    /// it is told one that is not there.
    fn another_search(&self, draw: &mut Draw) -> Option<Plan> {
        fn is_one(line: &str) -> bool {
            let first = line.split_whitespace().next();
            first.is_some_and(|word| word == "search" || word.starts_with("search."))
        }
        let mut files: Vec<Vec<u8>> = Vec::new();
        for place in ["/boot/efi/EFI", "/efi/EFI", "/boot/EFI"] {
            let names = self.tree.list(place.as_bytes()).into_iter();
            files.extend(names.map(|name| join(&join(place.as_bytes(), &name), b"grub.cfg")));
        }
        files.extend([
            b"/boot/grub/grub.cfg".to_vec(),
            b"/boot/grub2/grub.cfg".to_vec(),
        ]);
        let ids = self.look.partition_ids.iter();
        let ids: Vec<&str> = ids.filter_map(|its| its.uuid.as_deref()).collect();
        // What an entry looks for is only looked for when that entry is started:
        // with another boot loader beside this one nobody knows whether it is.
        let entries = KernelLines::read(self.tree).told().into_iter();
        let started: Vec<_> = entries.filter(|entry| entry.default).collect();
        let is_the_one = |path: &[u8]| {
            let mut all = started.iter();
            !started.is_empty() && all.all(|entry| entry.sure && entry.by == shown(path))
        };
        let mut searches = files.into_iter().filter_map(|path| {
            let Found::There(text) = self.tree.read(&path, 1 << 20) else {
                return None;
            };
            let text = String::from_utf8(text).ok()?;
            let (mut within, mut told) = (0_usize, Vec::new());
            for line in text.lines() {
                match line.split_whitespace().next() {
                    Some("menuentry" | "submenu") => within += 1,
                    Some("}") => within = within.saturating_sub(1),
                    _ if is_one(line) && (within == 0 || is_the_one(&path)) => {
                        let its = ids.iter().filter(|id| line.contains(**id));
                        told.extend(its.map(|id| id.to_string()));
                    }
                    _ => {}
                }
            }
            (!told.is_empty()).then_some((path, told))
        });
        let (path, own) = searches.next()?;
        let gone = format!("{:08x}-6d6d-4242-8c8c-455841d00000", draw.number() as u32);
        let what = format!("UUID={gone} of {}", shown(&path));
        let put = move |soil: &super::soil::Soil| {
            soil.change(&path, 0o644, |old| {
                let old = String::from_utf8_lossy(&old).into_owned();
                let lines = old.split_inclusive('\n').map(|line| match is_one(line) {
                    true => own
                        .iter()
                        .fold(line.to_string(), |line, id| line.replace(id, &gone)),
                    false => line.to_string(),
                });
                lines.collect::<String>().into_bytes()
            })
        };
        let says = "a partition that the boot loader looks for and that is not there";
        Some(way(what, says, Box::new(put)))
    }

    /// Whether it is read here, and nothing on this system makes up for it.
    fn counts(&self, way: &Way) -> bool {
        let files = || way.how.files.iter();
        let says = |file: &[u8], word: &str| self.says(file, word);
        let is_in = |place: &str| files().any(|(path, ..)| path.starts_with(place));
        match way.rule {
            TOLD if self.is_decided(way.row, way.what).is_some() => false,
            // What the files say comes later.
            TOLD if is_in("LINE") => {
                !self.a_list_says(way.what.rsplit('.').next().unwrap_or(way.what))
            }
            // A line that names one of them goes before the sign for all, wherever
            // it stands.
            TOLD if files().any(|(.., says)| says.contains('*')) => {
                !self.a_list_says(way.what) && !self.a_list_says(&way.what.replace('.', "/"))
            }
            TOLD if is_in("/etc/credstore") => {
                let unit = b"/usr/lib/systemd/system/systemd-sysctl.service";
                says(unit, "ImportCredential=sysctl.")
            }
            // What is missing below a place where something is mounted can be in
            // there: nobody can tell.
            DISKS if files().any(|(.., says)| says.contains(IMAGES)) => {
                let mut above = ["/var", "/var/lib", "/var/lib/snapd"].iter();
                !above.any(|at| self.fstab_has(at) || self.is_mounted_elsewhere(at))
            }
            DRIVERS => {
                !self.lets_no_driver_in()
                    && !self.is_mounted(way.row)
                    && self.hangs_on_more(way.row).is_none()
            }
            BUILT => self.has_a_kernel() && !self.is_for_the_loader(way.row),
            // A line of the fstab goes before a unit in such a place, and before
            // the same said to the kernel.
            MOUNTS => {
                let comes_last = is_in("/usr/local/lib/") || is_in("LINE");
                // What is refused in `/srv` is refused of its directories, wherever
                // they are shown.
                let is_shown = files().any(|(.., says)| says.contains(" none bind"));
                let is_open = !self.fstab_has("/srv") && !self.is_mounted_elsewhere("/srv");
                let is_last = is_in("BOOT") && self.is_mounted_first(way.what);
                (!is_shown || is_open)
                    && self.is_itself(way.what)
                    && (is_last || !self.is_mounted_elsewhere(way.what))
                    && !(comes_last && self.fstab_has(way.what))
            }
            // Where root may log in with a password this is as declared.
            SSH if way.row == "PermitRootLogin" && self.roots_login() == Some(Login::Password) => {
                false
            }
            SSH => {
                let settings = || self.ssh_settings().into_iter().take(1);
                let more = self.tree.list(b"/etc/ssh/sshd_config.d").into_iter();
                let more = || {
                    more.clone()
                        .map(|name| join(b"/etc/ssh/sshd_config.d", &name))
                };
                let mut its = files().filter(|(path, ..)| *path == "SSHD");
                let taken_out = its.find_map(|(.., says)| says.strip_prefix('!'));
                match taken_out {
                    Some(key) => {
                        settings().any(|file| says(&file, key))
                            && !more().any(|file| says(&file, key))
                    }
                    None if is_in(DROPPED_IN) => settings().any(|file| says(&file, DROPPED_IN)),
                    None if is_in(ALL_CRYPTOGRAPHY) => settings()
                        .chain(more())
                        .any(|file| says(&file, ALL_CRYPTOGRAPHY)),
                    None => true,
                }
            }
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::super::fixtures::{kinds_of, not_noticed, systems};
    use super::*;
    use crate::rules::tests::{declared, linked};

    /// Each line of the table on a system that goes by it: the rule sees it.
    #[test]
    fn every_way_is_tried_and_noticed() {
        let mut tried: BTreeSet<(&str, &str)> = BTreeSet::new();
        let mut wrong = Vec::new();
        // Where root gets in by a key, a password for him is a mistake.
        let mut by_a_key = declared();
        by_a_key.accounts.get_mut("root").unwrap().login = Login::Key;
        for (name, little) in systems() {
            let system = (name == "procd").then_some(&by_a_key);
            for rule in [
                DISKS,
                MOUNTS,
                TOLD,
                SSH,
                DRIVERS,
                BUILT,
                FIRST,
                "kernel-has-its-modules",
            ] {
                // On the first system that has it.
                let mut kinds = kinds_of(&little, system, rule).into_iter();
                if kinds.all(|kind| tried.contains(&(rule, kind))) {
                    continue;
                }
                let (kinds, missed) = not_noticed(&little, system, rule);
                tried.extend(kinds.into_iter().map(|kind| (rule, kind)));
                let missed = missed.into_iter();
                wrong.extend(missed.map(|one| format!("{name}: {rule}: {one}")));
            }
        }
        let all = WAYS.iter().map(|way| (way.rule, way.how.says));
        let untried = all.filter(|way| !tried.contains(way));
        wrong.extend(untried.map(|(rule, says)| format!("{rule}: {says}: never tried")));
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    /// What the declaration lets root do is not planted as a defect.
    #[test]
    fn a_password_that_root_may_have_is_no_defect() {
        const SAYS: &str = "in OpenWrt's settings of a server of another kind";
        let all = systems();
        let (_, little) = all.iter().find(|(name, _)| *name == "procd").unwrap();
        // One who may not log in at all can do so with a key here: there this row
        // is broken before anything is planted.
        for (login, is_wrong) in [
            (Login::None, false),
            (Login::Key, true),
            (Login::Password, false),
        ] {
            let mut system = declared();
            system.accounts.get_mut("root").unwrap().login = login;
            let (kinds, missed) = not_noticed(little, Some(&system), SSH);
            assert_eq!(missed, Vec::<String>::new(), "{login:?}");
            assert_eq!(kinds.contains(SAYS), is_wrong, "{login:?}");
        }
    }

    /// The one above ends with the first system that has a way. What mounts is not
    /// the same on all of them, and to some it makes no difference how a name is
    /// written: what is planted there is a defect on every one.
    #[test]
    fn a_way_to_miss_a_disk_is_one_on_every_system() {
        const LETTERS: &str = "by a UUID with its letters in the wrong case";
        for (name, little) in systems() {
            let (kinds, missed) = not_noticed(&little, None, DISKS);
            assert_eq!(missed, Vec::<String>::new(), "{name}");
            let is_there = kinds.contains(LETTERS);
            little
                .file("/bin/busybox", 0o755, linked().bytes())
                .link("/bin/mount", "/bin/busybox");
            let (kinds, missed) = not_noticed(&little, None, DISKS);
            assert_eq!(missed, Vec::<String>::new(), "{name}, with a small `mount`");
            assert_eq!(
                (is_there, kinds.contains(LETTERS)),
                (true, name.starts_with("systemd")),
                "{name}"
            );
        }
    }
}
