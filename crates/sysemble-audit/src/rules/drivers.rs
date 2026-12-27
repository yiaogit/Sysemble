//! Drivers that hardly any system needs, and that the kernel loads all the same
//! as soon as somebody asks for what they can do: whoever opens a connection of
//! a rare kind, or plugs something in.

use super::table::{row, verdict, Answer, Row};
use super::Verdict;
use crate::catalogue::Severity;
use crate::facts::kernel::{Modules, NO_KERNEL};
use crate::facts::modprobe::{self, asked, is_a_device, Asked, By, Way};
use crate::facts::startup::first::Init;
use crate::facts::Facts;
use crate::text::{listed, sentence, shown};
use crate::tree::{name, tell};

pub(crate) struct Driver {
    pub row: Row,
    /// The option it is configured with.
    option: &'static str,
    /// What the kernel asks for when a program needs it.
    by: &'static [&'static str],
    /// It matters by what is plugged in, too.
    plugged: bool,
}

const fn driver(row: Row, option: &'static str, by: &'static [&'static str]) -> Driver {
    Driver {
        row,
        option,
        by,
        plugged: false,
    }
}

const fn of_a_device(row: Row, option: &'static str, by: &'static [&'static str]) -> Driver {
    Driver {
        row,
        option,
        by,
        plugged: true,
    }
}

#[rustfmt::skip]
pub(crate) const TABLE: &[Driver] = &[
    // ---- Kinds of networks: any program can ask for one.
    driver(row!("atm", Medium,
        "The driver for ATM networks is not there, or is not loaded when somebody asks",
        "Any program can use this driver, and few people look for mistakes in it.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_atm_disabled"]),
        "CONFIG_ATM", &["net-pf-8", "net-pf-20"]),
    driver(row!("can", Medium,
        "The driver for CAN networks is not there, or is not loaded when somebody asks",
        "Any program can use this driver; only machines and vehicles speak to each other in this way.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_can_disabled"]),
        "CONFIG_CAN", &["net-pf-29"]),
    driver(row!("dccp", Medium,
        "The driver for DCCP connections is not there, or is not loaded when somebody asks",
        "Any program can use this driver; mistakes in it have given programs the rights of root.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_dccp_disabled"]),
        "CONFIG_IP_DCCP", &["net-pf-2-proto-33-type-6", "net-pf-2-proto-0-type-6",
            "net-pf-10-proto-33-type-6", "net-pf-10-proto-0-type-6"]),
    driver(row!("rds", Low,
        "The driver for RDS connections is not there, or is not loaded when somebody asks",
        "Any program can use this driver; only some clusters of databases need it.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_rds_disabled"]),
        "CONFIG_RDS", &["net-pf-21"]),
    driver(row!("sctp", Medium,
        "The driver for SCTP connections is not there, or is not loaded when somebody asks",
        "Any program can use this driver; hardly anything but telephone networks needs it.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_sctp_disabled"]),
        "CONFIG_IP_SCTP", &["net-pf-2-proto-132", "net-pf-10-proto-132"]),
    driver(row!("tipc", Low,
        "The driver for TIPC connections is not there, or is not loaded when somebody asks",
        "Any program can use this driver; only some clusters of machines need it.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_tipc_disabled"]),
        "CONFIG_TIPC", &["net-pf-30"]),
    of_a_device(row!("bluetooth", Medium,
        "The driver for Bluetooth is not there, or is not loaded when somebody asks",
        "Where the machine has an adapter for Bluetooth that is switched on, whoever is near enough reaches this driver by radio.",
        [nist "CM-7", nist "AC-18", cis "4.8", cra "(2)(j)"], ["kernel_module_bluetooth_disabled"]),
        "CONFIG_BT", &["net-pf-31"]),
    // ---- File systems: whoever makes one writes what the kernel reads.
    driver(row!("cramfs", Low,
        "The driver for cramfs file systems is not there, or is not loaded when somebody asks",
        "Where such a file system is mounted, whoever made it decides what an old driver has to make of it.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_cramfs_disabled"]),
        "CONFIG_CRAMFS", &["fs-cramfs"]),
    driver(row!("freevxfs", Low,
        "The driver for VxFS file systems is not there, or is not loaded when somebody asks",
        "Where such a file system is mounted, whoever made it decides what an old driver has to make of it.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_freevxfs_disabled"]),
        "CONFIG_VXFS_FS", &["fs-vxfs"]),
    driver(row!("hfs", Low,
        "The driver for HFS file systems is not there, or is not loaded when somebody asks",
        "Where such a file system is mounted, whoever made it decides what an old driver has to make of it.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_hfs_disabled"]),
        "CONFIG_HFS_FS", &["fs-hfs"]),
    driver(row!("hfsplus", Low,
        "The driver for HFS+ file systems is not there, or is not loaded when somebody asks",
        "Where such a file system is mounted, whoever made it decides what an old driver has to make of it.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_hfsplus_disabled"]),
        "CONFIG_HFSPLUS_FS", &["fs-hfsplus"]),
    driver(row!("jffs2", Low,
        "The driver for JFFS2 file systems is not there, or is not loaded when somebody asks",
        "Where such a file system is mounted from flash memory, whoever made it decides what an old driver has to make of it.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_jffs2_disabled"]),
        "CONFIG_JFFS2_FS", &["fs-jffs2"]),
    driver(row!("udf", Low,
        "The driver for UDF file systems is not there, or is not loaded when somebody asks",
        "Where such a file system is mounted, whoever made it decides what the driver has to make of it.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_udf_disabled"]),
        "CONFIG_UDF_FS", &["fs-udf"]),
    // ---- What somebody plugs in.
    of_a_device(row!("firewire-core", Low,
        "The driver for FireWire is not there, or is not loaded when somebody asks",
        "What is plugged into FireWire and says that it is a disk can read and write the memory past the processor, unless the machine keeps devices out of it.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_firewire-core_disabled"]),
        "CONFIG_FIREWIRE", &[]),
    of_a_device(row!("usb-storage", Medium,
        "The driver for disks on USB is not there, or is not loaded when somebody asks",
        "Whoever gets to the machine and may mount disks can carry files in and out on a stick.",
        [nist "CM-7", nist "MP-7", cis "10.3", cra "(2)(j)"], ["kernel_module_usb-storage_disabled"]),
        "CONFIG_USB_STORAGE", &[]),
    of_a_device(row!("uvcvideo", Medium,
        "The driver for cameras on USB is not there, or is not loaded when somebody asks",
        "Where there is a camera, a program that gets hold of it sees whoever sits in front of it.",
        [nist "CM-7", cis "4.8", cra "(2)(j)"], ["kernel_module_uvcvideo_disabled"]),
        "CONFIG_USB_VIDEO_CLASS", &[]),
];

/// The drivers for CAN that carry something: without one of them a program that
/// asks for such a network gets none, whatever else the kernel has inside.
const CAN_CARRIES: [(&str, &str); 4] = [
    ("can_raw", "CONFIG_CAN_RAW"),
    ("can_bcm", "CONFIG_CAN_BCM"),
    ("can_isotp", "CONFIG_CAN_ISOTP"),
    ("can_j1939", "CONFIG_CAN_J1939"),
];

/// Whether nothing on the disk makes use of a driver that is there: that is
/// known only of one.
fn is_of_no_use(facts: &Facts, called: &str) -> bool {
    let kernels = &facts.kernels;
    let lists = kernels.modules.iter();
    let is_there = |(module, option): (&str, &str)| {
        let mut lists = lists.clone();
        lists.any(|one| {
            let inside = one.builtin.as_ref();
            one.names.contains_key(module) || inside.is_some_and(|all| all.contains(module))
        }) || kernels.in_use().iter().any(|config| config.is(option, "y"))
    };
    let is_known = kernels.modules.iter().any(|one| one.builtin.is_some());
    called == "can" && is_known && !CAN_CARRIES.into_iter().any(is_there)
}

/// Whether what somebody plugs in at FireWire gets at the memory: the driver for
/// disks there lets a disk do so, and a setting lets everything. Without either
/// the controller asks the processor for each access.
fn firewire_reaches_the_memory(facts: &Facts) -> bool {
    const DISKS: &str = "firewire_sbp2";
    let kernels = &facts.kernels;
    let configs = kernels.in_use();
    let is_built = |option: &str| configs.iter().any(|config| config.is(option, "y"));
    let wanted = modprobe::Driver {
        name: DISKS,
        by: &[],
        plugged: true,
    };
    let comes_in = |modules: &Modules| {
        let inside = modules.builtin.as_ref();
        inside.is_some_and(|all| all.contains(DISKS))
            || modules.names.contains_key(DISKS)
                && matches!(asked(facts, &wanted, modules), Asked::Loaded(_))
    };
    // Before 3.14 the setting was one for the build.
    is_built("CONFIG_FIREWIRE_SBP2")
        || is_built("CONFIG_FIREWIRE_OHCI_REMOTE_DMA")
        || facts.modprobe.is_given("firewire_ohci", "remote_dma")
        || kernels.modules.iter().any(comes_in)
}

/// What follows on this disk when a driver comes in.
fn follows(facts: &Facts, driver: &Driver) -> &'static str {
    match driver.row.id {
        "firewire-core" if !firewire_reaches_the_memory(facts) => {
            "Few people use it any more, and so few look for mistakes in it."
        }
        _ => driver.row.why,
    }
}

/// Why nobody can say whether a disk on USB can be used once it is plugged in:
/// something has to let it first.
fn usb_waits_for_leave(facts: &Facts) -> Option<String> {
    const DAEMON: &[u8] = b"usbguard-daemon";
    let mut started = facts.startup.started.iter();
    let guards = started
        .any(|one| one.when.on_the_way_up() && one.words.iter().any(|word| name(word) == DAEMON));
    let says = |path: &str| {
        let bytes = facts
            .tree
            .says(path.as_bytes(), 1024 * 1024, &mut Vec::new());
        String::from_utf8_lossy(&bytes.unwrap_or_default()).into_owned()
    };
    // `allow` and nothing behind it is a rule for every device.
    let lets_all_in = || {
        let rules = says("/etc/usbguard/rules.conf");
        let any = rules.lines().any(|line| line.trim() == "allow");
        any
    };
    if guards && !lets_all_in() {
        return Some(
            "`usbguard-daemon` says which USB devices may be used, and whether a disk is among \
             them was not looked at"
                .to_string(),
        );
    }
    // 0: none before somebody lets it. 2: none that is plugged in from outside.
    let is_closed = |value: &str| matches!(value, "0" | "2");
    if let Some(word) = facts.kernel_line.last("usbcore.authorized_default") {
        return is_closed(&word.text).then(|| {
            format!(
                "`{}` tells the kernel `usbcore.authorized_default={}`: a disk on USB cannot be \
                 used before something lets it, and whether anything does is not known",
                word.by, word.text
            )
        });
    }
    const BUILT: &str = "CONFIG_USB_DEFAULT_AUTHORIZATION_MODE";
    let configs = facts.kernels.in_use();
    let mut values = configs.iter().filter_map(|config| config.get(BUILT));
    let value = values.find(|value| is_closed(&shown(value)))?;
    Some(format!(
        "a kernel is built with `{BUILT}={}`: a disk on USB cannot be used before something lets \
         it, and whether anything does is not known",
        shown(value)
    ))
}

/// Why nobody can say whether the driver for JFFS2 is needed: in flash memory
/// `mount_root` lays what is written over the root with it, and no file says so.
/// What lies on the partitions of a disk is not in flash memory.
fn may_need_jffs2(facts: &Facts) -> Option<String> {
    const PROGRAM: &[u8] = b"/sbin/mount_root";
    let is_started = facts.startup.first.init == Some(Init::Procd);
    let is_it = is_started && facts.tree.stat(PROGRAM).is_some();
    (is_it && facts.look.partitions.is_empty()).then(|| {
        "where this system lies in flash memory its `/sbin/mount_root` needs the driver for \
         JFFS2, and whether it does is not known"
            .to_string()
    })
}

/// Without a finding, and why that is no defect:
/// * a driver that is neither inside the kernel nor a module on the disk;
/// * the one for CAN networks where none of those is there that carry something
///   on them;
/// * one that no start loads and no name leads to, or that is refused then: only
///   root loads it, on purpose. Distributions take names out of drivers that
///   hardly anybody needs;
/// * one for a file system the system itself mounts: it needs it, and the note
///   names it.
pub(crate) fn kept_out(facts: &Facts) -> Verdict {
    // A mount nobody could read may be of one of these file systems, and then a
    // finding is about a driver the system needs. No pass comes from that.
    let mut unseen = facts.modprobe.unseen.clone();
    unseen.extend(facts.kernels.unseen.iter().cloned());
    let mut open = Vec::new();
    // One the system mounts by itself has to be there.
    let is_mounted = |driver: &&Driver| {
        let mut kinds = driver.by.iter().filter_map(|name| name.strip_prefix("fs-"));
        // The root itself need not stand in any list. The kernel tries these in
        // their order.
        let of_the_root = facts.kernel_line.last("rootfstype");
        let of_the_root = of_the_root.map_or(String::new(), |word| word.text);
        let is_there = |kind: &str| {
            let mut mounts = facts.mounts.mounts.iter();
            mounts.any(|mount| mount.kind == kind.as_bytes())
                || of_the_root.split(',').any(|one| one == kind)
        };
        kinds.any(is_there)
    };
    let mounted = TABLE.iter().filter(is_mounted);
    let mounted: Vec<&str> = mounted.map(|driver| driver.row.id).collect();
    let answers: Vec<(&Row, Answer)> = TABLE
        .iter()
        .map(|driver| {
            let its = match mounted.contains(&driver.row.id) {
                true => Answer::NotHere,
                false => answer(facts, driver, &mut open),
            };
            // It comes in, and whether that is a defect hangs on something else.
            let but = match (&its, driver.row.id) {
                (Answer::Fails(_), "usb-storage") => usb_waits_for_leave(facts),
                (Answer::Fails(_), "jffs2") => may_need_jffs2(facts),
                _ => None,
            };
            let its = match but {
                None => its,
                Some(why) => {
                    tell(&mut open, why);
                    Answer::CannotTell
                }
            };
            (&driver.row, its)
        })
        .collect();
    let mut verdict = verdict(answers, Severity::Medium, NO_KERNEL);
    if !mounted.is_empty() {
        let names = listed(&mounted, 5);
        verdict = verdict.noting(format!("Left out, because the system mounts it: {names}."));
    }
    let verdict = open
        .iter()
        .fold(verdict, |all, why| all.noting(sentence(why)));
    verdict.without(&unseen)
}

/// `open` gets the reasons why nobody can say it of a row.
fn answer(facts: &Facts, driver: &Driver, open: &mut Vec<String>) -> Answer {
    let kernels = &facts.kernels;
    if kernels.kernels.is_empty() && kernels.modules.is_empty() {
        return Answer::NotHere;
    }
    let called = driver.row.id;
    if is_of_no_use(facts, called) {
        return Answer::Holds;
    }
    let module = called.replace('-', "_");
    let configs = kernels.in_use();
    let built_in = |one: &&Modules| {
        one.builtin
            .as_ref()
            .is_some_and(|all| all.contains(&module))
    };
    if kernels.modules.iter().find(built_in).is_some()
        || configs.iter().any(|config| config.is(driver.option, "y"))
    {
        let why = format!(
            "It is a part of the kernel itself (`{}=y`), so no file below `/etc/modprobe.d` keeps it out. {}",
            driver.option,
            follows(facts, driver)
        );
        return Answer::fails(called, why);
    }
    let there = kernels.modules.iter();
    let mut there = there
        .filter(|one| one.names.contains_key(&module))
        .peekable();
    if there.peek().is_some() {
        let wanted = modprobe::Driver {
            name: &module,
            by: driver.by,
            plugged: driver.plugged,
        };
        let mut answer = Answer::Holds;
        for modules in there {
            match asked(facts, &wanted, modules) {
                Asked::Refused => {}
                Asked::Loaded(way) => {
                    return Answer::fails(called, comes_in(&way, &module, follows(facts, driver)))
                }
                Asked::Unknown(why) => {
                    tell(open, why);
                    answer = Answer::CannotTell;
                }
            }
        }
        return answer;
    }
    // Not there as a module: whether the kernel has it inside has to be said.
    let lists = kernels.modules.iter().any(|one| one.builtin.is_some());
    if lists || !configs.is_empty() {
        return Answer::Holds;
    }
    let mut shut = kernels.without_config().into_iter();
    let why = match shut.find_map(|kernel| kernel.packed_with) {
        // Its configuration may be in there.
        Some(how) => format!(
            "which drivers the kernel has inside is not known, for what is packed with {how} is \
             not read here, and there is no `modules.builtin`"
        ),
        None => "which drivers the kernel has inside is not on the disk: there is neither its \
                 configuration nor a `modules.builtin`"
            .to_string(),
    };
    tell(open, why);
    Answer::CannotTell
}

fn comes_in(way: &Way, module: &str, why: &str) -> String {
    let by = match &way.by {
        By::Start(file) => format!("at every start, for `{file}` says so"),
        By::Name(name) if is_a_device(name) => format!("for a device that is called `{name}`"),
        By::Name(name) => format!("when somebody asks for `{name}`"),
        By::Rule(file) => format!("for a device, by a rule in `{file}`"),
    };
    let by_another = match (way.leads_to == module, way.is_needed) {
        (true, _) => String::new(),
        (_, true) => format!(", by way of `{}`, which needs it", way.leads_to),
        (_, false) => format!(", by way of `{}`, which brings it along", way.leads_to),
    };
    let nothing = "nothing in `modprobe.d` keeps it out".to_string();
    let but = way.but.clone().unwrap_or(nothing);
    format!("It is on the disk, and loaded {by}{by_another}; {but}. {why}")
}
