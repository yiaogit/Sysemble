//! What the running kernel is told at every start.

use super::*;

const RULE: &str = "kernel-runtime-settings";

/// [`good`] with a kernel and what systemd tells every kernel.
fn with_kernel(says: &str) -> Little {
    let little = good();
    little
        .file("/boot/vmlinuz-6.12.1", 0o644, crate::facts::kernel::make("6.12.1"))
        .file("/boot/config-6.12.1", 0o644, "# Linux/x86 6.12.1 Kernel\nCONFIG_X86_64=y\nCONFIG_IPV6=y\nCONFIG_PERF_EVENTS=y\nCONFIG_BPF_JIT=y\nCONFIG_BPF_JIT_DEFAULT_ON=y\nCONFIG_SECURITY_YAMA=y\nCONFIG_MAGIC_SYSRQ=y\n")
        .file("/usr/lib/sysctl.d/50-default.conf", 0o644, BY_SYSTEMD)
        .file("/etc/sysctl.d/90-ours.conf", 0o644, says);
    little
}

const BY_SYSTEMD: &str = "# of 257\nkernel.sysrq = 16\nnet.ipv4.conf.default.rp_filter = 2\n\
    net.ipv4.conf.*.rp_filter = 2\n-net.ipv4.conf.all.rp_filter\n\
    -net.ipv4.conf.all.promote_secondaries = 1\nfs.protected_hardlinks = 1\n\
    fs.protected_symlinks = 1\nfs.protected_regular = 1\nfs.protected_fifos = 1\n";
const OURS: &str =
    "kernel.kptr_restrict=1\nkernel.yama.ptrace_scope=1\nnet.core.bpf_jit_harden=2\n\
    net/ipv4/conf/all/accept_redirects=0\nnet.ipv4.conf.default.accept_redirects=0\n\
    net.ipv6.conf.*.accept_redirects = 0\n";

fn answer(little: &Little) -> RuleResult {
    let rules = little.look(Some(&declared()));
    of(&rules, RULE).clone()
}

#[test]
fn what_the_kernel_is_told_is_what_it_should_be() {
    assert_eq!(with(&good(), RULE), ["not_applicable"]);
    let fine = answer(&with_kernel(OURS));
    assert_eq!(fine.outcome, Outcome::Pass, "{:#?}", fine.findings);
    assert!(fine.held.contains(&"redirects".to_string()));
    // Nothing of ours: what the kernel does by itself.
    let whats = with(&with_kernel(""), RULE);
    let by_itself = [
        "net.ipv4.conf.all.accept_redirects",
        "net.ipv4.conf.default.accept_redirects",
        "net.ipv6.conf.default.accept_redirects",
    ];
    assert_eq!(whats, by_itself);
    let why = &answer(&with_kernel("")).findings[0].why;
    assert!(
        why.contains("Nothing that is read at the start sets it"),
        "{why}"
    );
}

/// How a row fares: held, without an answer, named by a finding, or not there.
fn fares(little: &Little, row: &str) -> &'static str {
    let found = answer(little);
    let is = |rows: &[String]| rows.iter().any(|one| one == row);
    let fails = found
        .findings
        .iter()
        .any(|one| one.row.as_deref() == Some(row));
    match (is(&found.held), is(&found.unanswered), fails) {
        (true, false, false) => "held",
        (false, true, false) => "unanswered",
        (false, false, true) => "fails",
        (false, false, false) => "not there",
        _ => panic!("{row}: {found:#?}"),
    }
}

/// [`good`] with a kernel of this version, how that was built where it is
/// known, and what a file tells it.
fn a_kernel(version: &str, built: Option<&str>, says: &str) -> Little {
    let little = good();
    let image = crate::facts::kernel::make(version);
    little
        .file(&format!("/boot/vmlinuz-{version}"), 0o644, image)
        .file("/etc/sysctl.d/90-ours.conf", 0o644, says);
    if let Some(built) = built {
        let built = format!("# Linux/x86 {version} Kernel\nCONFIG_X86_64=y\n{built}");
        little.file(&format!("/boot/config-{version}"), 0o644, built);
    }
    little
}

/// Debian's kernel took 0 for Yama where the source says 1, and Red Hat's take 1
/// for the translated programs where it says 0: then nobody can tell from the
/// outside, and only what sets it is an answer.
#[test]
fn a_value_that_kernels_differ_in_is_known_only_when_something_sets_it() {
    let yama = "CONFIG_SECURITY_YAMA=y\nCONFIG_BPF_JIT=y\nCONFIG_BPF_JIT_DEFAULT_ON=y\n";
    let unset = a_kernel("6.12.1", Some(yama), "");
    let of_red_hat = a_kernel("6.12.0-55.9.1.el10_0.x86_64", Some(yama), "");
    for row in ["other-programs", "links", "translated-programs"] {
        assert_eq!(fares(&unset, row), "unanswered", "{row}");
        assert_eq!(fares(&of_red_hat, row), "unanswered", "{row}");
    }
    for (value, comes) in [("0", "fails"), ("1", "held")] {
        let says = format!("net.core.bpf_jit_harden={value}\n");
        let little = a_kernel("6.12.1", Some(yama), &says);
        assert_eq!(fares(&little, "translated-programs"), comes);
    }
    let note = answer(&unset).note.unwrap();
    for says in [
        "Nothing was found that sets",
        "`kernel.yama.ptrace_scope`",
        "`fs.protected_symlinks`",
        "kernels differ in what they take by themselves",
        "`/etc/sysctl.d`",
    ] {
        assert!(note.contains(says), "{note}");
    }
    for (says, comes) in [
        ("kernel.yama.ptrace_scope=0\n", "fails"),
        ("kernel.yama.ptrace_scope=1\n", "held"),
    ] {
        let little = a_kernel("6.12.1", Some(yama), says);
        assert_eq!(fares(&little, "other-programs"), comes);
    }
    unset.file(
        "/boot/cmdline.txt",
        0o644,
        "root=/dev/sda2 sysctl.kernel.yama.ptrace_scope=2\n",
    );
    assert_eq!(fares(&unset, "other-programs"), "held");
    // One of two is set: the other one nobody knows.
    let half = a_kernel("6.12.1", Some(yama), "fs.protected_hardlinks=1\n");
    assert_eq!(fares(&half, "links"), "unanswered");
    let note = answer(&half).note.unwrap();
    assert!(!note.contains("`fs.protected_hardlinks`"), "{note}");
}

/// Where the build or the release decides what a kernel takes by itself, that
/// is what counts; without it there is no answer, neither a good nor a bad one.
#[test]
fn a_value_the_build_decides_is_read_from_it() {
    let on = "CONFIG_MAGIC_SYSRQ=y\nCONFIG_SYN_COOKIES=y\nCONFIG_BPF_JIT=y\n\
              CONFIG_BPF_JIT_DEFAULT_ON=y\n";
    let fared = |version: &str, built: Option<&str>, row: &str| {
        let built = built.map(|built| format!("{on}{built}"));
        fares(&a_kernel(version, built.as_deref(), ""), row)
    };
    for (row, built, comes) in [
        ("addresses", "# CONFIG_COMPAT_BRK is not set\n", "held"),
        ("addresses", "CONFIG_COMPAT_BRK=y\n", "fails"),
        (
            "emergency-keys",
            "CONFIG_MAGIC_SYSRQ_DEFAULT_ENABLE=0x1b6\n",
            "held",
        ),
        (
            "emergency-keys",
            "CONFIG_MAGIC_SYSRQ_DEFAULT_ENABLE=0x1\n",
            "fails",
        ),
        ("floods", "", "held"),
    ] {
        assert_eq!(fared("6.12.1", Some(built), row), comes, "{row}: {built}");
        assert_eq!(fared("6.12.1", None, row), "unanswered", "{row}");
    }
    // The source was changed with 4.6, and some older kernels got that too.
    for (version, comes) in [
        ("4.4.302", "unanswered"),
        ("4.6.0", "held"),
        ("6.12.1", "held"),
    ] {
        assert_eq!(
            fared(version, None, "performance-counters"),
            comes,
            "{version}"
        );
    }
    // A hardened kernel takes more than the source says, and nobody has to say
    // so in a file; what it does not change is as with every other one.
    let row = "files-of-others";
    assert_eq!(fared("6.12.1", Some(""), row), "fails");
    assert_eq!(fared("6.12.1-hardened1-1", Some(""), row), "unanswered");
    assert_eq!(fared("6.12.1-hardened1-1", None, "redirects"), "fails");
    // Two kernels: one that does not say so leaves it open, a bad one decides.
    let two = a_kernel("6.12.1", Some("# CONFIG_COMPAT_BRK is not set\n"), "");
    let another = crate::facts::kernel::make("6.6.7");
    two.file("/boot/vmlinuz-6.6.7", 0o644, another);
    assert_eq!(fares(&two, "addresses"), "unanswered");
    let built = "# Linux/x86 6.6.7 Kernel\nCONFIG_X86_64=y\nCONFIG_COMPAT_BRK=y\n";
    two.file("/boot/config-6.6.7", 0o644, built);
    assert_eq!(fares(&two, "addresses"), "fails");
    let found = answer(&two).findings;
    let says = "by itself the kernel takes `1`, as `6.6.7` was built";
    assert!(found[0].why.contains(says), "{}", found[0].why);
}

/// A system that passes on packets is told no other way: for IPv4 the kernel
/// switches one of the two off then and wants both, for IPv6 it does not listen.
#[test]
fn a_router_is_not_told_to_send_its_packets_elsewhere() {
    let fared = |says: &str| fares(&a_kernel("6.12.1", None, says), "redirects");
    assert_eq!(fared(""), "fails");
    let both = "net.ipv4.ip_forward=1\nnet.ipv6.conf.all.forwarding=1\n";
    assert_eq!(fared(both), "held");
    assert_eq!(
        fared(&both.replace("ip_forward", "conf.all.forwarding")),
        "held"
    );
    assert_eq!(fared("net.ipv4.ip_forward=1\n"), "fails");
    assert_eq!(
        fared("net.ipv4.ip_forward=0\nnet.ipv6.conf.all.forwarding=1\n"),
        "fails"
    );
    let told = format!("{both}net.ipv4.conf.all.accept_redirects=1\n");
    assert_eq!(fared(&told), "fails");
}

/// The kernel takes the larger one of what is said for all networks and for
/// each.
#[test]
fn wrong_senders_are_kept_out_by_what_is_said_for_all_networks() {
    let fared = |says: &str| fares(&a_kernel("6.12.1", None, says), "wrong-senders");
    assert_eq!(fared(""), "fails");
    assert_eq!(fared("net.ipv4.conf.all.rp_filter=1\n"), "held");
    assert_eq!(fared("net.ipv4.conf.default.rp_filter=2\n"), "held");
    assert_eq!(fared("net.ipv4.conf.all.rp_filter=0\n"), "fails");
    // What standards take, and what that still lets through.
    let note = |says: &str| {
        let little = a_kernel("6.12.1", None, says);
        answer(&little).note.unwrap_or_default()
    };
    let still = "from inside on a packet from outside is still believed";
    for says in [
        "net.ipv4.conf.default.rp_filter=2\n",
        "net.ipv4.conf.default.rp_filter=1\nnet.ipv4.conf.all.rp_filter=2\n",
    ] {
        assert!(note(says).contains(still), "{says}: {}", note(says));
    }
    for says in ["net.ipv4.conf.all.rp_filter=1\n", ""] {
        assert!(!note(says).contains(still), "{says}: {}", note(says));
    }
}

/// What the start says last counts, and what it says of new networks is not said
/// of those that have a line of their own.
#[test]
fn what_is_still_believed_is_named_by_whom_it_is_so_for() {
    let note = |more: &str| {
        let little = with_kernel(OURS);
        let start = "/etc/init.d/rcS";
        let before = std::fs::read_to_string(little.path(start)).unwrap();
        little.file(start, 0o755, format!("{before}{more}"));
        answer(&little).note.unwrap_or_default()
    };
    let is_two = |key: &str| format!("`net.ipv4.conf.{key}.rp_filter` is `2`");
    assert!(note("").contains(&is_two("default")), "{}", note(""));
    let new_ones = "for one in all default; do\n\
                    echo 1 > /proc/sys/net/ipv4/conf/$one/rp_filter\ndone\n";
    let says = note(new_ones);
    assert!(says.contains(&is_two("*")), "{says}");
    assert!(!says.contains(&is_two("default")), "{says}");
    let each = "for one in /proc/sys/net/ipv4/conf/*/rp_filter; do echo 1 > $one; done\n";
    assert!(!note(each).contains("still believed"), "{}", note(each));
}

/// Some rows hold two settings, and not the same comes of each.
#[test]
fn each_of_two_settings_says_what_comes_of_it() {
    let says = |line: &str| {
        let little = with_kernel(&format!("{OURS}{line}"));
        assert_eq!(with(&little, RULE).len(), 1, "{line}");
        why(&little, RULE)
    };
    for (line, comes) in [
        (
            "net.ipv4.icmp_echo_ignore_broadcasts=0\n",
            "makes all machines that answer",
        ),
        (
            "net.ipv4.icmp_ignore_bogus_error_responses=0\n",
            "fill the log",
        ),
        (
            "net.ipv4.conf.all.route_localnet=1\n",
            "trust everything on 127.0.0.1",
        ),
        (
            "net.ipv4.conf.all.accept_local=1\n",
            "an address of its own as their sender",
        ),
    ] {
        assert!(says(line).contains(comes), "{line}: {}", says(line));
    }
}

/// Since 4.15 a kernel that is told `0` puts other numbers in the place of its
/// addresses. The real ones come out where anybody may measure the kernel, or
/// when the loader wants them.
#[test]
fn the_kernels_addresses_are_shown_by_old_kernels_and_to_whoever_may_measure_it() {
    let pointers = |little: &Little| fares(little, "kernel-pointers");
    let fared = |version: &str, says: &str| pointers(&a_kernel(version, None, says));
    let zero = "kernel.kptr_restrict=0\n";
    for says in ["", zero, "kernel.kptr_restrict=1\n"] {
        assert_eq!(fared("6.12.1", says), "held", "{says}");
        assert_eq!(fared("6.12.1-hardened", says), "held", "{says}");
    }
    assert_eq!(fared("4.14.9", ""), "fails");
    assert_eq!(fared("4.14.9", zero), "fails");
    assert_eq!(fared("4.14.9", "kernel.kptr_restrict=1\n"), "held");

    let measured = "kernel.perf_event_paranoid=1\n";
    assert_eq!(fared("6.12.1", measured), "fails");
    assert_eq!(fared("6.12.1", &format!("{zero}{measured}")), "fails");
    let hidden = format!("{measured}kernel.kptr_restrict=2\n");
    assert_eq!(fared("6.12.1", &hidden), "held");
    let found = answer(&a_kernel("6.12.1", None, measured)).findings;
    let found = found.iter().find(|one| one.what == "kernel.kptr_restrict");
    let why = &found.unwrap().why;
    for says in ["`kernel.perf_event_paranoid`", "`/proc/kallsyms`"] {
        assert!(why.contains(says), "{why}");
    }
    let nothing_to_measure = Some("# CONFIG_PERF_EVENTS is not set\n");
    assert_eq!(
        pointers(&a_kernel("6.12.1", nothing_to_measure, measured)),
        "held"
    );

    let little = a_kernel("6.12.1", None, "");
    let line = |says: &str| {
        little.file(
            "/boot/cmdline.txt",
            0o644,
            format!("root=/dev/sda2 {says}\n"),
        )
    };
    line("no_hash_pointers");
    assert_eq!(pointers(&little), "fails");
    line("no_hash_pointers sysctl.kernel.kptr_restrict=1");
    assert_eq!(pointers(&little), "held");

    // Which version it is nobody knows, and so not what it shows.
    let little = good();
    little
        .file("/boot/vmlinuz", 0o644, vec![1; 70 * 1024])
        .file("/etc/sysctl.d/90-ours.conf", 0o644, zero);
    assert_eq!(pointers(&little), "unanswered");
    let note = answer(&little).note.unwrap();
    assert!(
        note.contains("`kernel.kptr_restrict`") && note.contains("version"),
        "{note}"
    );
}

/// Something else on the disk can see to it that a bad value does no harm.
#[test]
fn a_value_of_something_the_kernel_does_not_have_does_no_harm() {
    let fared =
        |built: Option<&str>, says: &str, row: &str| fares(&a_kernel("6.12.1", built, says), row);
    // Nothing is translated, by how the kernel was built or by a file.
    let (can, does) = ("CONFIG_BPF_JIT=y\n", "CONFIG_BPF_JIT_DEFAULT_ON=y\n");
    let always = "CONFIG_BPF_JIT_ALWAYS_ON=y\n";
    let (on, off) = ("net.core.bpf_jit_enable=1\n", "net.core.bpf_jit_enable=0\n");
    let plain = "net.core.bpf_jit_harden=0\n";
    for (built, says, comes) in [
        ("", on, "not there"),
        (can, "", "held"),
        (can, on, "fails"),
        (&format!("{can}{does}"), "", "fails"),
        (&format!("{can}{does}"), off, "held"),
        (&format!("{can}{always}"), off, "fails"),
    ] {
        let says = format!("{plain}{says}");
        let fares = fared(Some(built), &says, "translated-programs");
        assert_eq!(fares, comes, "{built} {says}");
    }
    assert_eq!(fared(Some(can), "", "translated-programs"), "held");
    assert_eq!(fared(None, plain, "translated-programs"), "fails");
    let unsure = fared(None, &format!("{plain}{off}"), "translated-programs");
    assert_eq!(unsure, "unanswered");

    // No IPv6: what it would be told counts for nothing.
    let four = "net.ipv4.conf.*.accept_redirects=0\n";
    assert_eq!(fared(None, four, "redirects"), "fails");
    assert_eq!(fared(Some("CONFIG_IPV6=m\n"), four, "redirects"), "fails");
    assert_eq!(
        fared(Some("# CONFIG_IPV6 is not set\n"), four, "redirects"),
        "held"
    );
    let none = format!("{four}net.ipv6.conf.all.disable_ipv6=1\n");
    assert_eq!(fared(None, &none, "redirects"), "held");
    let little = a_kernel("6.12.1", None, four);
    little.file(
        "/boot/cmdline.txt",
        0o644,
        "root=/dev/sda2 ipv6.disable=1\n",
    );
    assert_eq!(fares(&little, "redirects"), "held");

    // Of a kernel beside it that does not say how it was built nobody knows.
    let little = a_kernel("6.12.1", Some(""), "");
    let image = crate::facts::kernel::make("6.12.2");
    little.file("/boot/vmlinuz-6.12.2", 0o644, image);
    assert_eq!(fares(&little, "translated-programs"), "unanswered");
}

/// With `1` only a part of a program's memory lies where it always does.
#[test]
fn what_follows_goes_by_the_value() {
    let told = |value: &str| {
        let says = format!("kernel.randomize_va_space={value}\n");
        let found = answer(&a_kernel("6.12.1", None, &says)).findings;
        let found = found
            .iter()
            .find(|one| one.row.as_deref() == Some("addresses"));
        found.unwrap().why.clone()
    };
    assert!(told("0").contains("where everything lies"), "{}", told("0"));
    assert!(!told("1").contains("everything"), "{}", told("1"));
}

#[test]
fn the_last_file_counts_and_a_name_before_a_pattern() {
    let set = |more: &str| {
        let little = with_kernel(&format!("{OURS}{more}"));
        with(&little, RULE)
    };
    assert_eq!(
        set("net.core.bpf_jit_harden = 0\n"),
        ["net.core.bpf_jit_harden"]
    );
    assert_eq!(
        set("net.ipv6.conf.default.accept_redirects=1\n"),
        ["net.ipv6.conf.default.accept_redirects"]
    );
    // For IPv6 the one for all networks changes none of them.
    assert_eq!(set("net.ipv6.conf.all.accept_redirects=1\n"), ["pass"]);
    // What a pattern says is so for each network that has no line of its own,
    // and one of the two is enough for the kernel.
    assert_eq!(
        set("net.ipv4.conf.*.accept_redirects=1\n"),
        ["net.ipv4.conf.*.accept_redirects"]
    );
    assert_eq!(set("kernel.sysrq=1\n"), ["kernel.sysrq"]);
    // What takes back what the kernel was built with.
    assert_eq!(
        set("kernel.dmesg_restrict = 0\nvm.mmap_min_addr=0\n"),
        ["kernel.dmesg_restrict", "vm.mmap_min_addr"]
    );
    assert_eq!(
        set("kernel.randomize_va_space=0\n"),
        ["kernel.randomize_va_space"]
    );
    let little = with_kernel(&format!("{OURS}kernel.sysrq=1\n"));
    assert!(why(&little, RULE).contains("`/etc/sysctl.d/90-ours.conf` sets it to `1`"));
    // The older file: this system's first program is not systemd.
    little.file("/etc/sysctl.conf", 0o644, "kernel.sysrq=0\n");
    assert_eq!(with(&little, RULE), ["pass"]);
}

#[test]
fn what_is_said_for_one_network_counts_for_that_one() {
    let set = |more: &str| {
        let little = with_kernel(&format!("{OURS}{more}"));
        with(&little, RULE)
    };
    for line in [
        "net.ipv4.conf.eth0.accept_redirects",
        "net.ipv6.conf.wl*.accept_redirects",
        "net.ipv4.conf.eth0.route_localnet",
        "net.ipv4.conf.default.route_localnet",
        "net.ipv4.conf.br-lan.accept_local",
    ] {
        assert_eq!(set(&format!("{line}=1\n")), [line]);
        assert_eq!(set(&format!("{line}=0\n")), ["pass"], "{line}");
    }
    // Of two patterns that mean the same network the last.
    let first = "net.ipv4.conf.eth*.accept_redirects=1\n";
    let last = "net.ipv4.conf.*.accept_redirects=0\n";
    assert_eq!(set(&format!("{first}{last}")), ["pass"]);
    let no_look_back = "net.ipv4.conf.eth0.rp_filter=0\n";
    assert_eq!(set(no_look_back), ["net.ipv4.conf.eth0.rp_filter"]);
    // The larger of the two counts.
    let of_all = format!("{no_look_back}net.ipv4.conf.all.rp_filter=2\n");
    assert_eq!(set(&of_all), ["pass"]);
    // Whoever passes on packets listens to none of these for IPv4, unless the
    // one for all networks says so too.
    let router = "net.ipv4.ip_forward=1\nnet.ipv4.conf.eth0.accept_redirects=1\n";
    assert_eq!(set(router), ["pass"]);
    // Here both have to say it.
    let way = "net.ipv4.conf.eth0.accept_source_route=1\n";
    assert_eq!(set(way), ["pass"]);
    assert_eq!(set("net.ipv4.conf.lo.rp_filter=0\n"), ["pass"]);
}

/// The table about how the kernel was built speaks of what the build decides;
/// where a file says otherwise at every start, that is what holds.
#[test]
fn a_setting_at_every_start_counts_before_the_build() {
    let little = with_kernel(OURS);
    let failing = |little: &Little, row: &str| {
        let rules = little.look(Some(&declared()));
        let found = &of(&rules, "kernel-settings").findings;
        found.iter().any(|one| one.what == row)
    };
    for (row, line) in [
        ("CONFIG_PANIC_ON_OOPS", "kernel.panic_on_oops=1"),
        ("CONFIG_PANIC_TIMEOUT", "kernel.panic=10"),
        ("CONFIG_SECURITY_DMESG_RESTRICT", "kernel.dmesg_restrict=1"),
        (
            "CONFIG_BPF_UNPRIV_DEFAULT_OFF",
            "kernel.unprivileged_bpf_disabled=1",
        ),
    ] {
        assert!(failing(&little, row), "{row}");
        let little = with_kernel(&format!("{OURS}{line}\n"));
        assert!(!failing(&little, row), "{row}");
    }
}

/// Told by its loader, before anything of the system runs: a file that says
/// something else comes later.
#[test]
fn what_the_loader_says_counts_where_no_file_does() {
    let little = with_kernel(
        "kernel.kptr_restrict=1\nnet.core.bpf_jit_harden=2\nnet.ipv4.conf.default.accept_redirects=0\n\
                              net.ipv6.conf.*.accept_redirects=0\nkernel.yama.ptrace_scope=1\n",
    );
    assert_eq!(with(&little, RULE), ["net.ipv4.conf.all.accept_redirects"]);
    let told = |words: &str| {
        little.file(
            "/boot/cmdline.txt",
            0o644,
            format!("root=/dev/sda2 {words}\n"),
        );
        with(&little, RULE)
    };
    assert_eq!(
        told("sysctl.net.ipv4.conf.all.accept_redirects=0"),
        ["pass"]
    );
    assert_eq!(
        told("sysctl.net/ipv4/conf/all/accept_redirects=0 norandmaps"),
        ["kernel.randomize_va_space"]
    );
    assert!(why(&little, RULE).contains("/boot/cmdline.txt"));
    assert_eq!(
        told("sysctl.net.ipv4.conf.all.accept_redirects=0 sysctl.kernel.sysrq=1"),
        ["pass"]
    );
    // With this one the kernel asks nobody any more.
    assert_eq!(
        told("sysctl.net.ipv4.conf.all.accept_redirects=0 sysrq_always_enabled"),
        ["kernel.sysrq"]
    );
}

/// The table about the build: a word on the line switches some of it on or off.
#[test]
fn a_word_on_the_line_counts_before_the_build() {
    let little = with_kernel(OURS);
    little.file("/boot/config-6.12.1", 0o644, "# Linux/x86 6.12.1 Kernel\nCONFIG_X86_64=y\n\
        CONFIG_MODULES=y\nCONFIG_SLAB_MERGE_DEFAULT=y\nCONFIG_CPU_MITIGATIONS=y\nCONFIG_RANDOMIZE_BASE=y\nCONFIG_LSM=\"yama\"\n\
        CONFIG_SECURITY_YAMA=y\nCONFIG_SECURITY_LANDLOCK=y\n");
    let why = |words: &str, row: &str| {
        little.file(
            "/boot/cmdline.txt",
            0o644,
            format!("root=/dev/sda2 {words}\n"),
        );
        let rules = little.look(Some(&declared()));
        let found = &of(&rules, "kernel-settings").findings;
        found
            .iter()
            .find(|one| one.what == row)
            .map(|one| one.why.clone())
    };
    // The row, words with which it does not hold, and with which it does.
    for (row, wrong, right) in [
        ("CONFIG_INIT_ON_FREE_DEFAULT_ON", "", "init_on_free=1"),
        (
            "CONFIG_INIT_ON_ALLOC_DEFAULT_ON",
            "init_on_alloc=1 init_on_alloc=0",
            "init_on_alloc=1",
        ),
        ("CONFIG_SLAB_MERGE_DEFAULT", "", "slab_nomerge"),
        (
            "CONFIG_CPU_MITIGATIONS",
            "mitigations=off",
            "mitigations=auto",
        ),
        ("CONFIG_RANDOMIZE_BASE", "nokaslr", ""),
        ("CONFIG_PANIC_TIMEOUT", "panic=0", "panic=10"),
        ("CONFIG_PANIC_ON_OOPS", "", "oops=panic"),
        ("CONFIG_MODULE_SIG_FORCE", "", "module.sig_enforce=1"),
        ("CONFIG_SECURITY_LANDLOCK", "", "lsm=landlock,yama"),
        ("CONFIG_SECURITY_YAMA", "lsm=landlock", ""),
    ] {
        assert!(why(wrong, row).is_some(), "{row}: {wrong}");
        assert_eq!(why(right, row), None, "{row}: {right}");
    }
    let says = why("quiet mitigations=off", "CONFIG_CPU_MITIGATIONS").unwrap();
    assert!(
        says.contains("`/boot/cmdline.txt` tells the kernel `mitigations=off`"),
        "{says}"
    );
    // A file that is read later says something else about the same, or about
    // something else.
    for (row, words, key) in [
        ("CONFIG_PANIC_ON_OOPS", "oops=panic", "panic_on_oops"),
        (
            "CONFIG_BUG_ON_DATA_CORRUPTION",
            "panic_on_warn=1",
            "panic_on_warn",
        ),
        ("CONFIG_PANIC_TIMEOUT", "panic=10", "panic"),
    ] {
        const LATER: &str = "/etc/sysctl.d/99-later.conf";
        assert_eq!(why(words, row), None, "{row}");
        little.file(LATER, 0o644, format!("kernel.{key} = 0\n"));
        let says = why(words, row).expect(row);
        let by = format!("`{LATER}`");
        assert!(
            says.contains(&by) && says.contains(&format!("`kernel.{key}` to `0`")),
            "{says}"
        );
        little.file(LATER, 0o644, format!("kernel.{key} = 1\n"));
        assert_eq!(why(words, row), None, "{row}");
        little.file(LATER, 0o644, "kernel.modules_disabled = 0\n");
        assert_eq!(why(words, row), None, "{row}");
    }
    assert_eq!(why("module.sig_enforce=1", "CONFIG_MODULE_SIG_FORCE"), None);
}

/// A command, a line of `tmpfiles.d`, a rule for a device and the profile of
/// `tuned` come after the files, and what they say counts as well.
#[test]
fn what_is_told_once_the_system_runs_counts_as_well() {
    const KEY: &str = "kernel.randomize_va_space";
    let told = |files: &[(&str, &str)]| {
        let little = with_kernel(OURS);
        for program in [
            "/usr/bin/systemd-tmpfiles",
            "/usr/sbin/udevd",
            "/usr/sbin/tuned",
        ] {
            little.file(program, 0o755, linked().bytes());
        }
        for (path, says) in files {
            let mode = if path.starts_with("/etc/init.d/") {
                0o755
            } else {
                0o644
            };
            little.file(path, mode, says);
        }
        little
    };
    let rc = |line: &str| format!("#!/bin/sh\nudevd --daemon\ntuned -d\n{line}\n");
    const RC: &str = "/etc/init.d/rcS";
    let lines = |line: &str| {
        let little = told(&[(RC, &rc(line))]);
        little.tools();
        little
    };
    for line in [
        "echo 0 > /proc/sys/kernel/randomize_va_space",
        "echo -n \"0\" >/proc/sys/kernel/randomize_va_space",
        "printf '0\\n' > /proc/sys/kernel/randomize_va_space",
        "sysctl -w kernel.randomize_va_space=0",
        "/sbin/sysctl -q -e kernel/randomize_va_space=0 >/dev/null",
        "sysctl -w \"kernel.randomize_va_space = 0\"",
    ] {
        let little = lines(line);
        assert_eq!(with(&little, RULE), [KEY], "{line}");
        let says = "`/etc/init.d/rcS` sets it to `0`";
        assert!(why(&little, RULE).contains(says), "{line}");
    }
    // A number below zero is no option.
    for says in ["echo -1", "echo -n -1", "printf -1"] {
        let little = lines(&format!("{says} > /proc/sys/kernel/perf_event_paranoid"));
        let found = why(&little, RULE);
        assert!(found.contains("sets it to `-1`"), "{says}: {found}");
    }
    // Every network: also the one that stands for all of them.
    let every =
        "for i in /proc/sys/net/ipv4/conf/*; do echo 1 > \"$i/accept_source_route\"; done\n\
                 echo 1 > /proc/sys/net/ipv4/conf/$DEVICE/accept_source_route";
    let found = with(&lines(every), RULE);
    assert!(
        found.contains(&"net.ipv4.conf.all.accept_source_route".to_string()),
        "{found:?}"
    );

    for (path, says) in [
        ("/etc/more.conf", "# more\nkernel.randomize_va_space = 0\n"),
        (
            "/etc/tmpfiles.d/x.conf",
            "w /proc/sys/kernel/randomize_va_space - - - - 0\n",
        ),
        (
            "/etc/udev/rules.d/9.rules",
            "ACTION==\"add\", SUBSYSTEM==\"net\", \\\n  SYSCTL{kernel/randomize_va_space}=\"0\"\n",
        ),
        (
            "/etc/tuned/profiles/ours/tuned.conf",
            "[main]\ninclude=other\n[x]\ntype=sysctl\nkernel.randomize_va_space=0\n",
        ),
        (
            "/usr/lib/tuned/base/tuned.conf",
            "[sysctl]\nkernel.randomize_va_space = 0\n",
        ),
    ] {
        let little = told(&[
            (RC, &rc("sysctl -p /etc/more.conf")),
            ("/etc/tuned/active_profile", "ours\n"),
            (
                "/etc/tuned/profiles/ours/tuned.conf",
                "[main]\ninclude=other base\n",
            ),
            (path, says),
        ]);
        assert_eq!(with(&little, RULE), [KEY], "{path}");
        assert!(
            why(&little, RULE).contains(&format!("`{path}` sets it to `0`")),
            "{path}"
        );
    }

    // The firewall has a list of its own, once it is switched on.
    for (enabled, wanted) in [("yes", KEY), ("no", "pass")] {
        let little = told(&[
            (RC, &rc("/lib/ufw/ufw-init start quiet")),
            ("/etc/ufw/ufw.conf", &format!("# x\nENABLED={enabled}\n")),
            (
                "/etc/default/ufw",
                "IPV6=yes\nIPT_SYSCTL=/etc/ufw/sysctl.conf\n",
            ),
            ("/etc/ufw/sysctl.conf", "kernel/randomize_va_space=0\n"),
        ]);
        assert_eq!(with(&little, RULE), [wanted]);
    }

    // The right thing said twice, something else, and nobody who reads it.
    for line in [
        "sysctl -w kernel.randomize_va_space=2",
        "echo 1 > /proc/sys/net/ipv4/ip_forward",
        "echo 0 > /tmp/proc/sys/kernel/randomize_va_space",
        "grep -q x /proc/sys/kernel/randomize_va_space",
        // Nobody gives this script anything, and the kernel takes no nothing.
        "sysctl -w kernel.randomize_va_space=$1",
        "echo $1 > /proc/sys/kernel/randomize_va_space",
        "sysctl -w kernel.randomize_va_space=$(cat /etc/not-there)",
    ] {
        assert_eq!(with(&lines(line), RULE), ["pass"], "{line}");
    }
    let nobody = with_kernel(OURS);
    nobody
        .file(
            "/etc/udev/rules.d/9.rules",
            0o644,
            "SYSCTL{kernel/randomize_va_space}=\"0\"\n",
        )
        .file(
            "/etc/tmpfiles.d/x.conf",
            0o644,
            "w /proc/sys/kernel/randomize_va_space - - - - 0\n",
        );
    assert_eq!(with(&nobody, RULE), ["pass"]);

    // What only the running system knows is no answer.
    for line in [
        "sysctl -w kernel.randomize_va_space=$(cat /run/level)",
        "sysctl -w \"kernel.randomize_va_space=$LEVEL\"",
        "cat /run/level > /proc/sys/kernel/randomize_va_space",
        "echo \"$(cat /run/level)\" > /proc/sys/kernel/randomize_va_space",
    ] {
        let little = lines(line);
        assert_eq!(with(&little, RULE), ["not_answered"], "{line}");
        let note = answer(&little).note.unwrap_or_default();
        let says = "sets `kernel.randomize_va_space` to is known only once it runs";
        assert!(note.contains(says), "{line}: {note}");
    }
}

/// Of a file whose name a script puts together those count that fit. Where nobody
/// can tell which one it is there is no answer.
#[test]
fn settings_in_a_file_whose_name_a_script_puts_together_count() {
    const KEY: &str = "kernel.randomize_va_space";
    let with_a_file = |script: &str, file: &str| {
        let little = with_kernel(OURS);
        little
            .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{script}\n"))
            .file(file, 0o644, format!("# ours\n{KEY} = 0\n"))
            .tools();
        little
    };
    const OF_THE_MACHINE: &str =
        "arch=\"$(uname -m)\"\nif [ -f \"/etc/sysctl-${arch}.conf\" ]; then\n\
                                  sysctl -q -p /etc/sysctl-${arch}.conf\nfi";
    for (script, file) in [
        (OF_THE_MACHINE, "/etc/sysctl-x86_64.conf"),
        ("sysctl -p /etc/ours/`/bin/uname -m`", "/etc/ours/x86_64"),
        (
            "sysctl -p /etc/ours-$(uname -r).conf",
            "/etc/ours-6.12.1.conf",
        ),
        (
            "for i in $(ls /etc/ours.d); do sysctl -p /etc/ours.d/$i; done",
            "/etc/ours.d/1",
        ),
        ("cd /etc/ours && sysctl -p ./x.conf", "/etc/ours/x.conf"),
        ("sysctl -qp/etc/ours.conf", "/etc/ours.conf"),
        (
            "sysctl -e -p /etc/other.conf /etc/ours.conf",
            "/etc/ours.conf",
        ),
        ("sysctl -p - < /etc/ours.conf", "/etc/ours.conf"),
        ("sysctl -p $ROOT/etc/ours.conf", "/etc/ours.conf"),
        ("cat /etc/ours.conf | sysctl -q -p -", "/etc/rc.d/more"),
        (
            "cat /etc/ours.d/*.conf | sysctl -q -p -",
            "/etc/ours.d/a.conf",
        ),
        (
            "cd /etc/ours.d; sed '/^#/d' [a-z]*.conf | sysctl -p -",
            "/etc/ours.d/a.conf",
        ),
        (
            "mkdir -p /etc/new.d; echo KEY=0 >/etc/new.d/b; cat /etc/new.d/* | sysctl -p -",
            "/etc/x",
        ),
        (
            "/usr/lib/systemd/systemd-sysctl /etc/ours.conf",
            "/etc/ours.conf",
        ),
    ] {
        let script = script.replace("KEY", KEY);
        let little = with_a_file(&script, file);
        little.file("/etc/ours.conf", 0o644, format!("{KEY} = 0\n"));
        assert_eq!(with(&little, RULE), [KEY], "{script}");
        assert!(why(&little, RULE).contains("sets it to `0`"), "{script}");
    }
    // The lines of a list on this disk are known.
    for script in [
        "while read -r line; do\n case $line in ''|'#'*) continue ;; esac\n sysctl -q -w \"$line\"\n\
         done < /etc/list",
        "grep = /etc/list | while read one; do sysctl -w $one; done",
        "for one in $(cat /etc/list); do sysctl -w \"$one\"; done",
        "sysctl -w $(cat /etc/list)",
    ] {
        let little = with_a_file(script, "/etc/x");
        little.file("/etc/list", 0o644, format!("{KEY}=0\n"));
        assert_eq!(with(&little, RULE), [KEY], "{script}");
        little.file("/etc/list", 0o644, format!("{KEY}=2\n"));
        assert_eq!(with(&little, RULE), ["pass"], "{script}");
    }
    let given = format!("sysctl -p - <<EOF\n{KEY}=0\nEOF");
    assert_eq!(with(&with_a_file(&given, "/etc/x"), RULE), [KEY]);

    // The one for another machine is not read.
    for file in ["/etc/sysctl-riscv64.conf", "/etc/sysctl-.conf"] {
        assert_eq!(with(&with_a_file(OF_THE_MACHINE, file), RULE), ["pass"]);
    }
    for script in [
        "sysctl -p $(find /etc -name '*.ours')",
        "sysctl -p /etc/$(cat /run/which)",
        "own-tool | while read line; do sysctl -w \"$line\"; done",
        "while IFS='=' read a b; do sysctl -w \"$a=$b\"; done < /etc/ours",
        "own-tool | sysctl -p -",
    ] {
        let little = with_a_file(script, "/etc/ours");
        assert_eq!(with(&little, RULE), ["not_answered"], "{script}");
        let note = answer(&little).note.unwrap_or_default();
        assert!(
            note.contains("tells the kernel something that is not known here: `sysctl -"),
            "{script}: {note}"
        );
    }
    // A question tells it nothing.
    for script in ["sysctl $(cat /etc/ours)", "sysctl -n \"$x\"", "sysctl -a"] {
        assert_eq!(with(&with_a_file(script, "/etc/ours"), RULE), ["pass"]);
    }
}

/// Who builds a system from nothing often starts it by one script that asks `ls`
/// what there is to start, by the number of a level that has a name. What stands
/// in such a script counts, and in one file the last line of a setting.
#[test]
fn what_is_started_by_the_list_of_a_directory_counts() {
    const KEY: &str = "kernel.randomize_va_space";
    let of = |list: &str, says: &str| {
        let little = with_kernel(OURS);
        let frame = format!(
            "#!/bin/sh\nbase=/etc/rc.d\nbefore=$PREVLEVEL\nfor i in {list}; do\n \
             [ \"$before\" != N ] && [ -f ${{base}}/before ] && continue\n \
             case $1 in 0|6) $i stop ;; *) $i start ;; esac\ndone\n"
        );
        let own = "#!/bin/sh\ncase \"$1\" in\nstart)\n sysctl -q -p\n \
                   sysctl -q -p /etc/sysctl-$(uname -m).conf ;;\nesac\n";
        little
            .file(
                "/etc/inittab",
                0o644,
                "si::sysinit:/etc/rc.d/init.d/rc sysinit\n",
            )
            .file("/etc/rc.d/init.d/rc", 0o755, frame)
            .file("/etc/rc.d/init.d/settings", 0o755, own)
            .link("/etc/rc.d/rcsysinit.d/S01settings", "../init.d/settings")
            .file("/etc/sysctl-x86_64.conf", 0o644, says)
            .tools();
        little
    };
    for list in [
        "$(ls -v ${base}/rc${1}.d/S* 2> /dev/null)",
        "`ls $base/rc$1.d/S[0-9]* | sort -n`",
        "$(ls -d $base/rc$1.d/*)",
        "$base/rc$1.d/S*",
    ] {
        for (says, wanted) in [
            (format!("{KEY} = 0\n"), KEY),
            (format!("{KEY} = 2\n"), "pass"),
            (format!("{KEY} = 0\n{KEY} = 2\n"), "pass"),
            (format!("{KEY} = 2\n{KEY} = 0\n"), KEY),
        ] {
            assert_eq!(with(&of(list, &says), RULE), [wanted], "{list}: {says}");
        }
    }
}

/// A file that a command reads says the same twice: its last line counts, and
/// whether the command is run each time makes no difference to that.
#[test]
fn of_two_lines_that_a_command_reads_the_last_one_counts() {
    const KEY: &str = "kernel.randomize_va_space";
    for script in [
        "sysctl -p /etc/ours.conf",
        "if [ -e /run/more ]; then sysctl -p /etc/ours.conf; fi",
        "[ -e /run/more ] || sysctl -q -p - < /etc/ours.conf",
    ] {
        for (first, last, wanted) in [(0, 2, "pass"), (2, 0, KEY)] {
            let little = with_kernel(OURS);
            let says = format!("{KEY} = {first}\n{KEY} = {last}\n");
            little
                .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{script}\n"))
                .file("/etc/ours.conf", 0o644, says)
                .tools();
            assert_eq!(with(&little, RULE), [wanted], "{script}: {first}, {last}");
        }
    }
}

/// However a script writes it there, and in which order.
#[test]
fn what_a_script_writes_among_the_settings_counts() {
    const KEY: &str = "kernel.randomize_va_space";
    const ITS: &str = "/proc/sys/kernel/randomize_va_space";
    let with_a_script = |script: &str| {
        let little = with_kernel(OURS);
        let script = script.replace("ITS", ITS).replace("KEY", KEY);
        little
            .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{script}\n"))
            .file("/sbin/sysctl", 0o755, linked().bytes())
            .tools();
        little
    };
    for script in [
        "echo 0 | tee ITS >/dev/null",
        "echo 0 | tee -a /tmp/x ITS",
        "cd /proc/sys/kernel; echo 0 > randomize_va_space",
        "cd /proc/sys && printf '%d\\n' 0 > kernel/randomize_va_space",
        "printf '%s\\n' 0 >ITS",
        "cat <<EOF >ITS\n0\nEOF",
        "for one in $(find /proc/sys/kernel -name randomize_va_space); do echo 0 >\"$one\"; done",
        "echo 0 | tee $(ls /proc/sys/*/randomize_va_space)",
        "echo 0 >/tmp/x; cp /tmp/x ITS",
        "echo 0 >>ITS",
        // The last one counts, where it is said each time.
        "sysctl -w KEY=2\nsync\nsysctl -w KEY=0",
        "sysctl -w KEY=0\nif [ -e /run/quiet ]; then sysctl -w KEY=2; fi",
        "sysctl -w KEY=0\n(sleep 9; rm /tmp/x) &",
        "calm() { sysctl -w KEY=0; }\ncalm",
    ] {
        let little = with_a_script(script);
        assert_eq!(with(&little, RULE), [KEY], "{script}");
        assert!(why(&little, RULE).contains("sets it to `0`"), "{script}");
    }
    for script in [
        "printf '%s\\n' 2 >ITS",
        "echo 2 | tee ITS",
        "sysctl -w KEY=0\nsync\nsysctl -w KEY=2",
        "echo 0 >ITS\nsync\nsysctl -w KEY=2",
        // Nobody calls it.
        "calm() { sysctl -w KEY=0; echo 0 >ITS; }\ntrue",
        "for one in /proc/sys/kernel/{randomize_va_space,x}; do echo 2 >$one; done",
        "echo sysctl -w KEY=0; logger sysctl KEY=0",
        "echo 0 | tee /tmp/randomize_va_space",
    ] {
        assert_eq!(with(&with_a_script(script), RULE), ["pass"], "{script}");
    }
    // What was there before is written back.
    for script in [
        "old=$(sysctl -n KEY)\nsysctl -w KEY=0\nsync\nsysctl -w KEY=$old",
        "for one in $(grep -l 2 -r /proc/sys/kernel); do echo 0 >$one; done",
        "find /proc/sys/kernel -name 'rand*' | while read -r one; do echo 0 >\"$one\"; done",
        "find /proc/sys/kernel -name 'rand*' -exec sh -c 'echo 0 >$1' _ {} \\;",
    ] {
        assert_eq!(
            with(&with_a_script(script), RULE),
            ["not_answered"],
            "{script}"
        );
    }
    let both = "for one in {all,default}; do sysctl -w net.ipv4.conf.$one.accept_redirects=1; done";
    let found = with(&with_a_script(both), RULE);
    for one in ["all", "default"] {
        assert!(found.contains(&format!("net.ipv4.conf.{one}.accept_redirects")));
    }
    let every = "for one in `find /proc/sys/net/ipv4/conf -name route_localnet`; do\n\
                 echo 1 >$one\ndone";
    let found = with(&with_a_script(every), RULE);
    assert!(
        found.contains(&"net.ipv4.conf.all.route_localnet".to_string()),
        "{found:?}"
    );
}

/// A rule for a device can start a command for it, and what is done before a
/// driver is loaded as well: at every start.
#[test]
fn what_a_device_has_started_tells_the_kernel_too() {
    const KEY: &str = "kernel.randomize_va_space";
    let little = with_kernel(OURS);
    for program in ["/usr/sbin/udevd", "/usr/sbin/sysctl"] {
        little.file(program, 0o755, linked().bytes());
    }
    little
        .file("/etc/init.d/rcS", 0o755, "#!/bin/sh\nudevd --daemon\n")
        .file("/etc/ours.conf", 0o644, format!("{KEY} = 0\n"));
    assert_eq!(with(&little, RULE), ["pass"]);
    little.file(
        "/etc/udev/rules.d/9.rules",
        0o644,
        "ACTION==\"add\", SUBSYSTEM==\"net\", RUN+=\"/usr/sbin/sysctl -q -p /etc/ours.conf\"\n",
    );
    assert_eq!(with(&little, RULE), [KEY]);
}

/// [`a_kernel`] with a program that the start script has run, and these files.
fn with_a_program(says: &str, line: &str, files: &[(&str, &str)]) -> Little {
    let little = a_kernel("6.12.1", None, says);
    let program = line.split(' ').next().unwrap_or_default();
    little.file(program, 0o755, linked().bytes()).file(
        "/etc/init.d/rcS",
        0o755,
        format!("#!/bin/sh\n{line}\n"),
    );
    for (path, says) in files {
        little.file(path, 0o644, says);
    }
    little
}

/// Docker, libvirt and systemd's own program have the kernel pass on packets
/// once they run. For IPv4 it then takes back what was said for all networks.
#[test]
fn a_program_can_make_a_router_of_the_system() {
    const FOUR: [&str; 2] = [
        "net.ipv4.conf.all.accept_redirects",
        "net.ipv4.conf.default.accept_redirects",
    ];
    const SIX: &str = "net.ipv6.conf.default.accept_redirects";
    let whats = |says: &str, line: &str, files: &[(&str, &str)]| -> Vec<String> {
        let found = answer(&with_a_program(says, line, files)).findings;
        let own = found
            .into_iter()
            .filter(|one| one.row.as_deref() == Some("redirects"));
        own.map(|one| one.what).collect()
    };
    let all = [FOUR[0], FOUR[1], SIX];
    const DOCKER: &str = "/usr/bin/dockerd -H fd://";
    const JSON: &str = "/etc/docker/daemon.json";
    assert_eq!(whats("", "/usr/bin/other", &[]), all);
    assert_eq!(whats("", DOCKER, &[]), [SIX]);
    // Also what a file says for IPv4: Docker comes after it.
    let told = "net.ipv4.conf.all.accept_redirects=1\n";
    assert_eq!(whats(told, DOCKER, &[]), [SIX]);
    assert_eq!(whats("", DOCKER, &[(JSON, "{\"ipv6\": true}")]), [""; 0]);
    // Where a file has it pass on packets already Docker changes nothing.
    let before = format!("net.ipv4.ip_forward=1\n{told}");
    assert_eq!(whats(&before, DOCKER, &[]), [FOUR[0], SIX]);
    for off in [
        "{\"ip-forward\": false}",
        "{\"firewall-backend\": \"nftables\"}",
        "{\"bridge\": \"none\"}",
    ] {
        assert_eq!(whats("", DOCKER, &[(JSON, off)]), all, "{off}");
    }
    for off in ["--ip-forward=false", "--bridge none"] {
        let line = format!("/usr/bin/dockerd {off}");
        assert_eq!(whats("", &line, &[]), all, "{off}");
    }

    const LIBVIRT: &str = "/usr/sbin/libvirtd -d";
    let network = |says: &str| {
        let text = format!("<network>\n{says}\n<ip address='192.0.2.1'>\n</ip>\n</network>\n");
        let path = "/etc/libvirt/qemu/networks/autostart/default.xml";
        whats("", LIBVIRT, &[(path, &text)])
    };
    assert_eq!(whats("", LIBVIRT, &[]), all);
    assert_eq!(network("<forward mode='nat'/>"), [SIX]);
    assert_eq!(network("<forward/>"), [SIX]);
    assert_eq!(network("<forward/><ip family='ipv6'/>"), [""; 0]);
    for inside in [
        "",
        "<forward mode='bridge'/>",
        "<!-- <forward mode='nat'/> -->",
    ] {
        assert_eq!(network(inside), all, "{inside}");
    }

    // Until its release 255 a line for one network was for all of them.
    const NETWORKD: &str = "/usr/lib/systemd/systemd-networkd";
    let of = |release: &str, path: &str, says: &str| {
        let library = format!("/usr/lib/systemd/libsystemd-shared-{release}.so");
        let little = with_a_program("", NETWORKD, &[(&library, ""), (path, says)]);
        fares(&little, "redirects")
    };
    let (conf, ours) = (
        "/etc/systemd/networkd.conf",
        "/etc/systemd/network/a.network",
    );
    let both = "[Network]\nIPv4Forwarding=yes\nIPv6Forwarding=yes\n";
    assert_eq!(of("257", conf, both), "held");
    assert_eq!(of("257", ours, "[Network]\nIPMasquerade=both\n"), "fails");
    assert_eq!(
        of("252-46.el9", ours, "[Network]\nIPForward=yes\n"),
        "unanswered"
    );
    assert_eq!(of("252", ours, "[Network]\nIPForward=ipv4\n"), "fails");
    // What comes with it is for containers.
    let its_own = "/usr/lib/systemd/network/80-container-ve.network";
    assert_eq!(
        of("252", its_own, "[Network]\nIPMasquerade=both\n"),
        "fails"
    );
}

/// Since its release 256 systemd's program reads such messages itself.
#[test]
fn what_the_kernel_does_not_listen_to_a_program_can() {
    let says = "net.ipv4.conf.all.accept_redirects=0\nnet.ipv4.conf.default.accept_redirects=0\n\
                net.ipv6.conf.default.accept_redirects=0\n";
    const NETWORKD: &str = "/usr/lib/systemd/systemd-networkd";
    let system = |release: &str, files: &[(&str, &str)]| {
        let library = format!("/usr/lib/systemd/libsystemd-shared-{release}.so");
        let mut all = vec![(&library[..], "")];
        all.extend(files);
        with_a_program(says, NETWORKD, &all)
    };
    let (one, more) = (
        "/etc/systemd/network/a.network",
        "/etc/systemd/network/b.network",
    );
    let no = "[IPv6AcceptRA]\nUseRedirect=no\n";
    let part = "/etc/systemd/network/b.network.d/x.conf";
    for (release, files, comes) in [
        ("255", &[(one, "")][..], "held"),
        ("257", &[], "unanswered"),
        ("257", &[(one, "[Match]\nName=e*\n")], "unanswered"),
        ("257", &[(one, no)], "held"),
        ("257", &[(one, no), (more, "")], "unanswered"),
        ("257", &[(one, no), (more, ""), (part, no)], "held"),
        ("257", &[(one, "[Network]\nIPv6AcceptRA=false\n")], "held"),
    ] {
        let little = system(release, files);
        assert_eq!(fares(&little, "redirects"), comes, "{release} {files:?}");
    }
    let note = answer(&system("257", &[])).note.unwrap();
    assert!(note.contains("says `UseRedirect=no`"), "{note}");
    let little = a_kernel("6.12.1", None, says);
    assert_eq!(fares(&little, "redirects"), "held");
}

/// The kernel wants both for such a packet, the one for all networks and that of
/// the network it comes from.
#[test]
fn a_way_that_no_single_network_takes_is_not_taken() {
    let fared = |more: &str| {
        let says = format!("net.ipv4.conf.all.accept_source_route=1\n{more}");
        fares(&a_kernel("6.12.1", None, &says), "ways-of-the-sender")
    };
    let (default, every) = (
        "net.ipv4.conf.default.accept_source_route",
        "net.ipv4.conf.*.accept_source_route",
    );
    for (more, comes) in [
        (String::new(), "fails"),
        (format!("{default}=0\n"), "held"),
        (format!("{default}=1\n"), "fails"),
        (format!("{every}=0\n"), "held"),
        (format!("{default}=1\n{every}=0\n"), "held"),
        (format!("{default}=0\n{every}=1\n"), "fails"),
        (
            format!("{every}=0\nnet.ipv4.conf.eth0.accept_source_route=1\n"),
            "fails",
        ),
    ] {
        assert_eq!(fared(&more), comes, "{more}");
    }
}

/// A firewall can drop such packets as well, and so can systemd's program for
/// one network.
#[test]
fn something_else_can_look_at_who_sent_a_packet() {
    const NETWORKD: &str = "/usr/lib/systemd/systemd-networkd";
    for (path, says, comes) in [
        (
            "/etc/nftables.conf",
            "chain x {\n\tfib saddr . iif oif missing drop\n}\n",
            "unanswered",
        ),
        (
            "/etc/iptables/rules.v4",
            "-A PREROUTING -m rpfilter --invert -j DROP\n",
            "unanswered",
        ),
        (
            "/etc/systemd/network/a.network",
            "[Network]\nIPv4ReversePathFilter=strict\n",
            "unanswered",
        ),
        ("/etc/nftables.conf", "# fib saddr . iif oif\n", "fails"),
        (
            "/etc/systemd/network/a.network",
            "[Network]\nIPv4ReversePathFilter=no\n",
            "fails",
        ),
    ] {
        let little = with_a_program("", NETWORKD, &[(path, says)]);
        assert_eq!(fares(&little, "wrong-senders"), comes, "{path}: {says}");
        // What is right by the kernel needs none of them.
        let little = with_a_program("net.ipv4.conf.all.rp_filter=1\n", NETWORKD, &[(path, says)]);
        assert_eq!(fares(&little, "wrong-senders"), "held", "{path}: {says}");
    }
}

/// The source has had this since 4.19, and some older kernels got it as well:
/// only the list of its names says which of them has it.
#[test]
fn an_older_kernel_may_not_have_what_a_file_sets() {
    const ROW: &str = "files-of-others";
    let right = "fs.protected_regular=2\nfs.protected_fifos=1\n";
    assert_eq!(fares(&a_kernel("4.19.0", None, right), ROW), "held");
    let little = a_kernel("4.14.9", None, right);
    assert_eq!(fares(&little, ROW), "unanswered");
    let note = answer(&little).note.unwrap();
    assert!(
        note.contains("Whether `4.14.9` has `fs.protected_regular` is not known"),
        "{note}"
    );
    let map = |names: &str| {
        let text = format!("ffffffff81000000 D sysctl_protected_symlinks\n{names}");
        little.file("/boot/System.map-4.14.9", 0o600, text);
        fares(&little, ROW)
    };
    let both = "f D sysctl_protected_fifos\nf D sysctl_protected_regular\n";
    assert_eq!(map(both), "held");
    assert_eq!(map(""), "fails");
    let of = |little: &Little| {
        let found = answer(little).findings;
        let found = found
            .into_iter()
            .find(|one| one.row.as_deref() == Some(ROW));
        found.unwrap().why
    };
    assert!(
        of(&little).starts_with("`4.14.9` does not have this setting. Whoever puts a file"),
        "{}",
        of(&little)
    );
    let why = of(&a_kernel("4.14.9", None, ""));
    let says = "`4.14.9` takes `0` by itself, or does not have it at all. ";
    assert!(why.contains(says), "{why}");
    assert!(of(&a_kernel("6.12.1", None, "")).contains("by itself the kernel takes `0`"));
    // One of two is that old: nobody knows which of them is started.
    let two = a_kernel("6.12.1", None, right);
    two.file(
        "/boot/vmlinuz-4.14.9",
        0o644,
        crate::facts::kernel::make("4.14.9"),
    );
    assert_eq!(fares(&two, ROW), "unanswered");
}

/// Of the two kinds of links each says what comes of it: a second name is
/// always on the same file system, and `/tmp` is often one of its own.
#[test]
fn a_second_name_for_a_file_need_not_be_in_the_same_place() {
    let why = |key: &str| {
        let says = "fs.protected_symlinks=1\nfs.protected_hardlinks=1\n";
        let says = says.replace(&format!("{key}=1"), &format!("{key}=0"));
        let found = answer(&a_kernel("6.12.1", None, &says)).findings;
        let found = found.into_iter().find(|one| one.what == key);
        found.unwrap().why
    };
    let second = why("fs.protected_hardlinks");
    assert!(
        second.contains("a second name for a file") && !second.contains("/tmp"),
        "{second}"
    );
    let first = why("fs.protected_symlinks");
    assert!(first.contains("`/tmp`"), "{first}");
}

/// The value alone leaves no copy anywhere: something has to keep it.
#[test]
fn a_copy_of_the_memory_that_nobody_keeps_is_read_by_nobody() {
    const ROW: &str = "memory-dumps";
    let fared = |built: Option<&str>, more: &str, storage: &str| {
        let says = format!("fs.suid_dumpable=1\n{more}");
        let little = a_kernel("6.12.1", built, &says);
        little.file("/etc/systemd/coredump.conf", 0o644, storage);
        fares(&little, ROW)
    };
    let to = |program: &str| format!("kernel.core_pattern=|{program}\n");
    assert_eq!(fared(None, "", ""), "fails");
    assert_eq!(fared(None, "kernel.core_pattern=/var/core\n", ""), "fails");
    assert_eq!(fared(None, &to("/bin/false"), ""), "held");
    assert_eq!(fared(None, &to("/usr/bin/true %p"), ""), "held");
    let systemds = to("/usr/lib/systemd/systemd-coredump %P %u");
    assert_eq!(fared(None, &systemds, ""), "fails");
    assert_eq!(
        fared(None, &systemds, "[Coredump]\n#Storage=none\n"),
        "fails"
    );
    assert_eq!(fared(None, &systemds, "[Coredump]\nStorage=none\n"), "held");
    let built = Some("# CONFIG_COREDUMP is not set\n");
    assert_eq!(fared(built, "", ""), "held");
}

/// `icmp_timestamp()` never asks whether questions for an echo are answered.
#[test]
fn a_question_for_the_time_is_answered_whatever_is_said_of_echoes() {
    let says = "net.ipv4.icmp_echo_ignore_broadcasts=0\nnet.ipv4.icmp_echo_ignore_all=1\n";
    let little = a_kernel("6.12.1", None, says);
    assert_eq!(fares(&little, "questions-to-all"), "fails");
}

/// Once this one is 1 the kernel lets nobody take it back.
#[test]
fn what_nothing_takes_back_stays() {
    const KEY: &str = "kernel.unprivileged_bpf_disabled";
    const ROW: &str = "programs-for-the-kernel";
    let (on, off) = (format!("{KEY}=1\n"), format!("{KEY}=0\n"));
    let fared = |says: &str| fares(&a_kernel("6.12.1", None, says), ROW);
    assert_eq!(fared(&off), "fails");
    assert_eq!(fared(&format!("{off}{on}")), "held");
    // Some write line by line, and others only the last about a key.
    assert_eq!(fared(&format!("{on}{off}")), "unanswered");
    assert_eq!(fared(&format!("{on}{KEY}=2\n")), "held");
    assert_eq!(fared(&format!("{KEY}=2\n{off}")), "fails");
    // A command comes after the files.
    let line = format!("/sbin/sysctl -w {KEY}=0");
    assert_eq!(fares(&with_a_program(&on, &line, &[]), ROW), "held");
    assert_eq!(fares(&with_a_program("", &line, &[]), ROW), "fails");
}
