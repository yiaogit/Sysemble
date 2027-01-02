//! Defects for the tables about how the running system is set up: drivers, and
//! what is kept from everybody. Written down here a second time, like the rows
//! in `tables.rs`.

use std::collections::BTreeSet;

use super::scripts::{without, Mounting};
use super::settings::{behind, in_the_fstab, mounts_at};
use super::soil::{Done, Soil};
use super::starts::Start;
use super::system::{GoesOn, UNITS};
use super::{draw::Draw, way, Examiner, Plan, Put, Questions};
use crate::facts::kernel_line::KernelLines;
use crate::facts::loader::command;
use crate::look::Look;
use crate::tree::{join, split, Found, Tree};

/// Drivers hardly any system needs: what kind of file system one is for, a name
/// that it is asked for by, and which driver has that name. One that needs it
/// brings it in.
#[rustfmt::skip]
pub(super) const DRIVERS: &[(&str, &str, &str, &str)] = &[
    ("atm", "", "net-pf-8", "atm"),
    ("can", "", "net-pf-29", "can"),
    ("dccp", "", "net-pf-2-proto-33-type-6", "dccp_ipv4"),
    ("rds", "", "net-pf-21", "rds"),
    ("sctp", "", "net-pf-2-proto-132", "sctp"),
    ("tipc", "", "net-pf-30", "tipc"),
    ("bluetooth", "", "usb:v*p*d*dcE0dsc01dp01ic*isc*ip*in*", "btusb"),
    ("cramfs", "cramfs", "fs-cramfs", "cramfs"),
    ("freevxfs", "vxfs", "fs-vxfs", "freevxfs"),
    ("hfs", "hfs", "fs-hfs", "hfs"),
    ("hfsplus", "hfsplus", "fs-hfsplus", "hfsplus"),
    ("jffs2", "jffs2", "fs-jffs2", "jffs2"),
    ("udf", "udf", "fs-udf", "udf"),
    ("firewire-core", "", "pci:v*d*sv*sd*bc0Csc00i10*", "firewire_ohci"),
    ("usb-storage", "", "usb:v*p*d*dc*dsc*dp*ic08isc06ip50in*", "usb_storage"),
    ("uvcvideo", "", "usb:v*p*d*dc*dsc*dp*ic0Eisc01ip00in*", "uvcvideo"),
];

/// The only file that the program of OpenWrt reads.
const OPENWRT: &[u8] = b"/etc/modules.conf";

/// Where `modprobe` finds what it is told. The first of those with one name
/// counts, so an empty file in the first makes the others say nothing.
const TOLD: &[&str] = &[
    "/etc/modprobe.d",
    "/usr/local/lib/modprobe.d",
    "/usr/lib/modprobe.d",
    "/lib/modprobe.d",
];

/// Where a mount of its own forbids something, by the row, with options of which
/// one is missing, and that one.
const MOUNTED: &[(&str, &str, &str, &str)] = &[
    ("boot", "/boot", "nodev,nosuid", "noexec"),
    ("boot-efi", "/boot/efi", "umask=077", "nosuid"),
    ("dev-shm", "/dev/shm", "nosuid,noexec", "nodev"),
    ("home", "/home", "nodev", "nosuid"),
    ("opt", "/opt", "defaults", "nosuid"),
    ("srv", "/srv", "nodev", "nosuid"),
    ("tmp", "/tmp", "nodev,nosuid,exec", "noexec"),
    ("var", "/var", "nosuid", "nodev"),
    ("var-log", "/var/log", "nodev,noexec", "nosuid"),
    ("var-log-audit", "/var/log/audit", "nosuid,noexec", "nodev"),
    ("var-tmp", "/var/tmp", "nodev,nosuid,noexec,exec", "noexec"),
];

/// A row, a key, and what is wrong for it.
type Told = (&'static str, &'static str, &'static str);

/// What a kernel is told that it should not be.
const TOLD_WRONG: &[Told] = &[
    ("addresses", "kernel.randomize_va_space", "1"),
    // Since 4.15 it takes both.
    (
        "kernel-pointers",
        "kernel.kptr_restrict",
        "0\nkernel.perf_event_paranoid = 1",
    ),
    ("kernel-messages", "kernel.dmesg_restrict", "0"),
    ("performance-counters", "kernel.perf_event_paranoid", "-1"),
    (
        "programs-for-the-kernel",
        "kernel.unprivileged_bpf_disabled",
        "0",
    ),
    (
        "translated-programs",
        "net.core.bpf_jit_harden",
        "0\nnet.core.bpf_jit_enable = 1",
    ),
    ("other-programs", "kernel.yama.ptrace_scope", "0"),
    ("emergency-keys", "kernel.sysrq", "1"),
    ("floods", "net.ipv4.tcp_syncookies", "0"),
    ("first-addresses", "vm.mmap_min_addr", "0"),
    ("after-a-mistake", "kernel.panic_on_oops", "0"),
    ("links", "fs.protected_symlinks", "0"),
    ("files-of-others", "fs.protected_fifos", "0"),
    // Where a copy goes to nobody it is none.
    (
        "memory-dumps",
        "fs.suid_dumpable",
        "1\nkernel.core_pattern = core",
    ),
    ("redirects", "net.ipv4.conf.all.accept_redirects", "1"),
    // Each network has to allow it as well, and systemd's own file forbids that.
    (
        "ways-of-the-sender",
        "net.ipv4.conf.all.accept_source_route",
        "1\nnet.ipv4.conf.default.accept_source_route = 1\nnet.ipv4.conf.*.accept_source_route = 1",
    ),
    ("wrong-senders", "net.ipv4.conf.default.rp_filter", "0"),
    ("own-addresses", "net.ipv4.conf.all.route_localnet", "1"),
    (
        "questions-to-all",
        "net.ipv4.icmp_echo_ignore_broadcasts",
        "0",
    ),
];

/// What a file can say to the kernel at every start and so make up for how it
/// was built, by the row of that table, with a value that does not.
const MADE_UP_FOR: &[(&str, &str, &str)] = &[
    ("CONFIG_BUG_ON_DATA_CORRUPTION", "kernel.panic_on_warn", "0"),
    ("CONFIG_BUG_ON_DATA_CORRUPTION", "kernel.warn_limit", "0"),
    ("CONFIG_MODULE_SIG", "kernel.modules_disabled", "0"),
    ("CONFIG_MODULE_SIG_FORCE", "kernel.modules_disabled", "0"),
    (
        "CONFIG_BPF_UNPRIV_DEFAULT_OFF",
        "kernel.unprivileged_bpf_disabled",
        "0",
    ),
    ("CONFIG_COMPAT_BRK", "kernel.randomize_va_space", "1"),
    ("CONFIG_DEFAULT_MMAP_MIN_ADDR", "vm.mmap_min_addr", "4096"),
    ("CONFIG_KEXEC", "kernel.kexec_load_disabled", "0"),
    ("CONFIG_LDISC_AUTOLOAD", "dev.tty.ldisc_autoload", "1"),
    ("CONFIG_PANIC_ON_OOPS", "kernel.panic_on_oops", "0"),
    ("CONFIG_PANIC_TIMEOUT", "kernel.panic", "0"),
    (
        "CONFIG_SECURITY_DMESG_RESTRICT",
        "kernel.dmesg_restrict",
        "0",
    ),
];

/// What a word of the loader makes up for in the same way, by the row, and how
/// the word begins.
#[rustfmt::skip]
const SAID_BY_THE_LOADER: &[(&str, &str)] = &[
    ("CONFIG_BUG_ON_DATA_CORRUPTION", "panic_on_warn"),
    ("CONFIG_DEBUG_FS", "debugfs="),
    ("CONFIG_HARDENED_USERCOPY", "hardened_usercopy="),
    ("CONFIG_HARDENED_USERCOPY_FALLBACK", "slab_common.usercopy_fallback="),
    ("CONFIG_HIBERNATION", "nohibernate"),
    ("CONFIG_IA32_EMULATION", "ia32_emulation="),
    ("CONFIG_INIT_ON_ALLOC_DEFAULT_ON", "init_on_alloc="),
    ("CONFIG_INIT_ON_ALLOC_DEFAULT_ON", "init_on_free="),
    ("CONFIG_INIT_ON_ALLOC_DEFAULT_ON", "page_poison="),
    ("CONFIG_INIT_ON_FREE_DEFAULT_ON", "init_on_free="),
    ("CONFIG_INIT_ON_FREE_DEFAULT_ON", "page_poison="),
    ("CONFIG_LEGACY_PTYS", "pty.legacy_count="),
    ("CONFIG_LEGACY_VSYSCALL_NONE", "vsyscall="),
    ("CONFIG_MODULE_SIG_FORCE", "module.sig_enforce"),
    ("CONFIG_PANIC_ON_OOPS", "oops="),
    ("CONFIG_PANIC_TIMEOUT", "panic="),
    ("CONFIG_RANDOMIZE_KSTACK_OFFSET_DEFAULT", "randomize_kstack_offset="),
    ("CONFIG_SECURITY_LANDLOCK", "lsm="),
    ("CONFIG_SECURITY_LOCKDOWN_LSM", "lsm="),
    ("CONFIG_SECURITY_YAMA", "lsm="),
    ("CONFIG_SLAB_FREELIST_HARDENED", "slab_debug"),
    ("CONFIG_SLAB_FREELIST_HARDENED", "slub_debug"),
    ("CONFIG_SLAB_MERGE_DEFAULT", "slab_debug"),
    ("CONFIG_SLAB_MERGE_DEFAULT", "slab_nomerge"),
    ("CONFIG_SLAB_MERGE_DEFAULT", "slub_debug"),
    ("CONFIG_X86_VSYSCALL_EMULATION", "vsyscall="),
];

/// What a kernel forbids by itself once the loader locks it down, and at which
/// level.
const LOCKED_DOWN: &[(&str, &str)] = &[
    ("CONFIG_ACPI_CUSTOM_METHOD", "lockdown="),
    ("CONFIG_DEVKMEM", "lockdown="),
    ("CONFIG_HIBERNATION", "lockdown="),
    ("CONFIG_KEXEC", "lockdown="),
    ("CONFIG_MODULE_SIG_FORCE", "lockdown="),
    ("CONFIG_PROC_KCORE", "lockdown=confidentiality"),
    ("CONFIG_STRICT_DEVMEM", "lockdown="),
];

pub(super) fn what_the_loader_says(tree: &Tree, look: &Look<'_>) -> Vec<String> {
    let own = KernelLines::read(tree);
    let beside = look.beside.iter().map(|one| &one.lines);
    let all = KernelLines::together([&own].into_iter().chain(beside));
    all.words().into_iter().map(|word| word.text).collect()
}

/// Without this one the kernel loads nothing for a program.
pub(super) fn somebody_loads_drivers(soil: &Soil) -> Done {
    match soil.there(b"/usr/sbin/modprobe") {
        true => Ok(()),
        false => soil.file(b"/usr/sbin/modprobe", b"x", 0o755),
    }
}

/// Without one nothing is told.
pub(super) fn a_kernel(soil: &Soil) -> Done {
    const KERNEL: &[u8] = b"/boot/vmlinuz-6.12.99";
    match soil.there(KERNEL) {
        true => Ok(()),
        false => soil.file(KERNEL, &crate::facts::kernel::make("6.12.99"), 0o644),
    }
}

/// The last part of the name of a setting: a script or a list says that much of
/// it, however it writes the rest.
fn last_part(key: &str) -> &str {
    key.rsplit(['.', '/']).next().unwrap_or(key).trim()
}

/// Where a system keeps what its kernel is told at every start.
fn is_a_list_of_the_system(file: &[u8]) -> bool {
    file == b"/etc/sysctl.conf" || split(file).0.ends_with(b"/sysctl.d")
}

/// The names of the settings in the lines of a list.
pub(super) fn keys_in(lines: &str) -> Vec<&str> {
    let keys = lines
        .lines()
        .filter_map(|line| Some(line.split_once('=')?.0));
    keys.filter(|key| key.contains(['.', '/'])).collect()
}

impl Examiner<'_> {
    /// From now on no script of the start, and no list that one of them names, says
    /// anything to the kernel under these names: what it says there comes after all
    /// files of the system's own, and makes up for what is wrong in them.
    pub(super) fn untold(&self, keys: &[&str]) -> Put {
        let words: BTreeSet<&str> = keys.iter().map(|key| last_part(key)).collect();
        let those = words.into_iter().map(|word| {
            let mut files = self.scripts.that_say(word);
            files.retain(|file| !is_a_list_of_the_system(file));
            (word.to_string(), files)
        });
        let those: Vec<(String, Vec<Vec<u8>>)> = those.collect();
        Box::new(move |soil| {
            for (word, files) in &those {
                for file in files {
                    soil.change(file, 0o755, |old| without(old, word))?;
                }
            }
            Ok(())
        })
    }

    /// The loader makes up for how any kernel was built, and no file can take
    /// that back: how one was built is no defect then.
    pub(super) fn is_for_the_loader(&self, row: &str) -> bool {
        // What a file says about the same setting comes later. This one is about
        // another.
        let is_the_same = |(option, key, _): &&(&str, &str, &str)| {
            *option == row
                && !(row == "CONFIG_MODULE_SIG_FORCE" && *key == "kernel.modules_disabled")
        };
        let mut locked = LOCKED_DOWN.iter().filter(|(option, _)| *option == row);
        locked.any(|(_, begins)| self.loader_says(begins))
            || !MADE_UP_FOR.iter().any(|one| is_the_same(&one)) && self.loader_makes_up(row)
    }

    fn loader_makes_up(&self, row: &str) -> bool {
        let mut words = SAID_BY_THE_LOADER
            .iter()
            .filter(|(option, _)| *option == row);
        words.any(|(_, begins)| self.loader_says(begins))
    }

    fn loader_says(&self, begins: &str) -> bool {
        self.loader.iter().any(|word| word.starts_with(begins))
    }

    /// The last of the lists that say what the kernel is told at every start:
    /// what it says counts. systemd does not read the older place, and the
    /// others read it last.
    fn last_list(&self, called: &str) -> String {
        const OLD: &str = "/etc/sysctl.conf";
        let first = self.system.first.as_ref();
        let systemd = first.is_some_and(|first| first.goes_on == GoesOn::Units);
        match !systemd && self.tree.stat(OLD.as_bytes()).is_some() {
            true => OLD.to_string(),
            false => format!("/etc/sysctl.d/zzz-{called}.conf"),
        }
    }

    /// The files below `/etc` that something in a unit or a script of the start is
    /// told of, and that speak of a list for the running kernel themselves: such a
    /// script may go through one and write there what it says.
    fn gone_by(&self) -> Vec<Vec<u8>> {
        let between = |b: &u8| b.is_ascii_whitespace() || b"\"'=;`()".contains(b);
        let texts = self.units_and_scripts();
        let words = texts.iter().flat_map(|text| text.split(between));
        let named = words.filter(|word| word.starts_with(b"/etc/"));
        let named: BTreeSet<&[u8]> = named.collect();
        let speaks = |text: &Vec<u8>| {
            const LIST: &[u8] = b"/etc/sysctl.";
            !text.contains(&0) && text.windows(LIST.len()).any(|part| part == LIST)
        };
        let texts = named
            .iter()
            .filter_map(|path| match self.tree.read(path, 1 << 18) {
                Found::There(text) if !text.starts_with(b"#!") => Some(text),
                _ => None,
            });
        texts.filter(speaks).collect()
    }

    /// Whether a file that tells the running kernel something has this word.
    pub(super) fn a_list_says(&self, word: &str) -> bool {
        let says = |text: &[u8]| text.windows(word.len()).any(|one| one == word.as_bytes());
        let of_the_start = self.lists.get_or_init(|| self.gone_by());
        if of_the_start.iter().any(|text| says(text)) {
            return true;
        }
        let places = [
            "/etc/sysctl.d",
            "/usr/local/lib/sysctl.d",
            "/usr/lib/sysctl.d",
            "/lib/sysctl.d",
        ]
        .map(str::as_bytes);
        let inside = |place: &&[u8]| -> Vec<Vec<u8>> {
            let names = self.tree.list(place).into_iter();
            names.map(|name| join(place, &name)).collect()
        };
        let mut lists: Vec<Vec<u8>> = places.iter().flat_map(inside).collect();
        lists.push(b"/etc/sysctl.conf".to_vec());
        lists
            .iter()
            .any(|list| match self.tree.read(list, 1 << 20) {
                Found::There(text) => says(&text),
                _ => false,
            })
    }

    /// Where a file of this system makes up for how a kernel was built: a line
    /// that takes it back, and the list it belongs in.
    pub(super) fn taken_back(&self, row: &str, called: &str) -> Option<(String, String)> {
        let (_, key, wrong) = MADE_UP_FOR.iter().find(|(option, ..)| *option == row)?;
        // What a file says comes after what the loader says about the same.
        let is_told = self.a_list_says(key.rsplit('.').next()?)
            || self.loader_makes_up(row)
            || self.loader_says(&format!("sysctl.{key}="));
        is_told.then(|| (self.last_list(called), format!("{key} = {wrong}\n")))
    }

    /// The settings that make up for how a kernel was built, by the row.
    pub(super) fn makes_up_for(row: &str) -> Vec<&'static str> {
        let its = MADE_UP_FOR.iter().filter(|(option, ..)| *option == row);
        its.map(|(_, key, _)| *key).collect()
    }

    /// Whether a file makes up for how any kernel was built, and no other file can
    /// take that back: some of these can only be switched on, and which list is
    /// the last one is certain only with systemd.
    pub(super) fn is_for_a_list(&self, row: &str) -> bool {
        const ONLY_ON: &[&str] = &[
            "CONFIG_BPF_UNPRIV_DEFAULT_OFF",
            "CONFIG_KEXEC",
            "CONFIG_MODULE_SIG",
            "CONFIG_MODULE_SIG_FORCE",
        ];
        let first = self.system.first.as_ref();
        let systemd = first.is_some_and(|first| first.goes_on == GoesOn::Units);
        let mut keys = MADE_UP_FOR.iter().filter(|(option, ..)| *option == row);
        let says = |key: &str| self.a_list_says(key.rsplit('.').next().unwrap_or(key));
        (ONLY_ON.contains(&row) || !systemd) && keys.any(|(_, key, _)| says(key))
    }

    /// Whether something else than its kernel starts the machine again, as far as
    /// the names of what is started and the settings of systemd say: a kernel
    /// that would stand still is no defect then.
    pub(super) fn is_started_again(&self) -> bool {
        const KEEPERS: [&str; 5] = [
            "kdump",
            "kdump-tools",
            "watchdog",
            "watchdogd",
            "wd_keepalive",
        ];
        const SETTINGS: [&str; 3] = ["/etc/systemd", "/usr/local/lib/systemd", "/usr/lib/systemd"];
        let first = self.system.first.as_ref();
        let mut services = KEEPERS.iter();
        let says = |file: &[u8]| match self.tree.read(file, 1 << 20) {
            Found::There(text) => {
                let mut lines = text.split(|b| *b == b'\n').map(<[u8]>::trim_ascii_start);
                lines.any(|line| line.starts_with(b"RuntimeWatchdogSec"))
            }
            _ => false,
        };
        first.is_some_and(|first| first.goes_on == GoesOn::Procd)
            || self.loader_says("systemd.watchdog_sec=")
            || services.any(|name| self.system.services.contains(*name) || self.scripts.start(name))
            || SETTINGS.iter().any(|place| {
                let parts = format!("{place}/system.conf.d");
                let names = self.tree.list(parts.as_bytes());
                let mut parts = names.iter().map(|name| join(parts.as_bytes(), name));
                says(format!("{place}/system.conf").as_bytes()) || parts.any(|part| says(&part))
            })
    }

    /// Whether the system itself keeps every driver out: then only a part of the
    /// kernel itself is a defect.
    pub(super) fn lets_no_driver_in(&self) -> bool {
        let by_a_script = ["modules_disabled", "kernel/modprobe", "kernel.modprobe"];
        by_a_script.iter().any(|word| self.scripts.speak_of(word))
            || self.a_list_says("modules_disabled")
            || self.a_list_says("modprobe")
            || self.loader_says("nomodule")
            || self.loader_says("sysctl.")
            || self.loader_says("module_blacklist=")
            || self.loader_says("modprobe.blacklist=")
    }

    /// Why nobody can say here whether one of these drivers is a defect: where
    /// something has to let a device on USB first, and where the system may lie
    /// in flash memory, which has no partitions of a disk.
    pub(super) fn hangs_on_more(&self, driver: &str) -> Option<&'static str> {
        let first = self.system.first.as_ref();
        let by_procd = first.is_some_and(|first| first.goes_on == GoesOn::Procd);
        let built_so = || {
            let mut files = self.tree.list(b"/boot").into_iter();
            let closed =
                ["0", "2"].map(|mode| format!("CONFIG_USB_DEFAULT_AUTHORIZATION_MODE={mode}"));
            files.any(|file| {
                let file = join(b"/boot", &file);
                closed.iter().any(|line| self.says(&file, line))
            })
        };
        match driver {
            "usb-storage"
                if self.system.services.contains("usbguard")
                    || self.loader_says("usbcore.authorized_default=")
                    || built_so() =>
            {
                Some("something has to let a device on USB before it can be used")
            }
            "jffs2"
                if by_procd
                    && self.is_there(b"/sbin/mount_root")
                    && self.look.partitions.is_empty() =>
            {
                Some("the system needs it where it lies in flash memory, and nothing says whether it does")
            }
            _ => None,
        }
    }

    /// Where the system mounts such a file system it needs the driver, and where
    /// its root is one.
    pub(super) fn is_mounted(&self, kind: &str) -> bool {
        let mut root = self.loader.iter();
        if root.any(|word| word.starts_with("rootfstype=") && word.contains(kind)) {
            return true;
        }
        let Found::There(fstab) = self.tree.read(b"/etc/fstab", 1 << 20) else {
            return false;
        };
        let fstab = String::from_utf8_lossy(&fstab);
        let mut words = fstab.split_whitespace();
        words.any(|word| word == kind)
    }

    /// From now on no file here keeps a driver out, and there is somebody who
    /// loads one.
    pub(super) fn nothing_keeps_drivers_out(&self) -> impl Fn(&Soil) -> Done {
        let mut told: Vec<Vec<u8>> = vec![b"/etc/modprobe.conf".to_vec()];
        for place in TOLD {
            let names = self.tree.list(place.as_bytes());
            told.extend(names.iter().map(|name| join(TOLD[0].as_bytes(), name)));
        }
        if self.tree.stat(OPENWRT).is_some() {
            told.push(OPENWRT.to_vec());
        }
        let has_modprobe = self.has_modprobe();
        move |soil: &Soil| {
            for file in &told {
                soil.change(file, 0o644, |_| Vec::new())?;
            }
            match has_modprobe {
                true => Ok(()),
                false => somebody_loads_drivers(soil),
            }
        }
    }

    /// Whether there is what the kernel starts when it wants a driver.
    pub(super) fn has_modprobe(&self) -> bool {
        command(self.tree, b"modprobe").is_some()
    }

    /// Whether a program of this system may have the kernel pass on packets of
    /// this kind, `ipv4` or `ipv6`: what is said about redirects then counts for
    /// nothing. Docker does it for IPv4 when it starts, libvirt for a network
    /// that leads outside, and systemd's program where a file asks for it.
    fn a_program_passes_on(&self, kind: &str) -> bool {
        let runs = |called: &[&str]| {
            let mut called = called.iter();
            called.any(|one| {
                let is_a_program = one.ends_with('d') && self.scripts.start(one);
                self.system.services.contains(*one) || is_a_program
            })
        };
        let any_says = |place: &str, words: &[&str]| {
            let names = self.tree.list(place.as_bytes()).into_iter();
            let mut files = names.map(|name| join(place.as_bytes(), &name));
            files.any(|file| words.iter().any(|word| self.says(&file, word)))
        };
        let of_docker = kind == "ipv4" || self.says(b"/etc/docker/daemon.json", "ipv6");
        let of_libvirt = match kind {
            "ipv4" => "<forward",
            _ => "ipv6",
        };
        const OF_SYSTEMD: [&str; 4] = [
            "IPForward=",
            "IPMasquerade=",
            "IPv4Forwarding=",
            "IPv6Forwarding=",
        ];
        runs(&["docker", "dockerd"]) && of_docker
            || runs(&["libvirtd", "virtnetworkd"])
                && any_says("/etc/libvirt/qemu/networks/autostart", &[of_libvirt])
            || runs(&["systemd-networkd"])
                && ["/etc/systemd", "/etc/systemd/network"]
                    .iter()
                    .any(|place| any_says(place, &OF_SYSTEMD))
    }

    /// Whether a rule of a firewall, or systemd's program for a network, looks at
    /// who sent a packet: then nobody can say whether the kernel has to.
    fn somebody_looks_at_senders(&self) -> bool {
        const PLACES: [&str; 10] = [
            "/etc",
            "/etc/nftables",
            "/etc/nftables.d",
            "/etc/iptables",
            "/etc/sysconfig",
            "/etc/ufw",
            "/etc/firewalld",
            "/etc/shorewall",
            "/etc/systemd/network",
            "/usr/lib/systemd/network",
        ];
        const BEGINS: [&str; 7] = [
            "nftables",
            "iptables",
            "rules",
            "before",
            "after",
            "direct",
            "interfaces",
        ];
        PLACES.iter().any(|place| {
            let names = self.tree.list(place.as_bytes()).into_iter();
            let all = place.contains("nftables") || place.ends_with("network");
            let named = |name: &Vec<u8>| BEGINS.iter().any(|one| name.starts_with(one.as_bytes()));
            let mut names = names.filter(|name| all || named(name));
            names.any(|name| {
                let file = join(place.as_bytes(), &name);
                ["rpfilter", "fib saddr", "IPv4ReversePathFilter="]
                    .iter()
                    .any(|word| self.says(&file, word))
            })
        })
    }

    /// Why the kernel cannot be told this wrong here: something else on the disk
    /// decides it.
    pub(super) fn is_decided(&self, row: &str, key: &str) -> Option<&'static str> {
        let first = self.system.first.as_ref();
        let systemd = first.is_some_and(|first| first.goes_on == GoesOn::Units);
        match row {
            "redirects" if key.starts_with("net.ipv4.") && self.a_program_passes_on("ipv4") => {
                Some(
                    "a program has the kernel pass on packets, and then it goes by no such message",
                )
            }
            "redirects"
                if key.starts_with("net.ipv6.")
                    && (self.a_program_passes_on("ipv6")
                        || self.scripts.speak_of("disable_ipv6")
                        || self.a_list_says("disable_ipv6")
                        || self.loader_says("ipv6.disable=")) =>
            {
                Some("the kernel has no IPv6 here, or passes on its packets")
            }
            "wrong-senders" if self.somebody_looks_at_senders() => {
                Some("something else looks at who sent a packet")
            }
            // Others than systemd may write each line as they come to it.
            "programs-for-the-kernel"
                if !systemd && self.a_list_says("unprivileged_bpf_disabled") =>
            {
                Some("a list sets it already to what nothing takes back")
            }
            _ => None,
        }
    }

    /// What this kernel can be told wrong: the key that counts here where there
    /// are two, and what cannot be.
    fn told_wrong(&self) -> (Vec<Told>, Vec<(&'static str, &'static str)>) {
        const INSTEAD: Told = ("redirects", "net.ipv6.conf.default.accept_redirects", "1");
        let (mut found, mut left_out) = (Vec::new(), Vec::new());
        for one in TOLD_WRONG {
            let others = std::iter::once(&INSTEAD).filter(|(row, ..)| *row == one.0);
            let mut both = std::iter::once(one).chain(others);
            match both.find(|(row, key, _)| self.is_decided(row, key).is_none()) {
                Some(one) => found.push(*one),
                None => left_out.extend(self.is_decided(one.0, one.1).map(|why| (one.0, why))),
            }
        }
        (found, left_out)
    }

    pub(super) fn runtime(&self, draw: &mut Draw) -> Questions {
        let list = self.last_list(&draw.name());
        let (told_wrong, left_out) = self.told_wrong();
        let ways = told_wrong.iter().map(|&(row, key, value)| {
            let list = list.clone();
            let lines = format!("{key} = {value}\n");
            let untold = self.untold(&keys_in(&lines));
            let put = move |soil: &Soil| {
                a_kernel(soil)?;
                untold(soil)?;
                soil.change(list.as_bytes(), 0o644, |old| behind(old, &lines))
            };
            Plan {
                row: Some(row),
                ..way(key, "in a file of its own", Box::new(put))
            }
        });
        Questions {
            left_out,
            ..Questions::of_ways(ways.collect(), self.told_while_it_runs(&told_wrong, draw))
        }
    }

    /// The same said by something that the system starts, after all files were
    /// read. Each in a copy of its own, for the files say it already.
    fn told_while_it_runs(&self, told_wrong: &[Told], draw: &mut Draw) -> Vec<Plan> {
        // With one line each, and none that a file may have settled before.
        let is_settled = |row: &str| {
            row == "programs-for-the-kernel" && self.a_list_says("unprivileged_bpf_disabled")
        };
        let plain: Vec<&Told> = told_wrong
            .iter()
            .filter(|(row, _, value)| !value.contains('\n') && !is_settled(row))
            .collect();
        let mut plans = Vec::new();
        let mut one =
            |draw: &mut Draw, says, start: &dyn Fn(&str, &str, &mut Draw) -> Option<Start>| {
                let &(row, key, value) = plain[draw.some(1, plain.len())[0]];
                let Some(start) = start(key, value, draw) else {
                    return;
                };
                let untold = self.untold(&[key]);
                let put = move |soil: &Soil| {
                    a_kernel(soil)?;
                    untold(soil)?;
                    start(soil)
                };
                plans.push(Plan {
                    row: Some(row),
                    ..way(key, says, Box::new(put))
                });
            };
        let by_a_program = |program: &'static str, words: String, draw: &mut Draw| {
            let (_, start) = self.at_boot(&format!("{program} {words}"), draw)?;
            let stub = self.program().bytes();
            let start: Start = Box::new(move |soil: &Soil| {
                if !soil.there(program.as_bytes()) {
                    soil.file(program.as_bytes(), &stub, 0o755)?;
                }
                start(soil)
            });
            Some(start)
        };
        one(draw, "by a command at boot", &|key, value, draw| {
            by_a_program("/sbin/sysctl", format!("-w {key}={value}"), draw)
        });
        one(draw, "by a script at boot", &|key, value, draw| {
            let to = key.replace('.', "/");
            by_a_program(
                "/bin/sh",
                format!("-c 'echo {value} > /proc/sys/{to}'"),
                draw,
            )
        });
        let file = |path: String, says: String| -> Start {
            Box::new(move |soil: &Soil| soil.file(path.as_bytes(), says.as_bytes(), 0o644))
        };
        if command(self.tree, b"systemd-tmpfiles").is_some() {
            one(draw, "in a line of tmpfiles.d", &|key, value, draw| {
                let line = format!("w /proc/sys/{} - - - - {value}\n", key.replace('.', "/"));
                Some(file(format!("/etc/tmpfiles.d/{}.conf", draw.name()), line))
            });
        }
        let mut udev = ["systemd-udevd", "udev"].into_iter();
        if udev.any(|service| self.is_started(service)) {
            one(draw, "in a rule for a device", &|key, value, draw| {
                let line = format!(
                    "ACTION==\"add\", SYSCTL{{{}}}=\"{value}\"\n",
                    key.replace('.', "/")
                );
                Some(file(
                    format!("/etc/udev/rules.d/{}.rules", draw.name()),
                    line,
                ))
            });
        }
        plans
    }

    /// Where a link on the way leads elsewhere, that other place is meant.
    pub(super) fn is_itself(&self, at: &str) -> bool {
        let above = at.match_indices('/').skip(1).map(|(end, _)| &at[..end]);
        let mut on_the_way = above.chain([at]);
        !on_the_way.any(|part| self.tree.link(part.as_bytes()).is_some())
    }

    /// Whether something else than the fstab has the say about what is mounted
    /// here: a script of the start, or a unit of the administrator's.
    pub(super) fn is_mounted_elsewhere(&self, at: &str) -> bool {
        let unit = at.trim_start_matches('/').replace('/', "-");
        let unit = format!("/etc/systemd/system/{unit}.mount");
        self.is_mounted_by_a_script(at) || self.is_there(unit.as_bytes())
    }

    /// Whether a command that is added to the start mounts something over what
    /// scripts mount at a place: what an inittab starts besides comes when the
    /// scripts are done that it waits for.
    pub(super) fn is_mounted_first(&self, at: &str) -> bool {
        let first = self.system.first.as_ref();
        let by_an_inittab = [GoesOn::Busybox, GoesOn::SystemV, GoesOn::Procd];
        let mut those = self.mounts.iter().filter(|one| one.at == at).peekable();
        first.is_some_and(|first| by_an_inittab.contains(&first.goes_on))
            && those.peek().is_some()
            && those.all(|one| one.is_first)
    }

    fn is_mounted_by_a_script(&self, at: &str) -> bool {
        let is_mounted = self.mounts.iter().any(|one| one.at == at);
        (is_mounted || self.mounted_by_scripts.contains(at)) && !self.asks_the_fstab(at)
    }

    /// The same mistake where a script mounts something at a place: its own command
    /// no longer has this option, where nothing else mounts anything there and that
    /// one is run in any case; or else another command comes after the script and
    /// mounts something over it. `None` where neither can be.
    fn wrong_in_a_script(
        &self,
        (row, at, options, lacks): (&'static str, &'static str, &str, &'static str),
        draw: &mut Draw,
    ) -> Option<Plan> {
        let those: Vec<&Mounting> = self.mounts.iter().filter(|one| one.at == at).collect();
        let unit = format!("{}.mount", at.trim_start_matches('/').replace('/', "-"));
        let mut units = UNITS.iter().map(|place| format!("{place}/{unit}"));
        let first = self.system.first.as_ref();
        let by_a_unit = first.is_some_and(|first| first.goes_on == GoesOn::Units)
            && units.any(|unit| self.is_there(unit.as_bytes()));
        if let ([one], false) = (&those[..], by_a_unit || self.fstab_has(at)) {
            let kind = one.kind.as_deref().unwrap_or_default();
            // FAT has no marks and no device files, whatever is said of it, and
            // nobody adds a program to what is made once.
            let is_none = ["squashfs", "erofs", "cramfs", "iso9660"].contains(&kind)
                || ["vfat", "msdos", "exfat"].contains(&kind) && lacks != "noexec";
            let has_it = one.options.iter().any(|own| own == lacks);
            if one.is_sure && has_it && !is_none {
                let (script, text) = (one.by.clone(), one.text.clone());
                let instead = text.replace(lacks, lacks.trim_start_matches("no"));
                let put = move |soil: &Soil| {
                    soil.change(&script, 0o755, |old| {
                        let old = String::from_utf8_lossy(&old).into_owned();
                        old.replace(&text, &instead).into_bytes()
                    })
                };
                return Some(Plan {
                    row: Some(row),
                    ..way(
                        at,
                        "in the command of a script that mounts it",
                        Box::new(put),
                    )
                });
            }
        }
        let mut programs = ["/bin/mount", "/usr/bin/mount", "/sbin/mount"].into_iter();
        let program = programs.find(|path| self.is_there(path.as_bytes()));
        let program = program.filter(|_| self.is_mounted_first(at))?;
        let command = format!("{program} -t tmpfs -o {options} tmpfs {at}");
        let (_, start) = self.at_boot(&command, draw)?;
        Some(Plan {
            row: Some(row),
            ..way(at, "by a command at boot", start)
        })
    }

    /// OpenRC mounts what belongs below `/dev` as the fstab says, and by words of
    /// its own only where that has no line for it.
    fn asks_the_fstab(&self, at: &str) -> bool {
        const ASKS: &[u8] = b"fstabinfo --mount";
        let script = self.tree.read(b"/etc/init.d/devfs", 1 << 20);
        let asks =
            matches!(script, Found::There(text) if text.windows(ASKS.len()).any(|one| one == ASKS));
        asks && at.starts_with("/dev/")
    }

    /// Whether the fstab has a line for this place.
    pub(super) fn fstab_has(&self, at: &str) -> bool {
        let Found::There(text) = self.tree.read(b"/etc/fstab", 1 << 20) else {
            return false;
        };
        let text = String::from_utf8_lossy(&text);
        let has_it = text.lines().filter_map(mounts_at).any(|place| place == at);
        has_it
    }

    pub(super) fn mounted(&self, draw: &mut Draw) -> Questions {
        let places = MOUNTED.iter().filter(|(_, at, ..)| self.is_itself(at));
        let (elsewhere, places): (Vec<_>, Vec<_>) =
            places.partition(|(_, at, ..)| self.is_mounted_elsewhere(at));
        let ways = places.into_iter().map(|&(row, at, options, _)| {
            let line = format!("tmpfs {at} tmpfs {options} 0 0\n");
            let put = move |soil: &Soil| {
                soil.change(b"/etc/fstab", 0o644, |old| in_the_fstab(old, &line))
            };
            Plan {
                row: Some(row),
                ..way(at, "in the list of mounts", Box::new(put))
            }
        });
        let mut ways: Vec<Plan> = ways.collect();
        let mut left_out = Vec::new();
        for one in elsewhere {
            let (row, at, ..) = *one;
            let by_a_script = self.is_mounted_by_a_script(at);
            match by_a_script
                .then(|| self.wrong_in_a_script(*one, draw))
                .flatten()
            {
                Some(plan) => ways.push(plan),
                None => left_out.push((
                    row,
                    "not the fstab but something else says how it is mounted",
                )),
            }
        }
        Questions {
            left_out,
            ..Questions::of_ways(ways, Vec::new())
        }
    }

    pub(super) fn drivers(&self, draw: &mut Draw) -> Questions {
        let free = self.nothing_keeps_drivers_out();
        let free = std::sync::Arc::new(free);
        let place = format!("/lib/modules/6.12.99-{}", draw.name());
        let none = self.lets_no_driver_in();
        let (mut ways, mut left_out) = (Vec::new(), Vec::new());
        for (index, (driver, mounted, asked_by, leads_to)) in DRIVERS.iter().enumerate() {
            if !mounted.is_empty() && self.is_mounted(mounted) {
                continue;
            }
            if let Some(why) = self.hangs_on_more(driver) {
                left_out.push((*driver, why));
                continue;
            }
            let (place, free) = (place.clone(), std::sync::Arc::clone(&free));
            let inside = index % 2 == 1 || none;
            let put = move |soil: &Soil| {
                let used = format!("{place}/kernel/used.ko");
                if !soil.there(used.as_bytes()) {
                    soil.file(used.as_bytes(), b"x", 0o644)?;
                }
                // Without one of those that carry something nobody can use it.
                let carries = (*driver == "can").then_some("can-raw");
                if inside {
                    let list = format!("{place}/modules.builtin");
                    let all = [driver].into_iter().chain(carries.as_ref());
                    let line: String = all.map(|one| format!("kernel/{one}.ko\n")).collect();
                    let add = |old: Vec<u8>| [old, line.into_bytes()].concat();
                    return soil.change(list.as_bytes(), 0o644, add);
                }
                free(soil)?;
                let add = |to: &str, line: String| {
                    let list = format!("{place}/{to}");
                    let behind = |old: Vec<u8>| [old, line.into_bytes()].concat();
                    soil.change(list.as_bytes(), 0o644, behind)
                };
                let path = |module: &str| format!("kernel/{module}.ko.xz");
                let module = |module: &str| {
                    let there = format!("{place}/{}", path(module));
                    soil.file(there.as_bytes(), b"x", 0o644)
                };
                module(driver)?;
                carries.map_or(Ok(()), module)?;
                add("modules.alias", format!("alias {asked_by} {leads_to}\n"))?;
                if driver.replace('-', "_") == *leads_to {
                    return add("modules.dep", format!("{}:\n", path(driver)));
                }
                module(leads_to)?;
                add(
                    "modules.dep",
                    format!("{}: {}\n", path(leads_to), path(driver)),
                )
            };
            let shape = match inside {
                true => "a part of the kernel itself",
                false => "a module that nothing keeps out",
            };
            ways.push(Plan {
                row: Some(driver),
                ..way(*driver, shape, Box::new(put))
            });
        }
        Questions {
            left_out,
            ..Questions::of_ways(ways, Vec::new())
        }
    }
}
