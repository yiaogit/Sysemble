//! Systems for the tests of the questions: one with each of the first programs
//! that are known, and all that the tables of the exam want to find there.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::answer::{noticed, Of, RealPaths, Written};
use super::ground::Ground;
use super::soil::Soil;
use super::tests::named;
use super::{drawn, gaps, programs, starts, ways, Examiner, Plan, Questions};
use crate::elf::make::Make;
use crate::elf::X86_64;
use crate::facts::Facts;
use crate::little::Little;
use crate::look::{Look, PartitionId};
use crate::report::Partition;
use crate::rules::tests::ways::{systemd, with_first};
use crate::rules::tests::{good, library, linked, of, server};
use crate::system::SystemDeclaration;
use crate::text::shown;

const INITTAB: &str = "/etc/inittab";

/// Everything that a row of the tables may need, where nothing but a path will
/// do.
fn with_all_paths(little: &Little) {
    let needs = starts::needs()
        .chain(ways::needs())
        .chain(programs::needs());
    let needs = needs.filter(|need| need.iter().all(|one| one.starts_with('/')));
    for path in needs.flat_map(|need| *need) {
        let last = path.rsplit('/').next().unwrap_or_default();
        let is_file = path.contains("/sbin/")
            || path.contains("/bin/")
            || last.starts_with("systemd-")
            || path.contains("/lib/systemd/") && last != "system"
            || last.ends_with(".conf")
            || last.ends_with(".config")
            || [
                "crontab",
                "anacrontab",
                "interfaces",
                "auto.master",
                "sshd_config",
                "sshd",
                "aliases",
                "environment",
                "profile",
                "rcS",
                "rc.common",
                "ufw",
            ]
            .contains(&last)
            || [INITTAB, "/etc/preinit", "/etc/runit/1"].contains(path);
        // Those of the others would make another system of this one.
        let there = std::fs::symlink_metadata(little.path(path)).is_ok();
        if there || last == "dropbear" || [INITTAB, "/etc/runit/1"].contains(path) {
            continue;
        }
        match is_file {
            true if last.ends_with(".target") || last.ends_with(".service") => {
                little.file(path, 0o644, "[Unit]\n");
            }
            true if *path == "/etc/profile" => {
                little.file(
                    path,
                    0o644,
                    "for one in /etc/profile.d/*.sh; do . \"$one\"; done\n",
                );
            }
            true if path.starts_with("/etc") => {
                little.file(path, 0o644, "# what is there\n");
            }
            true => {
                little.file(path, 0o755, linked().bytes());
            }
            false => {
                little.dir(path, 0o755);
            }
        }
    }
}

pub(super) fn another(first: &str) -> Little {
    let little = with_first(first);
    with_all_paths(&little);
    little
}

fn on_systemd(ssh: &str) -> Little {
    let little = systemd();
    if ssh != "ssh" {
        let unit = format!("/usr/lib/systemd/system/{ssh}.service");
        let wanted = "/etc/systemd/system/multi-user.target.wants";
        little
            .remove("/usr/lib/systemd/system/ssh.service")
            .remove(&format!("{wanted}/ssh.service"))
            .file(&unit, 0o644, "[Service]\nExecStart=/usr/sbin/sshd -D\n")
            .link(&format!("{wanted}/{ssh}.service"), &unit);
    }
    for table in ["cryptsetup", "veritysetup", "integritysetup"] {
        let path = format!("/usr/lib/systemd/system-generators/systemd-{table}-generator");
        little.file(&path, 0o755, linked().bytes());
    }
    little.file("/usr/bin/dracut", 0o755, "#!/bin/bash\n");
    little
        .file("/usr/sbin/sshd", 0o755, server("9.9p1"))
        .file(
            "/etc/ssh/sshd_config",
            0o600,
            "PasswordAuthentication no\nPermitRootLogin no\nClientAliveInterval 60\n\
             LoginGraceTime 30\nMaxStartups 10:30:60\n\
             Include /etc/ssh/sshd_config.d/*.conf\n\
             Include /etc/crypto-policies/back-ends/opensshserver.config\n",
        )
        .link("/etc/sysctl.d/99-sysctl.conf", "../sysctl.conf")
        .file("/usr/bin/bash", 0o755, linked().bytes())
        .file("/usr/bin/env", 0o755, linked().bytes())
        .file("/usr/bin/find", 0o755, linked().bytes())
        .file("/usr/bin/perl", 0o755, linked().bytes())
        .file("/usr/bin/su", 0o4755, linked().bytes())
        .dir("/usr/local/lib", 0o755)
        .file("/etc/ld.so.conf", 0o644, "/usr/local/lib\n")
        .link("/etc/modules-load.d/modules.conf", "../modules")
        .file("/etc/modules", 0o644, "# what every start loads\n")
        .file(
            "/etc/sysctl.d/50.conf",
            0o644,
            "net.ipv4.conf.*.rp_filter = 2\nnet.ipv4.conf.*.accept_redirects = 0\n\
             fs.protected_fifos = 1\nfs.protected_symlinks = 1\nkernel.sysrq = 16\n",
        )
        .file(
            "/usr/lib/systemd/system/modprobe@.service",
            0o644,
            "[Service]\nExecStart=-/sbin/modprobe -abq %i\n",
        )
        .file(
            "/usr/lib/systemd/system/tmp.mount",
            0o644,
            "[Mount]\nWhat=tmpfs\nWhere=/tmp\nType=tmpfs\nOptions=nosuid,nodev,noexec\n",
        )
        .file(
            "/usr/lib/systemd/system/systemd-sysctl.service",
            0o644,
            "[Service]\nExecStart=/usr/lib/systemd/systemd-sysctl\nImportCredential=sysctl.*\n",
        )
        .file(
            "/usr/lib/systemd/system/apt-daily.service",
            0o644,
            "[Service]\nExecStart=/usr/bin/apt-get update\n",
        )
        .file(
            "/etc/apt/apt.conf.d/20auto-upgrades",
            0o644,
            "APT::Periodic::Update-Package-Lists \"1\";\n\
             APT::Periodic::Unattended-Upgrade \"1\";\n",
        )
        .file("/usr/bin/unattended-upgrade", 0o755, linked().bytes())
        .file(
            "/usr/lib/systemd/system/apt-daily.timer",
            0o644,
            "[Timer]\n",
        )
        .link(
            "/etc/systemd/system/timers.target.wants/apt-daily.timer",
            "/usr/lib/systemd/system/apt-daily.timer",
        );
    for (service, program) in [
        ("ufw", "/usr/lib/ufw/ufw-init"),
        ("tuned", "/usr/sbin/tuned"),
        ("xinetd", "/usr/sbin/xinetd"),
    ] {
        let unit = format!("/usr/lib/systemd/system/{service}.service");
        let wanted = format!("/etc/systemd/system/multi-user.target.wants/{service}.service");
        little
            .file(program, 0o755, linked().bytes())
            .file(
                &unit,
                0o644,
                format!("[Service]\nExecStart={program} start\n"),
            )
            .link(&wanted, &unit);
    }
    with_all_paths(&little);
    let config = super::protected("6.12.1", crate::elf::X86_64, false);
    little
        .file(
            "/boot/grub/grub.cfg",
            0o644,
            "search --no-floppy --fs-uuid --set=root 9b1e6d2c-0c5e-4c62-9c1e-2f0a7b1d3c55\n\
             linux /vmlinuz root=/dev/vda1 ro\n",
        )
        .file(
            "/boot/vmlinuz-6.12.1",
            0o644,
            crate::facts::kernel::make("6.12.1"),
        )
        .file("/boot/config-6.12.1", 0o644, config);
    little
}

/// One for each of the first programs, with everything started there that starts
/// others.
pub(super) fn systems() -> Vec<(&'static str, Little)> {
    let inittab = "::sysinit:/etc/init.d/rcS\n::sysinit:/sbin/mdev -s\n\
         ::wait:/sbin/openrc default\n::respawn:/usr/sbin/crond\n";
    let busybox = another("busybox");
    busybox
        .file(INITTAB, 0o644, inittab)
        .file("/etc/init.d/rcS", 0o755, "#!/bin/sh\ntrue\n")
        .file("/sbin/openrc", 0o755, linked().bytes())
        .link("/sbin/mdev", "/bin/busybox")
        .link("/usr/sbin/crond", "/bin/busybox");
    let sysv = another("sysvinit");
    sysv.dir("/boot/firmware", 0o755)
        .file(
            INITTAB,
            0o644,
            "id:3:initdefault:\nl3:3:wait:/etc/init.d/rc 3\nSV:3:respawn:/command/svscanboot\n",
        )
        .file("/etc/init.d/rc", 0o755, "#!/bin/sh\ntrue\n")
        .file("/etc/init.d/cron", 0o755, "#!/bin/sh\n/usr/sbin/cron\n")
        .file("/usr/sbin/cron", 0o755, linked().bytes())
        .link("/etc/rc3.d/S20cron", "../init.d/cron");
    let open_rc = another("openrc-init");
    open_rc
        .file("/etc/init.d/local", 0o755, "#!/sbin/openrc-run\n")
        .link("/etc/runlevels/default/local", "/etc/init.d/local");
    let runit = another("runit-init");
    runit
        .file("/etc/runit/1", 0o755, "#!/bin/sh\ntrue\n")
        .file(
            "/etc/runit/2",
            0o755,
            "#!/bin/sh\nexec runsvdir -P /etc/service\n",
        )
        .file("/etc/service/a/run", 0o755, "#!/bin/sh\ntrue\n");
    let s6 = another("s6-svscan");
    s6.file("/etc/services.d/a/run", 0o755, "#!/bin/sh\ntrue\n");
    let dinit = another("dinit");
    dinit.file("/etc/dinit.d/boot", 0o644, "type = internal\n");
    let finit = another("finit");
    finit.file("/etc/finit.conf", 0o644, "run [S] /bin/true\n");
    let script = another("busybox");
    script
        .remove("/sbin/init")
        .file("/sbin/init", 0o755, "#!/bin/sh\nmount -a\nexec /bin/sh\n");
    let procd = another("procd");
    procd.file(INITTAB, 0o644, "::sysinit:/etc/init.d/rcS S boot\n");
    let own = [&linked().bytes()[..], b"\0/etc/inittab\0"].concat();
    procd
        .file("/usr/sbin/procd", 0o755, own)
        // It has the other server.
        .remove("/usr/sbin/sshd")
        .remove("/etc/ssh")
        .file("/usr/sbin/dropbear", 0o755, linked().bytes())
        .file(
            "/etc/config/dropbear",
            0o600,
            "config dropbear\n\toption PasswordAuth 'off'\n\toption RootPasswordAuth 'off'\n",
        );
    vec![
        ("systemd", on_systemd("ssh")),
        ("systemd, as Red Hat has it", on_systemd("sshd")),
        ("busybox", busybox),
        ("System V", sysv),
        ("OpenRC", open_rc),
        ("runit", runit),
        ("s6", s6),
        ("dinit", dinit),
        ("finit", finit),
        ("upstart", another("upstart")),
        ("a script", script),
        ("procd", procd),
    ]
}

/// One whose inittab names a script of its own, and that mounts something by itself.
pub(super) fn with_a_script_of_its_own() -> Little {
    let little = another("busybox");
    little
        .file(INITTAB, 0o644, "::sysinit:/usr/lib/box/begin\n")
        .file(
            "/usr/lib/box/begin",
            0o755,
            "#!/bin/sh\nmount -t tmpfs -o nosuid,nodev,noexec tmpfs /tmp\n",
        );
    little
}

/// The disk they are on.
fn disk() -> (Vec<Partition>, Vec<PartitionId>) {
    let partition = Partition {
        number: 1,
        bytes: 1 << 30,
        filesystem: Some("ext4".to_string()),
        label: None,
        mounted_at: Some("/".to_string()),
    };
    let its = PartitionId {
        number: 1,
        uuid: Some("9b1e6d2c-0c5e-4c62-9c1e-2f0a7b1d3c55".to_string()),
        label: None,
        partuuid: Some("5a1c0f3e-01".to_string()),
        partlabel: None,
    };
    (vec![partition], vec![its])
}

/// How it is looked at, with the disk it is on.
fn seen_on_its_disk<T>(
    little: &Little,
    system: Option<&SystemDeclaration>,
    look: impl FnOnce(&Look) -> T,
) -> T {
    let (root, (partitions, partition_ids)) = (little.path("/"), disk());
    look(&Look {
        root: &root,
        system,
        partitions: &partitions,
        partition_ids: &partition_ids,
        beside: &[],
    })
}

/// What this rule is asked here.
pub(super) fn asked(
    little: &Little,
    system: Option<&SystemDeclaration>,
    rule: &'static str,
) -> Questions {
    // With what no rule notices yet.
    little.tree.given.everywhere.store(1, Ordering::Relaxed);
    let ground = Ground::of(&little.tree).unwrap();
    let drawn = drawn(&ground, &named("0"));
    let none = Of::default();
    seen_on_its_disk(little, system, |look| {
        Examiner::of(&little.tree, look, &ground, &drawn, &none).ask(rule)
    })
}

/// The kinds of defects it is asked about.
pub(super) fn kinds_of(
    little: &Little,
    system: Option<&SystemDeclaration>,
    rule: &'static str,
) -> BTreeSet<&'static str> {
    let asked = asked(little, system, rule);
    let all = asked.together().chain(&asked.alone).flatten();
    all.flat_map(|plan| [plan.shape, plan.place]).collect()
}

/// The same with where it is put, as far as it is a file of its own.
pub(super) fn kinds_and_paths(
    little: &Little,
    system: Option<&SystemDeclaration>,
    rule: &'static str,
) -> (BTreeSet<&'static str>, BTreeSet<String>) {
    let asked = asked(little, system, rule);
    let all: Vec<&Arc<Plan>> = asked.together().chain(&asked.alone).flatten().collect();
    let kinds = all.iter().flat_map(|plan| [plan.shape, plan.place]);
    let path = |plan: &&Arc<Plan>| {
        let path = plan.path.as_deref().map(shown);
        path.unwrap_or_else(|| plan.what.clone())
    };
    (kinds.collect(), all.iter().map(path).collect())
}

/// A small system whose programs are linked with musl.
pub(super) fn with_musl() -> Little {
    const LOADER: &str = "/lib/ld-musl-x86_64.so.1";
    const LIBRARY: &str = "libc.musl-x86_64.so.1";
    let its = Make {
        interpreter: Some(LOADER.to_string()),
        needed: vec![LIBRARY.to_string()],
        ..Make::program(X86_64)
    };
    let little = good();
    little
        .remove("/lib/ld-linux-x86-64.so.2")
        .remove("/lib/libc.so.6")
        .file(LOADER, 0o755, library(LIBRARY).bytes())
        .link(&format!("/lib/{LIBRARY}"), LOADER)
        .file("/bin/busybox", 0o755, its.bytes())
        .file("/usr/bin/tool", 0o755, its.bytes());
    little
}

/// One whose settings of the loader name the directory for libraries of the
/// machine's own.
pub(super) fn with_local_libraries() -> Little {
    let little = on_systemd("ssh");
    little
        .file(
            "/etc/ld.so.conf",
            0o644,
            "include /etc/ld.so.conf.d/*.conf\n",
        )
        .file("/etc/ld.so.conf.d/libc.conf", 0o644, "/usr/local/lib\n");
    little
}

/// Everything this rule is asked here, by its kinds, and what of it is not
/// noticed, neither among the others nor alone. What stands among the gaps has
/// to be missed.
pub(super) fn not_noticed(
    little: &Little,
    system: Option<&SystemDeclaration>,
    rule: &'static str,
) -> (BTreeSet<&'static str>, Vec<String>) {
    let its = |little: &Little| {
        let rules = seen_on_its_disk(little, system, |look| {
            crate::rules::all(&Facts::gather(&little.tree, look))
        });
        let result = of(&rules, rule);
        let what = result.findings.iter().map(|one| &one.what[..]);
        let what: Vec<&str> = what.take(5).collect();
        let note = result.note.as_deref().unwrap_or_default();
        let says = format!("{:?}: {}; {note}", result.outcome, what.join(", "));
        (Written::of(result).unwrap(), says)
    };
    let (before, _) = its(little);
    let asked = asked(little, system, rule);
    let first = |copy: &[super::Choice]| -> Vec<Arc<Plan>> {
        let known = |plan: &Arc<Plan>| before.names(&plan.what, plan.row);
        let first = copy.iter().filter_map(|choice| choice.first().cloned());
        first.filter(|plan| !known(plan)).collect()
    };
    let missed = |plans: Vec<Arc<Plan>>| -> (Vec<Arc<Plan>>, String) {
        let copy = little.copy();
        let soil = Soil::of(&copy.tree);
        for plan in &plans {
            let done = (plan.put)(&soil);
            let (shape, place, what) = (plan.shape, plan.place, &plan.what);
            done.unwrap_or_else(|why| panic!("{rule}: {shape}, {place}: {what}: {why}"));
        }
        let all: Vec<&Plan> = plans.iter().map(|plan| &**plan).collect();
        let (after, says) = its(&copy);
        let noticed = noticed(&all, Some(&before), &after, &RealPaths::on(&copy.tree));
        let missed = plans.into_iter().zip(noticed).filter(|(_, is)| !is);
        let missed = missed.map(|(plan, _)| plan).collect();
        (missed, says)
    };
    let (mut kinds, mut wrong) = (BTreeSet::new(), Vec::new());
    let copies = std::iter::once(&asked.many).chain(&asked.more);
    let mut copies: Vec<Vec<Arc<Plan>>> = copies.map(|copy| first(copy)).collect();
    // Some of these are alone in a copy as well.
    let is_among = |plan: &Arc<Plan>| {
        let mut others = asked.together().flatten();
        others.any(|other| Arc::ptr_eq(other, plan))
    };
    let alone = asked
        .alone
        .iter()
        .map(|one| first(std::slice::from_ref(one)));
    copies.extend(alone.filter(|copy| !copy.iter().any(is_among)));
    for copy in copies {
        kinds.extend(copy.iter().flat_map(|plan| [plan.shape, plan.place]));
        let (gaps, others): (Vec<_>, Vec<_>) =
            copy.into_iter().partition(|plan| gaps::is_one(rule, plan));
        for plan in missed(others).0 {
            let (missed, says) = missed(vec![Arc::clone(&plan)]);
            if !missed.is_empty() {
                wrong.push(format!("{}: {} ({says})", plan.shape, plan.what));
            }
        }
        for plan in gaps {
            if missed(vec![Arc::clone(&plan)]).0.is_empty() {
                let (shape, what) = (plan.shape, &plan.what);
                wrong.push(format!("{shape}: {what}: is no gap any more"));
            }
        }
    }
    (kinds, wrong)
}
