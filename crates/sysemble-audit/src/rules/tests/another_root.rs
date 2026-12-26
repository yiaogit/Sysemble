//! Systems that hand over to another one while they start: what is on the disk
//! as it stands says nothing about what runs then, and no rule passes.

use super::*;
use crate::look::goes_on_elsewhere;

/// How many rules pass, and what the report says it did not see.
fn passes(little: &Little) -> (usize, String) {
    let rules = little.look(Some(&declared()));
    let passed = rules.iter().filter(|rule| rule.outcome == Outcome::Pass);
    (passed.count(), little.limits().join("\n"))
}

/// [`good`] with a first program of somebody's own.
fn with_first(script: &str) -> Little {
    let little = good();
    little
        .remove("/sbin/init")
        .file("/sbin/init", 0o755, format!("#!/bin/sh\n{script}\n"));
    for applet in ["chroot", "switch_root", "pivot_root", "mount", "init"] {
        little.link(&format!("/bin/{applet}"), "busybox");
    }
    little
}

#[test]
fn a_first_program_that_goes_on_in_another_root_leaves_no_answer() {
    let mounted = "mount -t ext4 -o ro /dev/vda2 /new\n";
    for (script, at, source) in [
        (
            format!("{mounted}cd /new\nexec chroot /new /sbin/init"),
            Some("/new"),
            Some("/dev/vda2"),
        ),
        (
            format!("{mounted}exec switch_root /new /sbin/init"),
            Some("/new"),
            Some("/dev/vda2"),
        ),
        (
            format!("{mounted}pivot_root /new /new/old\nexec /sbin/init"),
            Some("/new"),
            Some("/dev/vda2"),
        ),
        (
            "exec chroot /srv/other /init".to_string(),
            Some("/srv/other"),
            None,
        ),
        ("exec chroot \"$1\" /sbin/init".to_string(), None, None),
        (". /etc/first\n".to_string(), Some("/new"), None),
        (
            "cd /new\nexec chroot . /sbin/init".to_string(),
            Some("/new"),
            None,
        ),
        // One that hangs on something is one that may be.
        (
            "[ -e /run/x ] && exec chroot /new /sbin/init\nexec busybox init".to_string(),
            Some("/new"),
            None,
        ),
    ] {
        let little = with_first(&script);
        little.file("/etc/first", 0o644, "exec chroot /new /sbin/init\n");
        let (passed, limits) = passes(&little);
        assert_eq!(passed, 0, "{script}");
        assert!(
            limits.contains("what runs is not what was looked at"),
            "{script}: {limits}"
        );
        let goes_on = goes_on_elsewhere(&little.path("/"), &[]).expect(&script);
        assert_eq!(goes_on.at.as_deref(), at, "{script}");
        assert_eq!(
            goes_on.mount.map(|mount| mount.source).as_deref(),
            source,
            "{script}"
        );
    }
}

/// The same programs where the system stays what it is.
#[test]
fn a_root_for_one_process_is_not_another_system() {
    let plain = with_first("mount -t proc proc /proc\nexec busybox init");
    let (as_usual, _) = passes(&plain);
    assert!(as_usual > 10, "{as_usual}");
    for script in [
        "chroot /srv/jail /bin/tool\nexec busybox init",
        "(exec chroot /srv/jail /bin/tool) &\nmount -t proc proc /proc\nexec busybox init",
    ] {
        let little = with_first(script);
        let (passed, limits) = passes(&little);
        // The second one cannot be told from a system that goes on there.
        if script.starts_with('(') {
            assert_eq!(passed, 0, "{script}");
        } else {
            assert_eq!(
                (passed, limits.contains("not what was looked at")),
                (as_usual, false)
            );
            assert_eq!(goes_on_elsewhere(&little.path("/"), &[]), None);
        }
    }
    // A service in a root of its own, started by a system that is known.
    let little = good();
    little.file(
        "/etc/init.d/rcS",
        0o755,
        "#!/bin/sh\nexec chroot /srv/jail /sbin/init\n",
    );
    assert_eq!(goes_on_elsewhere(&little.path("/"), &[]), None);
    // One that is known to go on like this, with a script for it.
    let procd = [&linked().bytes()[..], b"\0procd\0"].concat();
    little
        .remove("/sbin/init")
        .file("/sbin/init", 0o755, procd)
        .file("/etc/inittab", 0o644, "::sysinit:/etc/init.d/rcS S boot\n")
        .file(
            "/etc/init.d/rcS",
            0o755,
            "#!/bin/sh\npivot_root /new /new/rom\n",
        );
    assert_eq!(goes_on_elsewhere(&little.path("/"), &[]), None);
    // And one that is not.
    little
        .remove("/sbin/init")
        .link("/sbin/init", "../bin/busybox");
    assert!(goes_on_elsewhere(&little.path("/"), &[]).is_some());
}

/// What the kernel is told can do the same.
#[test]
fn a_word_that_makes_another_system_leaves_no_answer() {
    let told = |words: &str| {
        let little = super::ways::systemd();
        little.file(
            "/boot/grub/grub.cfg",
            0o644,
            format!("linux /vmlinuz root=/dev/a ro {words}\n"),
        );
        passes(&little)
    };
    let (as_usual, before) = told("quiet");
    assert!(as_usual > 10, "{as_usual}");
    for word in [
        "systemd.unheard_of=1",
        "rd.live.image",
        "ostree=/ostree/boot.1/a/b/0",
        "systemd.volatile=yes",
        "mount.other=/dev/b",
    ] {
        let (passed, limits) = told(word);
        assert_eq!(passed, 0, "{word}");
        assert!(limits.contains(&format!("`{word}`")), "{word}: {limits}");
    }
    for words in [
        "rd.lvm.lv=rhel/root rhgb crashkernel=auto net.ifnames=0 security=apparmor splash=silent",
        "systemd.show_status=1 systemd.unified_cgroup_hierarchy=1 rd.luks.uuid=1",
        "systemd.swap-extra=/dev/b systemd.volatile=overlay -- systemd.unheard_of=1",
    ] {
        assert_eq!(told(words), (as_usual, before.clone()), "{words}");
    }
}

/// Another kernel has another root, unless it is given this one again.
#[test]
fn a_kernel_that_is_started_by_a_script_is_another_system() {
    let of = |script: &str| {
        let little = with_first(&format!("{script}\nexec busybox init"));
        little.file(
            "/boot/extlinux/extlinux.conf",
            0o644,
            "DEFAULT l\nLABEL l\n LINUX /boot/vmlinuz\n APPEND root=/dev/vda1 ro\n",
        );
        passes(&little)
    };
    let (as_usual, _) = of("mount -t proc proc /proc");
    assert!(as_usual > 10, "{as_usual}");
    for script in [
        "kexec -l /new/vmlinuz --append=\"root=/dev/vda2\"; kexec -e",
        "kexec -f /new/vmlinuz --command-line='root=/dev/vda2 ro'",
        "K=/new/vmlinuz\n[ -e /run/x ] && { kexec -l $K; kexec --exec; }",
    ] {
        let (passed, limits) = of(script);
        assert_eq!(passed, 0, "{script}");
        assert!(
            limits.contains("is not what was looked at"),
            "{script}: {limits}"
        );
    }
    for script in [
        "kexec -l /boot/vmlinuz --append=\"root=/dev/vda1 quiet\"; kexec -e",
        "kexec -l /boot/vmlinuz --reuse-cmdline; kexec -e",
        "kexec -p /boot/vmlinuz --append=\"root=/dev/vda2\"",
        "case x in y) kexec -e;; esac",
    ] {
        assert_eq!(of(script).0, as_usual, "{script}");
    }
}

/// `overlayroot` reads its settings from the root that it lays something over.
#[test]
fn something_laid_over_the_root_by_its_settings_is_another_system() {
    const SCRIPT: &str = "/usr/share/initramfs-tools/scripts/init-bottom/overlayroot";
    let of = |settings: &str, script: &str, line: &str| {
        let little = good();
        little
            .file("/etc/overlayroot.conf", 0o644, settings)
            .file(script, 0o755, "#!/bin/sh\n")
            .file(
                "/boot/extlinux/extlinux.conf",
                0o644,
                format!(
                    "DEFAULT l\nLABEL l\n LINUX /boot/vmlinuz\n APPEND root=/dev/vda1 {line}\n"
                ),
            );
        passes(&little)
    };
    let (as_usual, _) = of("overlayroot=\"\"\n", SCRIPT, "ro");
    assert!(as_usual > 10, "{as_usual}");
    for settings in [
        "overlayroot_cfgdisk=\"disabled\"\noverlayroot=\"device:dev=/dev/vdb\"\n",
        "overlayroot=/dev/vdb\n",
        "overlayroot=\"crypt:dev=/dev/vdb,pass=x\"\n",
        "overlayroot_cfgdisk=LABEL=x\noverlayroot=\n",
    ] {
        let (passed, limits) = of(settings, SCRIPT, "ro");
        assert_eq!(passed, 0, "{settings}");
        assert!(
            limits.contains("/etc/overlayroot.conf"),
            "{settings}: {limits}"
        );
        // Nobody reads it, or the kernel's line says otherwise.
        assert_eq!(of(settings, "/usr/share/x", "ro").0, as_usual, "{settings}");
    }
    for settings in [
        "overlayroot=\"tmpfs\"\n",
        "overlayroot=tmpfs:swap=1\n",
        "overlayroot=disabled\n",
    ] {
        assert_eq!(of(settings, SCRIPT, "ro").0, as_usual, "{settings}");
    }
    let settings = "overlayroot=/dev/vdb\n";
    assert_eq!(of(settings, SCRIPT, "ro overlayroot=tmpfs").0, as_usual);
}

/// A first program that nobody knows can do anything before it starts others.
#[test]
fn an_unknown_first_program_leaves_no_answer_about_accounts() {
    let rules = [
        "one-root-account",
        "no-empty-password",
        "password-hash-strong",
        "account-files-protected",
        "accounts-as-declared",
        "password-login-as-declared",
        "login-keys-as-declared",
    ];
    let compiled = linked().bytes();
    let python = b"#!/usr/bin/python3\nimport os\n".to_vec();
    for first in [compiled, python] {
        let little = good();
        little
            .remove("/sbin/init")
            .file("/usr/bin/python3", 0o755, linked().bytes())
            .file("/sbin/init", 0o755, first);
        let seen = little.look(Some(&declared()));
        for rule in rules {
            let rule = of(&seen, rule);
            assert_eq!(rule.outcome, Outcome::NotAnswered, "{}", rule.id);
            let note = rule.note.clone().unwrap_or_default();
            assert!(note.contains("first program is `/sbin/init`"), "{note}");
        }
        assert!(little.limits().join("\n").contains("`/sbin/init`"));
    }
}
