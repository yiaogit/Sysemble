//! `kernel-runtime-settings`: what the running kernel is told at every start,
//! and what it does by itself where nothing tells it.
//!
//! What only some systems can do without (forwarding packets, IPv6, namespaces
//! for everybody) has no row, and neither has what is a matter of taste.

use std::collections::BTreeSet;

use super::kernel::without_a_kernel;
use super::table::{row, verdict, Answer, Row};
use super::Verdict;
use crate::catalogue::Severity;
use crate::facts::kernel::{release, Config, NO_KERNEL};
use crate::facts::network::{self, Passes};
use crate::facts::restarts::stops_after_a_mistake;
use crate::facts::sysctl::dotted;
use crate::facts::{conf, Facts};
use crate::text::{listed, sentence, shown};
use crate::tree::tell;

/// What a kernel takes that nobody tells anything. Some systems change that in
/// theirs, and the disk does not show it: so a row must not hold by the word of
/// the source alone where one is known that takes something worse, nor fail
/// where one takes something better.
#[derive(Clone, Copy)]
enum ByItself {
    /// What the source says, and no system is known that changes which side of
    /// the row it is on.
    Is(&'static str),
    /// The same, but for a kernel that is called hardened: it takes more.
    Plainly(&'static str),
    /// The same from this release on; before that the source said something
    /// worse, and some systems did not.
    Since((u32, u32), &'static str),
    /// What the kernel's configuration says.
    Built(fn(&Config) -> String),
    /// Systems differ.
    Differs,
    /// What it was built with. The table about that speaks of it, so here only
    /// what a file sets counts.
    AsBuilt,
}

pub(crate) struct Setting {
    pub row: Row,
    keys: &'static [&'static str],
    /// Whether a value is a good one.
    good: fn(&str) -> bool,
    by_itself: ByItself,
    /// The option without which a kernel has no such setting.
    needs: &'static str,
    /// The release that had such a setting first. Some older kernels got it as
    /// well.
    came: Option<(u32, u32)>,
    /// What counts for those that nothing sets, by how their names begin.
    instead: &'static [Instead],
    /// What comes of a value of this key that is not a good one, on this disk.
    harm: fn(&Facts, &str) -> Harm,
    /// Why a good value of this key is not enough to say that the row holds.
    unless: fn(&Facts, &str) -> Option<String>,
    /// A value that the kernel lets nobody take back once it was written.
    stays: Option<&'static str>,
    /// What follows from a value of one of the keys, where that is not what the
    /// row says.
    follows: fn(&str, &str) -> Option<&'static str>,
    /// A value that is good enough for the row, and what it still lets through.
    weak: Option<(&'static str, &'static str)>,
    /// Whether what is said for one network counts for that one beside what is
    /// said for all of them.
    each: bool,
}

/// What comes of a value that is not a good one.
#[derive(Clone)]
enum Harm {
    /// What the row says.
    Its,
    /// None: something else on the disk sees to that.
    None,
    /// The same as the row says, but only by what else is there: this.
    By(String),
    /// Nobody can say, and why.
    Unknown(String),
}

const fn set(
    row: Row,
    keys: &'static [&'static str],
    good: fn(&str) -> bool,
    by_itself: ByItself,
) -> Setting {
    Setting {
        row,
        keys,
        good,
        by_itself,
        needs: "",
        came: None,
        instead: &[],
        harm: |_, _| Harm::Its,
        unless: |_, _| None,
        stays: None,
        follows: |_, _| None,
        weak: None,
        each: false,
    }
}

impl Setting {
    const fn with(mut self, option: &'static str) -> Setting {
        self.needs = option;
        self
    }

    const fn came_with(mut self, release: (u32, u32)) -> Setting {
        self.came = Some(release);
        self
    }

    const fn or(mut self, instead: &'static [Instead]) -> Setting {
        self.instead = instead;
        self
    }

    const fn harms(mut self, harm: fn(&Facts, &str) -> Harm) -> Setting {
        self.harm = harm;
        self
    }

    const fn unless(mut self, unless: fn(&Facts, &str) -> Option<String>) -> Setting {
        self.unless = unless;
        self
    }

    const fn stays(mut self, value: &'static str) -> Setting {
        self.stays = Some(value);
        self
    }

    const fn but(mut self, follows: fn(&str, &str) -> Option<&'static str>) -> Setting {
        self.follows = follows;
        self
    }

    const fn each(mut self) -> Setting {
        self.each = true;
        self
    }

    const fn weakly(mut self, value: &'static str, says: &'static str) -> Setting {
        self.weak = Some((value, says));
        self
    }
}

/// Since 4.15 a kernel that is told `0` puts other numbers in the place of its
/// addresses. The real ones come out when its loader wants them, and where
/// anybody may measure the kernel: then `/proc/kallsyms` has them for all.
fn shown_pointers(facts: &Facts, _: &str) -> Harm {
    let kernels = facts.kernels.kernels.iter();
    let versions = kernels.map(|kernel| kernel.version.as_deref().and_then(release));
    let versions: Vec<Option<(u32, u32)>> = versions.collect();
    if versions.iter().flatten().any(|version| *version < (4, 15)) {
        return Harm::Its;
    }
    let words = facts.kernel_line.words();
    let mut plain = words
        .iter()
        .filter(|word| matches!(&word.text[..], "no_hash_pointers" | "hash_pointers=never"));
    if let Some(word) = plain.next() {
        return Harm::By(format!(
            "`{}` tells the kernel `{}`: it shows its addresses as they are",
            word.by, word.text
        ));
    }
    let nothing_to_measure = of_all(facts, |config| config.is_off("CONFIG_PERF_EVENTS"));
    match facts.sysctl.value("kernel/perf_event_paranoid") {
        Some((value, by))
            if !nothing_to_measure && number(value).is_some_and(|value| value < 2) =>
        {
            Harm::By(format!(
                "`{by}` sets `kernel.perf_event_paranoid` to `{value}`, and where everybody may \
                 measure the kernel `/proc/kallsyms` tells everybody its addresses"
            ))
        }
        _ if versions.contains(&None) => Harm::Unknown(
            "what the kernel shows with `kernel.kptr_restrict` at `0` goes by its version, and \
             that is not known"
                .to_string(),
        ),
        _ => Harm::None,
    }
}

/// Whether that is so of every kernel, by how it was built.
fn of_all(facts: &Facts, is_so: impl Fn(&Config) -> bool) -> bool {
    let configs = facts.kernels.in_use();
    facts.kernels.without_config().is_empty()
        && !configs.is_empty()
        && configs.iter().all(|config| is_so(config))
}

/// Where nothing is translated for programs there is nothing to harden.
fn translates(facts: &Facts, _: &str) -> Harm {
    let can_stop = |config: &Config| !config.is("CONFIG_BPF_JIT_ALWAYS_ON", "y");
    let has_to_be_told =
        |config: &Config| can_stop(config) && !config.is("CONFIG_BPF_JIT_DEFAULT_ON", "y");
    let told = facts.sysctl.value("net/core/bpf_jit_enable");
    match told.map(|(value, _)| value) {
        Some("0") if of_all(facts, can_stop) => Harm::None,
        Some("0") if facts.kernels.in_use().into_iter().all(can_stop) => Harm::Unknown(
            "whether a kernel can be told not to translate programs goes by how it was built, and \
             that is not on the disk"
                .to_string(),
        ),
        None if of_all(facts, has_to_be_told) => Harm::None,
        _ => Harm::Its,
    }
}

/// Where a program has the kernel pass on packets once it runs, the kernel takes
/// back what was said for all networks before, and for IPv4 it then wants that
/// and what is said for the one a packet comes from. For IPv6 it does not listen.
/// Where a file has it do so already the program changes nothing any more.
fn redirected(facts: &Facts, key: &str) -> Harm {
    let ipv6 = key.starts_with("net/ipv6/");
    let switches = match ipv6 {
        true => &["net/ipv6/conf/all/forwarding"][..],
        false => &["net/ipv4/ip_forward", "net/ipv4/conf/all/forwarding"],
    };
    let mut told = switches.iter().filter_map(|key| facts.sysctl.value(key));
    if told.any(|(value, _)| not_zero(value)) {
        return Harm::Its;
    }
    match network::passes_on(facts, ipv6) {
        Passes::No => Harm::Its,
        Passes::Yes => Harm::None,
        Passes::Unknown(why) => Harm::Unknown(why),
    }
}

/// The kernel listens to no such message for IPv6, and a program does.
fn a_program_listens(facts: &Facts, key: &str) -> Option<String> {
    let ipv6 = key.starts_with("net/ipv6/");
    ipv6.then(|| network::follows_redirects(facts))?
}

/// Such a packet comes in only where the network it comes from allows it as
/// well. systemd's own file forbids that for each of them.
fn some_network_allows_it(facts: &Facts, _: &str) -> Harm {
    const DEFAULT: &str = "net/ipv4/conf/default/accept_source_route";
    let is_zero = |key: &str| {
        let told = facts.sysctl.values(key);
        !told.is_empty() && told.iter().all(|(value, _)| value.is_some_and(zero))
    };
    let single = facts.sysctl.of_single_networks(DEFAULT);
    // What is said for every name goes before what new networks begin with.
    let is_for_all = |key: &&str| key.split('/').nth(3) == Some("*");
    let of_the_others = single.iter().copied().find(is_for_all).unwrap_or(DEFAULT);
    match is_zero(of_the_others) && single.into_iter().all(is_zero) {
        true => Harm::None,
        false => Harm::Its,
    }
}

/// Something else may look at who sent a packet.
fn nobody_looks_at_senders(facts: &Facts, _: &str) -> Harm {
    network::looks_at_senders(facts).map_or(Harm::Its, Harm::Unknown)
}

/// Whether a copy is kept anywhere: the kernel may have no way to make one, or
/// hand it to a program that does nothing with it.
fn keeps_copies(facts: &Facts, _: &str) -> Harm {
    let makes_none =
        |config: &Config| config.is_off("CONFIG_COREDUMP") || config.is_off("CONFIG_ELF_CORE");
    let goes_nowhere = |to: &str| {
        let program = to.strip_prefix('|').unwrap_or_default();
        let program = program.split_whitespace().next().unwrap_or_default();
        match program.rsplit('/').next().unwrap_or_default() {
            "false" | "true" => true,
            "systemd-coredump" => {
                let kept = conf::last(facts.tree, "coredump.conf", "Storage");
                kept.is_some_and(|(value, _)| value == "none")
            }
            _ => false,
        }
    };
    let told = facts.sysctl.values("kernel/core_pattern");
    let to_nobody = !told.is_empty()
        && told
            .iter()
            .all(|(value, _)| value.is_some_and(goes_nowhere));
    match to_nobody || of_all(facts, makes_none) {
        true => Harm::None,
        false => Harm::Its,
    }
}

/// A kernel that is older than a setting, and whether it surely lacks it: some
/// older ones got it as well, which the list of its names says where there is
/// one.
fn older<'f>(facts: &'f Facts, came: (u32, u32), key: &str) -> Option<(&'f str, bool)> {
    const LIST_MAX: u64 = 64 * 1024 * 1024;
    let own = format!("sysctl_{}", key.rsplit('/').next().unwrap_or(key));
    let kernels = facts.kernels.kernels.iter();
    let versions = kernels.filter_map(|kernel| kernel.version.as_deref());
    let mut versions = versions.filter(|version| release(version).is_some_and(|is| is < came));
    versions.find_map(|version| {
        let lists = [
            format!("/boot/System.map-{version}"),
            format!("/usr/lib/modules/{version}/System.map"),
            format!("/lib/modules/{version}/System.map"),
        ];
        let mut lists = lists.iter().filter_map(|list| {
            let bytes = facts.tree.read(list.as_bytes(), LIST_MAX);
            Some(String::from_utf8_lossy(bytes.there()?).into_owned())
        });
        match lists.next() {
            Some(list) if list.contains(&own) => None,
            // It is the whole list, for every kernel since 3.6 has this one.
            Some(list) if list.contains("sysctl_protected_symlinks") => Some((version, true)),
            _ => Some((version, false)),
        }
    })
}

/// Whether the kernel has IPv6, and speaks it.
fn has_ipv6(facts: &Facts) -> bool {
    let off = facts.sysctl.value("net/ipv6/conf/all/disable_ipv6");
    let line = facts.kernel_line.last("ipv6.disable");
    !(of_all(facts, |config| config.get("CONFIG_IPV6").is_none())
        || off.is_some_and(|(value, _)| value == "1")
        || line.is_some_and(|word| word.sure && word.text == "1"))
}

fn zero(value: &str) -> bool {
    value == "0"
}

fn one(value: &str) -> bool {
    value == "1"
}

fn one_or_two(value: &str) -> bool {
    matches!(value, "1" | "2")
}

fn not_zero(value: &str) -> bool {
    number(value).is_some_and(|value| value > 0)
}

/// As the kernel reads one: also `0x10`.
fn number(value: &str) -> Option<i64> {
    match value.strip_prefix("0x") {
        Some(digits) => i64::from_str_radix(digits, 16).ok(),
        None => value.parse().ok(),
    }
}

/// A program that keeps what was in the memory when the kernel ended can switch
/// this on by itself.
fn by_a_program_for_mistakes(facts: &Facts, _: &str) -> Harm {
    match stops_after_a_mistake(facts) {
        true => Harm::None,
        false => Harm::Its,
    }
}

/// Neither everything (1), nor showing what runs and crashing (8), nor ending
/// programs (64).
fn harmless_keys(value: &str) -> bool {
    number(value).is_some_and(|bits| bits & (1 | 8 | 64) == 0)
}

use ByItself::{AsBuilt, Built, Differs, Is, Plainly, Since};

#[rustfmt::skip]
pub(crate) const TABLE: &[Setting] = &[
    // ---- What the kernel shows.
    set(row!("addresses", Medium,
        "The memory of programs lies at other addresses every time they start",
        "An attack that knows where everything lies needs only one try.",
        [nist "SC-30(2)", nist "SI-16", cis "10.5", cra "(2)(k)", etsi "MI-ISO-7"], ["sysctl_kernel_randomize_va_space"]),
        // The source: 2, and 1 when it is built for the oldest programs, as it is unless somebody says no.
        &["kernel/randomize_va_space"], |value| value == "2",
        Built(|config| if config.is("CONFIG_COMPAT_BRK", "y") { "1" } else { "2" }.to_string()))
        .but(|_, value| (value == "1").then_some("What a program takes as it runs begins right behind \
            the program: whoever knows where one of them lies knows it of both.")),
    set(row!("kernel-pointers", Medium,
        "The kernel shows its addresses to nobody who has not every right",
        "Whoever knows the kernel's addresses need not guess in an attack on it.",
        [nist "SC-30", nist "CM-6(a)", cra "(2)(j)", etsi "MI-ISO-1"], ["sysctl_kernel_kptr_restrict"]),
        // The source: 0, a hardened kernel: 2.
        &["kernel/kptr_restrict"], one_or_two, Plainly("0")).harms(shown_pointers),
    set(row!("kernel-messages", Low,
        "No file gives everybody the kernel's messages that only root was to read",
        "The kernel's messages tell which faults the machine has, and some give away where something lies in the kernel.",
        [nist "SI-11(b)", cra "(2)(j)", etsi "MI-ISO-1"], ["sysctl_kernel_dmesg_restrict"]),
        &["kernel/dmesg_restrict"], one, AsBuilt),
    set(row!("performance-counters", Low,
        "Programs measure the kernel only with more rights",
        "How long something takes in the kernel tells what it works on, and the part that measures that had many holes.",
        [nist "AC-6", cra "(2)(j)", etsi "MI-ISO-6"], ["sysctl_kernel_perf_event_paranoid"]),
        // The source: 2, and 1 before 4.6. Debian takes 3 and Ubuntu 4.
        &["kernel/perf_event_paranoid"], |value| number(value).is_some_and(|value| value >= 2), Since((4, 6), "2"))
        .with("CONFIG_PERF_EVENTS"),
    // ---- What programs may do to each other and to the kernel.
    set(row!("other-programs", Medium,
        "A program looks into another one only when that is its own child or allows it",
        "A program that was taken over can read the memory of others of the same account, with the passwords in it.",
        [nist "SC-39", nist "AC-6", cra "(2)(j)", etsi "MI-ISO-2"], ["sysctl_kernel_yama_ptrace_scope"]),
        // The source: 1. Debian took 0 for many years.
        &["kernel/yama/ptrace_scope"], |value| matches!(value, "1" | "2" | "3"), Differs).with("CONFIG_SECURITY_YAMA"),
    set(row!("programs-for-the-kernel", Medium,
        "No file lets everybody give the kernel programs to run",
        "Every program can give the kernel programs to run, and holes in what checks these have been found again and again.",
        [nist "AC-6", nist "SC-7(10)", cra "(2)(j)", etsi "MI-ISO-1"],
        ["sysctl_kernel_unprivileged_bpf_disabled", "sysctl_kernel_unprivileged_bpf_disabled_accept_default"]),
        // Once it is 1 the kernel takes nothing else.
        &["kernel/unprivileged_bpf_disabled"], one_or_two, AsBuilt).with("CONFIG_BPF_SYSCALL").stays("1"),
    set(row!("translated-programs", Low,
        "What the kernel translates for a program does not hold what the program chose",
        "By the numbers in such a program somebody can put code of his own into the kernel, for a hole there to run it.",
        [nist "SC-39", cra "(2)(k)", etsi "MI-ISO-7"], ["sysctl_net_core_bpf_jit_harden"]),
        // The source: 0. Red Hat's take 1 since 9, by a change of their own, and a hardened kernel 2.
        &["net/core/bpf_jit_harden"], one_or_two, Differs).with("CONFIG_BPF_JIT").harms(translates),
    set(row!("first-addresses", Medium,
        "No file lets programs use the first addresses",
        "A mistake in the kernel that leads to the first addresses makes it work with what a program put there, unless the processor forbids it.",
        [nist "SI-16", cra "(2)(k)", etsi "MI-ISO-2"], ["sysctl_vm_mmap_min_addr"]),
        &["vm/mmap_min_addr"], |value| number(value).is_some_and(|value| value >= 32768), AsBuilt),
    set(row!("after-a-mistake", Low,
        "No file makes the kernel go on after a mistake of its own",
        "After a mistake of its own the kernel goes on in a state nobody has thought of, and an attack gets to try again.",
        [nist "SC-24", etsi "MI-CSFR"], ["sysctl_kernel_panic_on_oops"]),
        &["kernel/panic_on_oops"], one, AsBuilt).harms(by_a_program_for_mistakes),
    set(row!("emergency-keys", Low,
        "The keys for emergencies (SysRq) neither show what the kernel is doing nor end programs",
        "Whoever is at the keyboard can end what guards the machine, or bring its kernel down.",
        [nist "AC-6(1)", nist "CM-7", cra "(2)(j)", etsi "MI-PDDI-2"], ["sysctl_kernel_sysrq"]),
        // The configuration, and 1 before it had a word for that.
        &["kernel/sysrq"], harmless_keys,
        Built(|config| config.get("CONFIG_MAGIC_SYSRQ_DEFAULT_ENABLE").map_or("1".to_string(), shown)))
        .with("CONFIG_MAGIC_SYSRQ"),
    // ---- Files.
    set(row!("links", Medium,
        "Nobody is led to somebody else's file by a link in a directory open to all",
        "A program with more rights that writes a file in `/tmp` can be led to write over any other.",
        [nist "AC-6(1)", nist "CM-6(a)", cra "(2)(f)", etsi "MI-ISO-4"],
        ["sysctl_fs_protected_symlinks", "sysctl_fs_protected_hardlinks"]),
        // The source: 0. Debian takes 1, and so does a hardened kernel. Another name for a file is always on
        // the same file system, and `/tmp` is often one of its own.
        &["fs/protected_symlinks", "fs/protected_hardlinks"], one, Differs)
        .but(|key, _| key.ends_with("hardlinks").then_some("Somebody can keep a second name for a file that is \
            not his, and have a program with more rights change it by that name.")),
    set(row!("files-of-others", Medium,
        "Nobody writes into a file or pipe somebody else put into a directory open to all",
        "Whoever puts a file or a pipe into a directory open to all first can read what a program with more rights then writes to it.",
        [nist "AC-6(1)", nist "CM-6(a)", cra "(2)(f)", etsi "MI-ISO-4"],
        ["sysctl_fs_protected_regular", "sysctl_fs_protected_fifos"]),
        // The source: 0, a hardened kernel: 2. What Debian changes for links it does not for these.
        &["fs/protected_regular", "fs/protected_fifos"], one_or_two, Plainly("0")).came_with((4, 19)),
    set(row!("memory-dumps", Medium,
        "A program with more rights leaves no copy of its memory that others can read",
        "A program with more rights that ends by a mistake leaves a copy of its memory that others can read: password hashes and keys can be in it.",
        [nist "SI-11(a)", cra "(2)(e)", etsi "MI-ACSD"], ["sysctl_fs_suid_dumpable"]),
        // The source: 0, always. Who wants such copies (2) says so in a file.
        &["fs/suid_dumpable"], |value| matches!(value, "0" | "2"), Is("0")).harms(keeps_copies),
    // ---- The network.
    set(row!("redirects", Medium,
        "Another machine cannot tell the system to send its packets elsewhere",
        "Whoever is in the same network can have the system send its packets by way of him.",
        [nist "CM-7(a)", nist "SC-7(a)", cis "4.8", cra "(2)(j)", etsi "MI-ISO-1"],
        ["sysctl_net_ipv4_conf_all_accept_redirects", "sysctl_net_ipv4_conf_default_accept_redirects",
         "sysctl_net_ipv6_conf_default_accept_redirects"]),
        // For IPv6 the kernel asks each network alone: the one for all of them changes nothing.
        &["net/ipv4/conf/all/accept_redirects", "net/ipv4/conf/default/accept_redirects",
          "net/ipv6/conf/default/accept_redirects"], zero, Is("1"))
        // The source: 1. When the system passes on packets, IPv6 does not listen, and for IPv4 the kernel
        // itself switches off the one for all networks and then wants both.
        .or(&[("net/ipv4/", "net/ipv4/ip_forward", not_zero), ("net/ipv4/", "net/ipv4/conf/all/forwarding", not_zero),
              ("net/ipv6/", "net/ipv6/conf/all/forwarding", not_zero)]).each()
        .harms(redirected).unless(a_program_listens),
    set(row!("ways-of-the-sender", Medium,
        "A packet does not say by which way it is to go",
        "With a packet that says by which way it is to go somebody can get past a firewall, or have answers to an address that is not his.",
        [nist "CM-7(a)", nist "SC-7(a)", cis "4.8", cra "(2)(j)", etsi "MI-ISO-1"],
        ["sysctl_net_ipv4_conf_all_accept_source_route"]),
        // The source: 0. This one alone forbids it; the kernel wants both. For IPv6 0 and 1 are the same:
        // only what less than 0 forbids goes through.
        &["net/ipv4/conf/all/accept_source_route"], zero, Is("0")).harms(some_network_allows_it),
    set(row!("wrong-senders", Medium,
        "The kernel drops packets from senders that no answer could reach",
        "Whatever stands on a packet as its sender is believed: somebody outside can write an address from inside.",
        [nist "CM-7(a)", nist "SC-7(a)", cis "4.8", cra "(2)(j)", etsi "MI-ISO-1"],
        ["sysctl_net_ipv4_conf_all_rp_filter", "sysctl_net_ipv4_conf_default_rp_filter"]),
        // The source: 0. The larger one of what is said for all networks and for each counts.
        &["net/ipv4/conf/default/rp_filter"], one_or_two, Is("0"))
        .or(&[("net/ipv4/", "net/ipv4/conf/all/rp_filter", one_or_two)]).each().harms(nobody_looks_at_senders)
        .weakly("2", "an address from inside on a packet from outside is still believed, which only `1` forbids"),
    set(row!("own-addresses", Medium,
        "Nobody outside reaches what listens only for the machine itself",
        "Services that trust everything on 127.0.0.1 can get packets from the network.",
        [nist "SC-7(a)", cis "4.8", cra "(2)(j)", etsi "MI-ISO-1"],
        ["sysctl_net_ipv4_conf_all_route_localnet", "sysctl_net_ipv4_conf_all_accept_local"]),
        // The source: 0 for both, always. Either of the two is enough, the one for all or that of a network.
        &["net/ipv4/conf/all/route_localnet", "net/ipv4/conf/default/route_localnet",
          "net/ipv4/conf/all/accept_local", "net/ipv4/conf/default/accept_local"], zero, Is("0")).each()
        .but(|key, _| key.ends_with("accept_local").then_some("The system takes packets from the network that \
            carry an address of its own as their sender.")),
    set(row!("questions-to-all", Low,
        "The system does not answer a question that went to a whole network",
        "One packet with somebody else's address makes all machines that answer send to him.",
        [nist "SC-5", cis "4.8", cra "(2)(h)", etsi "MI-RLIM"],
        ["sysctl_net_ipv4_icmp_echo_ignore_broadcasts", "sysctl_net_ipv4_icmp_ignore_bogus_error_responses"]),
        // The source: 1 for both, since 2.6. `icmp_echo_ignore_all` makes up for none of it: what a whole
        // network is asked for the time is answered all the same.
        &["net/ipv4/icmp_echo_ignore_broadcasts", "net/ipv4/icmp_ignore_bogus_error_responses"], one, Is("1"))
        .but(|key, _| key.ends_with("bogus_error_responses").then_some("Wrong answers from others fill the log.")),
    set(row!("floods", Medium,
        "The kernel answers under a flood of connections that are never finished",
        "Whoever begins enough connections and finishes none keeps everybody else out.",
        [nist "SC-5(1)", nist "SC-5(2)", cra "(2)(h)", etsi "MI-RLIM"], ["sysctl_net_ipv4_tcp_syncookies"]),
        // The source: 1 for a kernel that can do it, and that has to be asked for when it is built.
        &["net/ipv4/tcp_syncookies"], one_or_two, Is("1")).with("CONFIG_SYN_COOKIES"),
];

/// Without a finding, and why that is no defect:
/// * a setting this kernel was built without;
/// * one that nothing sets, when the kernel does the right thing by itself, or
///   when that goes by how it was built: the table about that speaks of it.
///
/// No answer has one that nothing sets when kernels differ in what they take,
/// and the disk does not tell which this one is.
pub(crate) fn settings(facts: &Facts) -> Verdict {
    if facts.kernels.kernels.is_empty() {
        return without_a_kernel(facts, "");
    }
    let (mut untold, mut open) = (Vec::new(), Vec::new());
    let answers: Vec<(&Row, Answer)> = TABLE
        .iter()
        .map(|one| (&one.row, one.answer(facts, &mut untold, &mut open)))
        .collect();
    let verdict = verdict(answers, Severity::Medium, NO_KERNEL).without(&facts.sysctl.unseen);
    let verdict = open
        .iter()
        .fold(verdict, |all, why| all.noting(sentence(why)));
    let weak = TABLE.iter().filter_map(|one| one.lets_through(facts));
    let verdict = weak.fold(verdict, Verdict::noting);
    let them = match untold.len() {
        0 => return verdict,
        1 => "it",
        _ => "them",
    };
    let place = facts.sysctl.place(facts.tree);
    verdict.noting(format!(
        "Nothing was found that sets {}, and kernels differ in what they take by themselves; set \
         {them} in `{place}`.",
        listed(&untold, 8)
    ))
}

impl Setting {
    /// What a value that passes still lets through, where one of its keys, or
    /// what counts in their place, has it.
    fn lets_through(&self, facts: &Facts) -> Option<String> {
        let (weak, says) = self.weak?;
        let instead = self.instead.iter().map(|(_, other, _)| *other);
        let of_single = |key: &&'static str| facts.sysctl.of_single_networks(key);
        let single = self.keys.iter().filter(|_| self.each).flat_map(of_single);
        let mut keys = self.keys.iter().copied().chain(instead).chain(single);
        // What is said last counts.
        let is_weak = |key: &&str| {
            let last = facts.sysctl.value(key);
            last.is_some_and(|(value, _)| value == weak)
        };
        let key = keys.find(is_weak)?;
        Some(format!("`{}` is `{weak}`: {says}.", dotted(key)))
    }

    /// `untold` gets the settings nobody can tell the value of, and `open` why
    /// nobody can say what comes of one.
    fn answer(&self, facts: &Facts, untold: &mut Vec<String>, open: &mut Vec<String>) -> Answer {
        // A kernel that says how it was built and does not name this has none.
        let mut configs = facts.kernels.in_use();
        let any_config = !configs.is_empty();
        configs.retain(|config| self.needs.is_empty() || config.is(self.needs, "y"));
        if any_config && configs.is_empty() && facts.kernels.without_config().is_empty() {
            return Answer::NotHere;
        }
        let known_before = (untold.len(), open.len());
        let (mut any, mut wrong) = (false, Vec::new());
        let (mut doubt, mut unknown) = (Vec::new(), Vec::new());
        let ipv6 = has_ipv6(facts);
        let single = self.keys.iter().filter(|_| self.each);
        let single: BTreeSet<&str> = single
            .flat_map(|key| facts.sysctl.of_single_networks(key))
            .collect();
        let keys = self.keys.iter().copied().chain(single.iter().copied());
        for key in keys.filter(|key| ipv6 || !key.starts_with("net/ipv6/")) {
            let counts = |(begins, other, good): &Instead| {
                key.starts_with(begins) && facts.sysctl.value(other).is_some_and(|it| good(it.0))
            };
            let by_another = || self.instead.iter().any(counts);
            if single.contains(key) && by_another() {
                continue;
            }
            let mut is_wrong = |value: &str, says: String| {
                let says = match (self.harm)(facts, key) {
                    Harm::Its => says,
                    Harm::By(this) => this,
                    Harm::None => return,
                    Harm::Unknown(why) => return tell(&mut doubt, why),
                };
                let why = (self.follows)(key, value).unwrap_or(self.row.why);
                wrong.push((dotted(key), format!("{says}. {why}")));
            };
            // What has a part of its own for each network goes by the pattern
            // for all of them as well.
            let told = facts.sysctl.values(key);
            let older = self.came.and_then(|came| older(facts, came, key));
            let is_bad = |value: Option<&str>| !value.is_some_and(self.good);
            if let Some(value) = self
                .stays
                .filter(|_| told.iter().any(|(it, _)| is_bad(*it)))
            {
                any = true;
                if facts.sysctl.once(key, value) {
                    continue;
                }
                if let Some(by) = facts.sysctl.before(key, value) {
                    unknown.push(format!(
                        "`{by}` sets `{}` to `{value}`, which nothing takes back, and a later line \
                         to something else: whether the first one is written goes by the program \
                         that reads these files",
                        dotted(key)
                    ));
                    continue;
                }
            }
            if !told.is_empty() {
                any = true;
                for (value, by) in told {
                    match value {
                        Some(value) if (self.good)(value) => match older {
                            Some((version, true)) => {
                                let says = format!("`{version}` does not have this setting");
                                is_wrong(value, says);
                            }
                            Some((version, false)) => unknown.push(format!(
                                "whether `{version}` has `{}` is not known: only some kernels that \
                                 old do",
                                dotted(key)
                            )),
                            None => unknown.extend((self.unless)(facts, key)),
                        },
                        Some(value) => is_wrong(value, format!("`{by}` sets it to `{value}`")),
                        None => unknown.push(format!(
                            "what `{by}` sets `{}` to is known only once it runs",
                            dotted(key)
                        )),
                    }
                }
                continue;
            }
            if matches!(self.by_itself, AsBuilt) {
                continue;
            }
            any = true;
            if by_another() {
                continue;
            }
            let (taken, of_all) = self.taken(facts, &configs);
            match taken.iter().find(|(value, _)| !(self.good)(value)) {
                Some((value, why)) => {
                    let by_itself = match older {
                        None => format!("by itself the kernel takes `{value}`{why}"),
                        Some((version, _)) => {
                            format!(
                                "`{version}` takes `{value}` by itself, or does not have it at all"
                            )
                        }
                    };
                    let says = "Nothing that is read at the start sets it, and";
                    is_wrong(value, format!("{says} {by_itself}"));
                }
                None if of_all || matches!((self.harm)(facts, key), Harm::None) => {}
                None => untold.push(dotted(key)),
            }
        }
        open.extend(doubt.into_iter().chain(unknown));
        match (any, wrong.is_empty()) {
            (false, _) => Answer::NotHere,
            (true, false) => Answer::Fails(wrong),
            (true, true) if (untold.len(), open.len()) > known_before => Answer::CannotTell,
            (true, true) => Answer::Holds,
        }
    }

    /// The values the kernels that are there take by themselves, as far as that
    /// is known, each with why; and whether it is known of all of them. The
    /// configurations are those that have the setting.
    fn taken(&self, facts: &Facts, configs: &[&Config]) -> (Vec<(String, String)>, bool) {
        let told = !configs.is_empty() && facts.kernels.without_config().is_empty();
        let plain = |value: &str| vec![(value.to_string(), String::new())];
        let mut versions = facts
            .kernels
            .kernels
            .iter()
            .filter_map(|kernel| kernel.version.as_deref());
        match self.by_itself {
            Plainly(_) if versions.any(|version| version.contains("hardened")) => {
                (Vec::new(), false)
            }
            Is(value) | Plainly(value) if told || self.needs.is_empty() => (plain(value), true),
            Is(_) | Plainly(_) | Differs | AsBuilt => (Vec::new(), false),
            Since(first, value) => {
                let mut kernels = facts.kernels.kernels.iter();
                let of_all = kernels.all(|kernel| {
                    let version = kernel.version.as_deref().and_then(release);
                    version.is_some_and(|version| version >= first)
                });
                (plain(value), of_all)
            }
            Built(says) => {
                let taken = configs.iter().map(|config| {
                    let which = config.version.as_deref().filter(|_| configs.len() > 1);
                    let which = which.map_or("it".to_string(), |version| format!("`{version}`"));
                    (says(config), format!(", as {which} was built"))
                });
                (taken.collect(), told)
            }
        }
    }
}

/// An option, the key that takes its place, and which values do.
type Instead = (&'static str, &'static str, fn(&str) -> bool);

/// Settings that take the place of something the kernel was built without, for
/// the table about that.
pub(crate) const INSTEAD: &[Instead] = &[
    (
        "CONFIG_BPF_UNPRIV_DEFAULT_OFF",
        "kernel/unprivileged_bpf_disabled",
        one_or_two,
    ),
    ("CONFIG_COMPAT_BRK", "kernel/randomize_va_space", |value| {
        value == "2"
    }),
    ("CONFIG_BUG_ON_DATA_CORRUPTION", "kernel/panic_on_warn", one),
    ("CONFIG_BUG_ON_DATA_CORRUPTION", "kernel/warn_limit", one),
    ("CONFIG_KEXEC", "kernel/kexec_load_disabled", one),
    ("CONFIG_LDISC_AUTOLOAD", "dev/tty/ldisc_autoload", zero),
    ("CONFIG_PANIC_ON_OOPS", "kernel/panic_on_oops", one),
    ("CONFIG_MODULE_SIG", "kernel/modules_disabled", one),
    ("CONFIG_MODULE_SIG_FORCE", "kernel/modules_disabled", one),
    // Less than zero is at once.
    ("CONFIG_PANIC_TIMEOUT", "kernel/panic", |value| {
        let value = value.parse::<i64>();
        value.is_ok_and(|value| value < 0 || (1..=600).contains(&value))
    }),
    (
        "CONFIG_SECURITY_DMESG_RESTRICT",
        "kernel/dmesg_restrict",
        one,
    ),
];
