use super::*;
use crate::catalogue::Severity;
use crate::elf::make::with_sections;
use crate::elf::{Class, AARCH64, ARM, X86};
use crate::facts::ldcache;

const START: &str = "programs-can-start";

/// Put another program in the place of the one of [`good`].
fn tool(little: &Little, make: &Make) {
    little.file("/usr/bin/tool", 0o755, make.bytes());
}

fn needing(library: &str) -> Make {
    Make {
        needed: vec!["libc.so.6".to_string(), library.to_string()],
        ..linked()
    }
}

#[test]
fn a_missing_interpreter_is_found() {
    let little = good();
    assert_eq!(with(&little, START), ["pass"]);
    let make = Make {
        interpreter: Some("/lib64/ld-linux-x86-64.so.2".to_string()),
        ..linked()
    };
    tool(&little, &make);
    assert_eq!(with(&little, START), ["/usr/bin/tool"]);
    assert!(why(&little, START).contains("`/lib64/ld-linux-x86-64.so.2`"));
    // The link most systems have for it.
    little.link("/lib64", "lib");
    assert_eq!(with(&little, START), ["pass"]);
    little.mode(LOADER, 0o644);
    assert!(why(&little, START).contains("may not be started"));
}

#[test]
fn a_missing_library_is_found_also_behind_another_one() {
    let little = good();
    tool(&little, &needing("libx.so.1"));
    assert!(why(&little, START).contains("`libx.so.1`"));
    let between = Make {
        needed: vec!["liby.so.1".to_string()],
        ..library("libx.so.1")
    };
    little.file("/usr/lib/libx.so.1", 0o644, between.bytes());
    let says = why(&little, START);
    assert!(
        says.contains("Its library `/usr/lib/libx.so.1` needs"),
        "{says}"
    );
    little.file("/usr/lib/liby.so.1", 0o644, library("liby.so.1").bytes());
    assert_eq!(with(&little, START), ["pass"]);
    // One for another processor does not count.
    let foreign = Make {
        soname: Some("liby.so.1".to_string()),
        ..Make::program(AARCH64)
    };
    little.file("/usr/lib/liby.so.1", 0o644, foreign.bytes());
    assert_eq!(with(&little, START), ["/usr/bin/tool"]);
}

#[test]
fn a_library_that_is_too_old_is_found() {
    let little = good();
    let newer = Make {
        wanted: vec![("libc.so.6".to_string(), "GLIBC_2.38".to_string())],
        ..linked()
    };
    tool(&little, &newer);
    let says = why(&little, START);
    assert!(
        says.contains("GLIBC_2.38") && says.contains("`/lib/libc.so.6`"),
        "{says}"
    );
}

#[test]
fn libraries_are_found_where_the_loader_looks() {
    let little = good();
    let put = |path: &str| {
        little.file(path, 0o644, library("libx.so.1").bytes());
    };
    // By the path in the file, seen from the file.
    put("/opt/app/lib/libx.so.1");
    let make = Make {
        runpath: Some("$ORIGIN/../../opt/app/lib".to_string()),
        ..needing("libx.so.1")
    };
    tool(&little, &make);
    assert_eq!(with(&little, START), ["pass"]);
    // The newer kind does not count for what a library needs, the older does.
    let between = Make {
        needed: vec!["libx.so.1".to_string()],
        ..library("libz.so.1")
    };
    little.file("/usr/lib/libz.so.1", 0o644, between.bytes());
    let mut make = needing("libz.so.1");
    make.runpath = Some("/opt/app/lib".to_string());
    tool(&little, &make);
    assert_eq!(with(&little, START), ["/usr/bin/tool"]);
    (make.rpath, make.runpath) = (make.runpath.take(), None);
    tool(&little, &make);
    assert_eq!(with(&little, START), ["pass"]);
    // By the settings, but only once they are in the cache.
    tool(&little, &needing("libx.so.1"));
    little
        .file("/etc/ld.so.conf", 0o644, "include ld.so.conf.d/*.conf\n")
        .file(
            "/etc/ld.so.conf.d/app.conf",
            0o644,
            "# ours\n/opt/app/lib\n",
        );
    assert!(why(&little, START).contains("run `ldconfig`"));
    let cache = ldcache::make(&[("libx.so.1", "/opt/app/lib/libx.so.1")]);
    little.file("/etc/ld.so.cache", 0o644, cache);
    assert_eq!(with(&little, START), ["pass"]);
    // Or once systemd makes it at the first start.
    little
        .remove("/etc/ld.so.cache")
        .file("/usr/lib/systemd/system/ldconfig.service", 0o644, "");
    assert_eq!(with(&little, START), ["pass"]);
}

#[test]
fn musl_has_its_own_ways() {
    let little = good();
    let loader = "/lib/ld-musl-x86_64.so.1";
    little.file(loader, 0o755, library("libc.musl-x86_64.so.1").bytes());
    let make = Make {
        interpreter: Some(loader.to_string()),
        needed: vec!["libc.musl-x86_64.so.1".to_string(), "libx.so.1".to_string()],
        // glibc's versions mean nothing to it.
        wanted: vec![("libx.so.1".to_string(), "X_2".to_string())],
        ..Make::program(X86_64)
    };
    tool(&little, &make);
    assert!(why(&little, START).contains("`libx.so.1`"));
    little.file(
        "/usr/local/lib/libx.so.1",
        0o644,
        library("libx.so.1").bytes(),
    );
    assert_eq!(with(&little, START), ["pass"]);
    little.file("/etc/ld-musl-x86_64.path", 0o644, "/lib:/usr/lib\n");
    assert_eq!(with(&little, START), ["/usr/bin/tool"]);
}

#[test]
fn a_script_needs_its_interpreter() {
    let little = good();
    little
        .file("/bin/good", 0o755, "#! /bin/sh -e\n")
        .file("/bin/python", 0o755, "#!/usr/bin/env -S python3 -u\n")
        .file("/bin/windows", 0o755, "#!/bin/sh\r\n")
        .file("/bin/marked", 0o755, "\u{feff}#!/bin/sh\ntrue\n")
        // Without the `#!` it is a text like any other.
        .file("/bin/text", 0o755, "\u{feff}# x\n")
        .file("/bin/perl", 0o755, "#!/usr/bin/perl\n")
        .file("/bin/env", 0o755, linked().bytes())
        .link("/usr/bin/env", "../../bin/env")
        // Examples, sources and what nobody may start are not programs.
        .file("/usr/share/doc/x/bin/a", 0o755, "#!/usr/bin/perl\n")
        .file("/opt/src/bin/main.rs", 0o755, "#![allow(unused)]\n")
        .file("/etc/init.d/off", 0o644, "#!/usr/bin/perl\n");
    assert_eq!(
        with(&little, START),
        ["/bin/marked", "/bin/perl", "/bin/python", "/bin/windows"]
    );
    little.link("/bin/python3", "busybox");
    assert_eq!(
        with(&little, START),
        ["/bin/marked", "/bin/perl", "/bin/windows"]
    );
    little.remove("/bin/perl").remove("/bin/windows");
    assert!(why(&little, START).contains("in front of its `#!`"));
}

/// What only another program reads in, and what only `runit` starts where there
/// is none, needs no interpreter.
#[test]
fn a_script_that_nobody_starts_needs_no_interpreter() {
    let little = good();
    little
        .file(
            "/usr/share/apport/package-hooks/x.py",
            0o755,
            "#!/usr/bin/python\n",
        )
        .file("/etc/sv/ssh/run", 0o755, "#!/lib/runit/invoke-run\n");
    assert_eq!(with(&little, START), ["pass"]);
    little.file("/usr/bin/runsv", 0o755, linked().bytes());
    assert_eq!(with(&little, START), ["/etc/sv/ssh/run"]);
}

/// The other way round: a system that starts with something else than systemd
/// has scripts that only systemd goes through.
#[test]
fn a_script_that_nobody_here_goes_through_needs_no_interpreter() {
    const SHELL: &str = "#!/usr/bin/bash\nexit 0\n";
    for (path, by) in [
        (
            "/usr/lib/systemd/system-sleep/app",
            "/usr/lib/systemd/systemd",
        ),
        ("/lib/systemd/system-generators/app", "/lib/systemd/systemd"),
        (
            "/usr/lib/dracut/modules.d/90app/module-setup.sh",
            "/usr/bin/dracut",
        ),
        (
            "/usr/lib/NetworkManager/dispatcher.d/10-app",
            "/usr/sbin/NetworkManager",
        ),
        (
            "/usr/lib/kernel/install.d/50-app.install",
            "/usr/bin/kernel-install",
        ),
    ] {
        let little = good();
        little.file(path, 0o755, SHELL);
        assert_eq!(with(&little, START), ["pass"], "{path}");
        let rules = little.look(Some(&declared()));
        let note = of(&rules, START).note.clone().unwrap_or_default();
        assert!(note.contains("1 script in"), "{path}: {note}");
        little.file(by, 0o755, linked().bytes());
        assert_eq!(with(&little, START), [path], "{by}");
    }
    // Something starts it all the same.
    let little = good();
    let path = "/usr/lib/systemd/app";
    little
        .file(path, 0o755, SHELL)
        .file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{path}\n"));
    assert_eq!(with(&little, START), [path]);
}

/// Packages bring the script of a service for more than one way to start them.
/// Those for another way than the system's own are no broken programs; where
/// its own program is missing they are.
#[test]
fn a_service_for_another_way_to_start_needs_no_interpreter() {
    let little = good();
    let script = "#!/sbin/openrc-run\ncommand=/usr/bin/tool\n";
    for called in ["one", "two"] {
        little.file(&format!("/etc/init.d/{called}"), 0o755, script);
    }
    assert_eq!(with(&little, START), ["pass"]);
    let rules = little.look(Some(&declared()));
    let note = of(&rules, START).note.clone().unwrap_or_default();
    assert!(note.contains("2 scripts for `openrc-run`"), "{note}");
    let another = little.copy();
    another.file("/etc/s6/sshd/run", 0o755, "#!/bin/execlineb -P\nsshd -D\n");
    assert_eq!(with(&another, START), ["pass"]);
    let rules = another.look(Some(&declared()));
    let note = of(&rules, START).note.clone().unwrap_or_default();
    assert!(note.contains("`execlineb`"), "{note}");
    let another = little.copy();
    let line = "#!/usr/bin/with-contenv bash\nexec app\n";
    another.file("/etc/services.d/app/run", 0o755, line);
    assert_eq!(with(&another, START), ["pass"]);
    // Another interpreter that is not there is a mistake as before.
    little.file("/etc/init.d/three", 0o755, "#!/opt/x/sh\n");
    assert_eq!(with(&little, START), ["/etc/init.d/three"]);
    little.remove("/etc/init.d/three");
    // One that something starts is one, and so are all of them where the rest
    // of that way is there.
    let first = little.copy();
    first.file("/etc/init.d/rcS", 0o755, "#!/bin/sh\n/etc/init.d/one\n");
    assert_eq!(with(&first, START), ["/etc/init.d/one"]);
    little.file("/sbin/openrc", 0o755, linked().bytes());
    assert_eq!(with(&little, START), ["/etc/init.d/one", "/etc/init.d/two"]);
}

/// The kernel hands all that stands behind the interpreter over as one word. A
/// path there is the script that the interpreter reads first.
#[test]
fn what_an_interpreter_is_to_read_has_to_be_there() {
    let script = |line: &str| {
        let little = good();
        little
            .file("/usr/bin/env", 0o755, linked().bytes())
            .file("/etc/rc.common", 0o644, "true\n")
            .file("/bin/x", 0o755, format!("{line}\ntrue\n"));
        little
    };
    for line in [
        "#!/bin/sh /etc/rc.common",
        "#! /bin/sh  /etc/rc.common ",
        "#!/bin/sh -e",
        "#!/usr/bin/env sh",
        "#!/usr/bin/env -S sh -e",
        "#!/usr/bin/env -S LANG=C sh /etc/rc.common",
        "#!/usr/bin/env /bin/sh",
        // Made once the system runs.
        "#!/bin/sh /run/functions",
    ] {
        assert_eq!(with(&script(line), START), ["pass"], "{line}");
    }
    for (line, named) in [
        ("#!/bin/sh /etc/rc.gone", "`/etc/rc.gone`"),
        ("#!/bin/sh /etc/rc.common boot", "`/etc/rc.common boot`"),
        ("#!/usr/bin/env -S sh /etc/rc.gone", "`/etc/rc.gone`"),
        ("#!/usr/bin/env sh -e", "`sh -e`"),
        ("#!/usr/bin/env gone", "`gone`"),
    ] {
        assert_eq!(with(&script(line), START), ["/bin/x"], "{line}");
        let says = why(&script(line), START);
        assert!(says.contains(named), "{line}: {says}");
    }
}

/// A script that somebody gave the right to start is there to be started,
/// wherever it lies; one that is there to be read may name anything.
#[test]
fn a_script_is_asked_wherever_it_lies() {
    const GONE: &str = "#!/usr/bin/perl\n";
    for path in [
        "/etc/grub.d/41_x",
        "/etc/NetworkManager/dispatcher.d/pre-up.d/x",
        "/etc/letsencrypt/renewal-hooks/deploy/x",
        "/srv/www/cgi-bin/x",
        "/home/me/x.sh",
        "/opt/x/y/z",
        "/usr/lib/x/y",
        "/usr/share/bug/x/script",
        "/usr/src/x/scripts/y",
        "/var/lib/dpkg/info/x.postinst",
        "/x",
        // The name of the file itself is no directory.
        "/usr/bin/test",
        "/opt/x/examples",
    ] {
        let little = good();
        little.file(path, 0o755, GONE);
        assert_eq!(with(&little, START), [path]);
        little.file(path, 0o644, GONE);
        assert_eq!(with(&little, START), ["pass"], "{path}");
        // The same for a program that was cut off.
        little.file(path, 0o755, &linked().bytes()[..40]);
        assert_eq!(with(&little, START), [path]);
    }
    let little = good();
    let note = |little: &Little| {
        let rules = little.look(Some(&declared()));
        of(&rules, START).note.clone().unwrap_or_default()
    };
    assert!(!note(&little).contains("to be read"), "{}", note(&little));
    little
        .file("/usr/share/doc/x/a", 0o755, GONE)
        .file("/usr/lib/x/examples/y/a", 0o755, GONE)
        .file("/usr/lib/node_modules/x/bin/a", 0o755, GONE)
        .file("/usr/lib/python3/dist-packages/a.py", 0o755, GONE)
        .file("/srv/x/tests/a", 0o755, &linked().bytes()[..40]);
    assert_eq!(with(&little, START), ["pass"]);
    let says = note(&little);
    assert!(
        says.contains("5 files") && says.contains("`node_modules`") && says.contains("to be read"),
        "{says}"
    );
    // What the start runs is no example, whatever its directory is called.
    little.file("/etc/init.d/rcS", 0o755, "#!/bin/sh\n/srv/x/tests/start\n");
    little.file("/srv/x/tests/start", 0o755, GONE);
    assert_eq!(with(&little, START), ["/srv/x/tests/start"]);
}

/// Who starts a script of his own may look for commands in more places than
/// everybody does.
#[test]
fn a_command_that_lies_elsewhere_is_there_for_whoever_looks_there() {
    let little = good();
    little.file("/usr/bin/env", 0o755, linked().bytes()).file(
        "/home/me/x/start",
        0o755,
        "#!/usr/bin/env node\n",
    );
    assert_eq!(with(&little, START), ["/home/me/x/start"]);
    little.file("/home/me/.nvm/v20/bin/node", 0o755, linked().bytes());
    assert_eq!(with(&little, START), ["pass"]);
    // Everybody starts this one.
    little.file("/usr/bin/x", 0o755, "#!/usr/bin/env node\n");
    assert_eq!(with(&little, START), ["/usr/bin/x"]);
    // Where one of that name lies is said, and nobody says that there is none.
    let says = why(&little, START);
    assert!(
        says.contains("in none of the usual directories")
            && says.contains("`/home/me/.nvm/v20/bin/node`"),
        "{says}"
    );
    little.remove("/home/me").remove("/usr/bin/x");
    little.file("/usr/bin/x", 0o755, "#!/usr/bin/env node\n");
    assert!(why(&little, START).contains("`node`, which is not there"));
}

/// Who looks for what depends on the words behind the interpreter.
#[test]
fn a_line_end_of_windows_goes_to_whoever_gets_the_last_word() {
    let little = good();
    little.file("/usr/bin/env", 0o755, linked().bytes());
    for (line, says) in [
        ("#!/bin/sh\r\n", "the kernel looks for an interpreter with"),
        (
            "#!/usr/bin/env sh\r\n",
            "`env` looks for a program with a carriage return",
        ),
        (
            "#!/bin/sh -e\r\n",
            "`/bin/sh` is given `-e` with a carriage return behind it",
        ),
    ] {
        little.file("/usr/bin/x", 0o755, line);
        assert!(
            why(&little, START).contains(says),
            "{}",
            why(&little, START)
        );
    }
    little.file("/usr/bin/x", 0o755, "#!\nid\n");
    assert!(why(&little, START).contains("the kernel does not start it"));
    // Two words are one for the kernel. Not every `env` takes them apart.
    little.file("/usr/bin/x", 0o755, "#!/usr/bin/env sh -e\n");
    assert!(why(&little, START).ends_with("`env -S` takes it apart."));
    little.link("/usr/bin/env", "/bin/busybox");
    assert!(why(&little, START).ends_with("one word is all that has room there."));
}

/// Whoever starts a program can say where its libraries are.
#[test]
fn a_library_is_there_where_the_start_says_so() {
    let little = good();
    let app = needing("libx.so.1").bytes();
    little.file("/opt/app/bin/app", 0o755, &app).file(
        "/opt/app/lib/libx.so.1",
        0o644,
        library("libx.so.1").bytes(),
    );
    assert!(why(&little, START).contains("in none of the places its loader looks in by itself"));
    let by_a_script = little.copy();
    by_a_script.file(
        "/etc/init.d/rcS",
        0o755,
        "#!/bin/sh\nexport LD_LIBRARY_PATH=/opt/app/lib\n/opt/app/bin/app\n",
    );
    assert_eq!(with(&by_a_script, START), ["pass"]);
    // A script around it that nothing starts by itself.
    little.file(
        "/opt/app/run",
        0o755,
        "#!/bin/sh\nLD_LIBRARY_PATH=$here/lib exec $here/bin/app\n",
    );
    let rules = little.look(Some(&declared()));
    let one = &of(&rules, START).findings[0];
    assert!(
        one.why.contains("`/opt/app/run` speaks of it"),
        "{}",
        one.why
    );
    assert_eq!(one.severity, Some(Severity::Low));
}

/// systemd makes the cache anew only where `/usr` is newer than the last start.
#[test]
fn the_cache_is_made_anew_only_after_an_update() {
    let little = good();
    tool(&little, &needing("libx.so.1"));
    little
        .file("/etc/ld.so.conf", 0o644, "/opt/lib\n")
        .file("/opt/lib/libx.so.1", 0o644, library("libx.so.1").bytes())
        .file("/usr/lib/systemd/system/ldconfig.service", 0o644, "");
    // There is no cache yet.
    assert_eq!(with(&little, START), ["pass"]);
    little.file("/etc/ld.so.cache", 0o644, ldcache::make(&[]));
    assert_eq!(with(&little, START), ["pass"]);
    // The system was started since.
    little.file("/etc/.updated", 0o644, "");
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    let file = std::fs::File::options()
        .write(true)
        .open(little.path("/etc/.updated"));
    file.unwrap().set_modified(later).unwrap();
    assert!(why(&little, START).contains("run `ldconfig`"));
}

/// A kernel can be built so that it runs none of the smaller programs, and a
/// processor can have the bytes of a number in either order.
#[test]
fn not_every_program_for_the_processor_runs_here() {
    let rule = "programs-fit-the-machine";
    let little = good();
    little
        .file("/usr/bin/old", 0o755, Make::program(X86).bytes())
        .file(
            "/boot/vmlinuz-6.12.1",
            0o644,
            crate::facts::kernel::make("6.12.1"),
        );
    assert_eq!(with(&little, rule), ["pass"]);
    little.file(
        "/boot/config-6.12.1",
        0o644,
        "# CONFIG_IA32_EMULATION is not set\nCONFIG_A=y\n",
    );
    assert_eq!(with(&little, rule), ["/usr/bin/old"]);
    assert!(why(&little, rule).contains("built without `CONFIG_IA32_EMULATION`"));
    little.file("/boot/config-6.12.1", 0o644, "CONFIG_IA32_EMULATION=y\n");
    assert_eq!(with(&little, rule), ["pass"]);
    let mips = |big_endian: bool| Make {
        big_endian,
        wide: false,
        ..Make::program(8)
    };
    let router = Little::new();
    for path in ["/bin/busybox", "/bin/a", "/bin/b"] {
        router.file(path, 0o755, mips(true).bytes());
    }
    router.link("/sbin/init", "../bin/busybox");
    assert_eq!(says(&router, None, rule), ["pass"]);
    router.file("/bin/c", 0o755, mips(false).bytes());
    assert_eq!(says(&router, None, rule), ["/bin/c"]);
}

/// Some programs go through files by themselves that look like libraries and are
/// for no processor. A program that names none runs nowhere.
#[test]
fn a_file_for_no_processor_is_for_whoever_goes_through_it() {
    let rule = "programs-fit-the-machine";
    let little = good();
    let own = Make {
        plugin: true,
        ..Make::program(0)
    };
    let code = own.bytes();
    little.file("/usr/lib/any/ccache/a.go", 0o644, &code).file(
        "/usr/lib/any/ccache/b.go",
        0o644,
        &code,
    );
    let rules = little.look(None);
    let rule_of = of(&rules, rule);
    assert_eq!(rule_of.outcome, Outcome::Pass, "{rule_of:?}");
    let note = rule_of.note.as_deref().unwrap_or_default();
    let says = "2 files for no processor that a system runs on left out";
    assert!(note.contains(says), "{note}");
    assert!(!note.contains("other processors"), "{note}");
    little.file("/usr/bin/x", 0o755, &code);
    assert_eq!(with(&little, rule), ["/usr/bin/x"]);
}

/// Nor is what a program hands on to a part of the machine: Linux runs on no
/// graphics card, and on none of the small processors that the kernel has inside.
#[test]
fn a_file_for_a_part_of_the_machine_is_for_no_other_system() {
    let rule = "programs-fit-the-machine";
    // `EM_CUDA`, `EM_BPF`; and one that systems run on.
    for (machine, wanted) in [
        (190, "pass"),
        (247, "pass"),
        (258, "/opt/sight/lib/kernel.bin"),
    ] {
        let little = good();
        let code = Make {
            plugin: true,
            ..Make::program(machine)
        };
        little.file("/opt/sight/lib/kernel.bin", 0o644, code.bytes());
        assert_eq!(with(&little, rule), [wanted], "{machine}");
    }
}

/// What reads programs is tested with some for every processor. Where everybody
/// starts programs it is no example, whatever the directory above is called.
#[test]
fn a_program_that_others_are_tested_with_is_there_to_be_read() {
    let other = Make::program(AARCH64).bytes();
    let fixed = Make {
        class: crate::elf::Class::Fixed,
        ..linked()
    };
    for (rule, program) in [
        ("programs-fit-the-machine", other),
        ("programs-hardened", fixed.bytes()),
    ] {
        for (path, is_read) in [
            ("/usr/local/lib/reader/tests/hello-arm64", true),
            ("/usr/lib/debugger/examples/core/hello", true),
            ("/opt/test/bin/hello", false),
            ("/usr/local/lib/reader/hello", false),
        ] {
            let little = good();
            little.file(path, 0o755, &program);
            let wanted = if is_read { "pass" } else { path };
            assert_eq!(with(&little, rule), [wanted], "{rule}");
            let rules = little.look(Some(&declared()));
            let note = of(&rules, rule).note.clone().unwrap_or_default();
            let says = "Not asked: 1 file that is there to be read, in directories called";
            assert_eq!(note.contains(says), is_read, "{note}");
        }
    }
}

/// What an emulator is told to run does run, though slowly.
#[test]
fn an_emulator_runs_programs_for_another_processor() {
    let rule = "programs-fit-the-machine";
    let little = good();
    let line = "# qemu\n:qemu-aarch64:M::\\x7f\\x45\\x4c\\x46\\x02\\x01\\x01\\x00\\x00\\x00\\x00\\x00\\x00\\x00\\x00\\x00\\x02\\x00\\xb7\\x00:\\xff:/usr/bin/qemu-aarch64:F\n";
    little
        .file("/usr/bin/x", 0o755, Make::program(AARCH64).bytes())
        .file("/usr/lib/binfmt.d/qemu.conf", 0o644, line);
    let one = |little: &Little| of(&little.look(Some(&declared())), rule).findings[0].clone();
    assert_eq!(one(&little).severity, None);
    little.file("/usr/bin/qemu-aarch64", 0o755, linked().bytes());
    let found = one(&little);
    assert_eq!(found.severity, Some(Severity::Low));
    assert!(found
        .why
        .contains("`/usr/lib/binfmt.d/qemu.conf` has `/usr/bin/qemu-aarch64` run"));
}

/// The version of ARM a program is for does not stand in its head.
#[test]
fn a_program_of_arm_is_not_said_to_be_for_a_version_of_it() {
    let little = good();
    little.file("/usr/bin/x", 0o755, Make::program(ARM).bytes());
    let says = why(&little, "programs-fit-the-machine");
    assert_eq!(
        says,
        "This program is for 32-bit arm, and the system is for x86_64."
    );
    // What a file is called itself makes it no better.
    little.remove("/usr/bin/x");
    little
        .file(
            "/usr/bin/x-linux-arm64",
            0o755,
            Make::program(AARCH64).bytes(),
        )
        .file(
            "/opt/x/linux-arm64/x",
            0o755,
            Make::program(AARCH64).bytes(),
        );
    assert_eq!(
        with(&little, "programs-fit-the-machine"),
        ["/usr/bin/x-linux-arm64"]
    );
}

/// The kernel gives a program of 32 bits that says nothing of its stack memory
/// that is all for code, whether something loads it or not.
#[test]
fn a_silent_program_of_32_bits_has_all_of_its_memory_for_code() {
    let rule = "programs-hardened";
    let little = good();
    let silent = |machine: u16| Make {
        stack: None,
        ..Make::program(machine)
    };
    little.file("/usr/bin/x", 0o755, silent(X86).bytes());
    assert!(why(&little, rule).contains("lets code run in all of its memory"));
    little.file("/usr/bin/x", 0o755, silent(X86_64).bytes());
    assert_eq!(with(&little, rule), ["pass"]);
}

/// musl looks in `/usr/local/lib` by itself, passes over an empty part of a
/// list, and does not read the settings of glibc.
#[test]
fn musl_looks_for_libraries_in_places_of_its_own() {
    let rule = "library-paths-safe";
    let little = Little::new();
    let loader = "/lib/ld-musl-x86_64.so.1";
    let make = |rpath: Option<&str>| Make {
        interpreter: Some(loader.to_string()),
        needed: vec!["libc.musl-x86_64.so.1".to_string()],
        rpath: rpath.map(str::to_string),
        ..Make::program(X86_64)
    };
    little
        .file(loader, 0o755, library("libc.musl-x86_64.so.1").bytes())
        .file("/bin/a", 0o755, make(Some("/lib::/usr/lib")).bytes())
        .file("/etc/ld.so.conf", 0o644, "/data\n")
        .dir("/data", 0o777)
        .dir("/usr/local/lib", 0o755);
    assert_eq!(says(&little, None, rule), ["pass"]);
    little.mode("/usr/local/lib", 0o777);
    assert_eq!(says(&little, None, rule), ["/usr/local/lib"]);
    little.file("/etc/ld-musl-x86_64.path", 0o644, "/lib:/data\n");
    assert_eq!(says(&little, None, rule), ["/etc/ld-musl-x86_64.path"]);
}

#[test]
fn a_program_cut_short_is_found() {
    let little = good();
    let whole = linked().bytes();
    little.file("/usr/bin/tool", 0o755, &whole[..whole.len() - 1]);
    assert_eq!(with(&little, START), ["/usr/bin/tool"]);
}

#[test]
fn programs_of_another_system_inside_are_left_alone() {
    let little = good();
    let root = "/var/lib/other";
    let make = Make {
        interpreter: Some("/lib/gone.so".to_string()),
        ..linked()
    };
    little
        .file(&format!("{root}/usr/bin/x"), 0o755, make.bytes())
        .dir(&format!("{root}/etc"), 0o755);
    assert_eq!(with(&little, START), ["pass"]);
    little.remove(&format!("{root}/etc"));
    assert_eq!(with(&little, START), [format!("{root}/usr/bin/x")]);
    // One without settings has a shell at least.
    little.link(&format!("{root}/usr/bin/sh"), "x");
    assert_eq!(with(&little, START), ["pass"]);
}

/// What debuggers read lies as in a root, and is of this system all the same.
#[test]
fn a_place_that_only_looks_like_a_root_is_not_left_out() {
    let little = good();
    let root = "/usr/lib/debug";
    for at in ["usr/bin", "usr/lib"] {
        little.dir(&format!("{root}/{at}"), 0o755);
    }
    little
        .link(&format!("{root}/bin"), "usr/bin")
        .link(&format!("{root}/lib"), "usr/lib")
        .file(&format!("{root}/usr/bin/x"), 0o755, linked().bytes());
    let rules = little.look(Some(&declared()));
    let note = of(&rules, START).note.clone().unwrap_or_default();
    assert!(!note.contains("Systems of their own"), "{note}");
    let found = with(&little, "every-file-has-an-origin");
    assert_eq!(found, [format!("{root}/usr/bin/x")]);
}

/// What is taken out of a program for a debugger looks like one, and is kept in
/// a directory of its own, or beside the program: only what is in it tells.
#[test]
fn what_a_debugger_wants_of_a_program_is_none() {
    let no_loader = Make {
        interpreter: Some(String::new()),
        class: Class::Fixed,
        ..linked()
    };
    let small = Make {
        wide: false,
        machine: X86,
        ..no_loader.clone()
    };
    for path in [
        "/usr/bin/.debug/agent",
        "/opt/own/symbols/agentd.dbg",
        "/opt/own/lib/debug/usr/bin/agentd-3.1.debug",
    ] {
        for tool in [&no_loader, &small] {
            let little = good();
            for rule in [START, "programs-hardened", "programs-fit-the-machine"] {
                little.file(path, 0o755, with_sections(tool.bytes(), false));
                assert_eq!(with(&little, rule), ["pass"], "{path}: {rule}");
            }
            // The whole program is one, whatever it is called.
            little.file(path, 0o755, with_sections(tool.bytes(), true));
            assert_eq!(with(&little, START), [path]);
            assert_eq!(with(&little, "programs-hardened"), [path]);
        }
    }
}

#[test]
fn a_program_for_another_processor_is_found() {
    let little = good();
    let rule = "programs-fit-the-machine";
    assert_eq!(with(&little, rule), ["pass"]);
    let arm = Make::program(AARCH64).bytes();
    little
        .file("/usr/bin/arm", 0o755, &arm)
        // The older kind of this one runs too.
        .file("/usr/bin/old", 0o755, Make::program(X86).bytes())
        .file("/lib/firmware/dsp", 0o755, Make::program(ARM).bytes())
        .file("/lib/a.ko", 0o755, part(AARCH64))
        .file("/opt/app/prebuilds/linux-arm64/x.so", 0o755, &arm)
        .file("/usr/lib/aarch64-linux-gnu/libx.so.1", 0o644, &arm);
    assert_eq!(
        with(&little, rule),
        ["/usr/bin/arm", "/usr/lib/aarch64-linux-gnu/libx.so.1"]
    );
    // By the declaration, whatever most programs are for.
    let mut system = declared();
    system.arch = Some(crate::system::Arch::Aarch64);
    let found = says(&little, Some(&system), rule);
    assert!(found.contains(&"/bin/busybox".to_string()), "{found:?}");
    assert!(!found.contains(&"/usr/bin/arm".to_string()), "{found:?}");
}

fn part(machine: u16) -> Vec<u8> {
    Make {
        class: Class::Part,
        ..Make::program(machine)
    }
    .bytes()
}

#[test]
fn a_program_without_the_usual_protections_is_found() {
    let little = good();
    let rule = "programs-hardened";
    assert_eq!(with(&little, rule), ["pass"]);
    let fixed = Make {
        class: Class::Fixed,
        ..linked()
    };
    let code_on_stack = Make {
        stack: Some(7),
        ..linked()
    };
    let writable = Make {
        relro: false,
        ..linked()
    };
    let shared = Make {
        stack: Some(7),
        ..library("libx.so.1")
    };
    little
        .file("/usr/bin/fixed", 0o755, fixed.bytes())
        .file("/usr/bin/stack", 0o755, code_on_stack.bytes())
        .file("/usr/bin/writable", 0o755, writable.bytes())
        .file("/usr/lib/libx.so.1", 0o644, shared.bytes());
    assert_eq!(
        with(&little, rule),
        [
            "/usr/bin/fixed",
            "/usr/bin/stack",
            "/usr/bin/writable",
            "/usr/lib/libx.so.1"
        ]
    );
    // One that says who loads it, and has no part for him to fill in: what is
    // called PT_DYNAMIC is taken out of its head.
    let little = good();
    let mut bytes = writable.bytes();
    for at in (64..64 + 5 * 56).step_by(56) {
        if bytes[at..at + 4] == [2, 0, 0, 0] {
            bytes[at] = 0;
        }
    }
    little.file("/usr/bin/writable", 0o755, writable.bytes());
    assert_eq!(with(&little, rule), ["/usr/bin/writable"]);
    little.file("/usr/bin/writable", 0o755, &bytes);
    assert_eq!(with(&little, rule), ["pass"]);
}

#[test]
fn libraries_are_looked_for_only_where_root_puts_them() {
    let little = good();
    let rule = "library-paths-safe";
    assert_eq!(with(&little, rule), ["pass"]);
    let looking_in = |path: &str| {
        let make = Make {
            runpath: Some(path.to_string()),
            ..linked()
        };
        tool(&little, &make);
        with(&little, rule)
    };
    little.dir("/home/dev", 0o755).owner("/home/dev", 990, 990);
    for safe in ["$ORIGIN/../lib", "/opt/app/lib", "/home/build/lib", ""] {
        assert_eq!(looking_in(safe), ["pass"], "{safe:?}");
    }
    for open in [
        "/tmp/lib",
        "/home/dev/lib",
        "lib",
        "/usr/lib:",
        "/usr/lib::/lib",
    ] {
        assert_eq!(looking_in(open), ["/usr/bin/tool"], "{open:?}");
    }
    // Whoever owns the program could change it as well.
    looking_in("/home/dev/lib");
    little.owner("/usr/bin/tool", 990, 0);
    assert_eq!(with(&little, rule), ["pass"]);
    tool(&little, &linked());
    little.file("/etc/ld.so.conf", 0o644, "/usr/local/lib\n/home/dev/lib\n");
    assert_eq!(with(&little, rule), ["/etc/ld.so.conf"]);
    little.remove("/etc/ld.so.conf").mode("/lib", 0o777);
    assert!(with(&little, rule).contains(&"/lib".to_string()));
}

#[test]
fn a_system_without_libraries_looks_for_none() {
    let little = good();
    let fixed = Make {
        class: Class::Fixed,
        ..Make::program(X86_64)
    };
    little
        .remove("/usr/bin/tool")
        .remove("/lib")
        .file("/bin/busybox", 0o755, fixed.bytes());
    assert_eq!(with(&little, "library-paths-safe"), ["pass"]);
}

/// What the disk has at `/tmp` is not what is there once the system runs:
/// OpenWrt's has the mode 0755, and `/dev/shm` is on none.
#[test]
fn libraries_where_everybody_can_write_once_the_system_runs_are_found() {
    const RULE: &str = "library-paths-safe";
    let looks_in = |place: &str, change: &dyn Fn(&Little)| {
        let little = good();
        little
            .dir("/tmp", 0o755)
            .dir("/var", 0o755)
            .dir("/dev", 0o755);
        tool(
            &little,
            &Make {
                runpath: Some(place.to_string()),
                ..linked()
            },
        );
        change(&little);
        with(&little, RULE)
    };
    let found = ["/usr/bin/tool"];
    let nothing = |_: &Little| ();
    for place in ["/tmp", "/tmp/app/lib", "/var/tmp/x", "/dev/shm/x"] {
        assert_eq!(looks_in(place, &nothing), found, "{place}");
    }
    assert_eq!(looks_in("/tmpfiles", &nothing), ["pass"]);
    // By a link, and also where the disk has a directory there already.
    let by_a_link = |little: &Little| {
        little.remove("/var");
        little.link("/var", "tmp");
    };
    assert_eq!(looks_in("/var/lib/app", &by_a_link), found);
    let there = |little: &Little| {
        little.dir("/tmp/app", 0o755);
    };
    assert_eq!(looks_in("/tmp/app", &there), found);
    // The start makes it before anybody else can.
    let made = |line: &str| {
        let line = line.to_string();
        move |little: &Little| {
            little.file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{line}\n"));
            little.tools();
        }
    };
    let first = made("mkdir -p /tmp/app/lib");
    assert_eq!(looks_in("/tmp/app/lib", &first), ["pass"]);
    let first = made("mkdir -p -m 0777 /tmp/app/lib");
    assert_eq!(looks_in("/tmp/app/lib", &first), found);
    // And here it is said that nobody else gets in.
    let closed = |little: &Little| {
        little.file(
            "/etc/fstab",
            0o644,
            "tmpfs /tmp tmpfs mode=0755,nosuid,nodev 0 0\n",
        );
    };
    assert_eq!(looks_in("/tmp/app", &closed), ["pass"]);
}

/// Files for other machines lie in some places, and nobody starts those. What
/// the system starts there by itself is asked like every other program.
#[test]
fn what_starts_by_itself_is_asked_wherever_it_lies() {
    const TOOL: &str = "/usr/lib/firmware/app/tool";
    let answer = |tool: Make, starts: bool, rule: &str| {
        let little = good();
        little.file(TOOL, 0o755, tool.bytes()).file(
            "/usr/lib/debug/usr/bin/tool",
            0o755,
            tool.bytes(),
        );
        if starts {
            little.file("/etc/init.d/rcS", 0o755, format!("#!/bin/sh\n{TOOL} -d\n"));
        }
        let rules = little.look(Some(&declared()));
        let rule = of(&rules, rule);
        let found: Vec<String> = rule.findings.iter().map(|one| one.what.clone()).collect();
        (found, rule.note.clone().unwrap_or_default())
    };
    let no_loader = Make {
        interpreter: Some("/lib/ld-gone.so.1".to_string()),
        ..linked()
    };
    let looks_elsewhere = Make {
        rpath: Some("/tmp".to_string()),
        ..linked()
    };
    for (tool, rule) in [
        (Make::program(AARCH64), "programs-fit-the-machine"),
        (no_loader, START),
        (
            Make {
                class: Class::Fixed,
                ..linked()
            },
            "programs-hardened",
        ),
        (looks_elsewhere, "library-paths-safe"),
    ] {
        let (found, note) = answer(tool.clone(), false, rule);
        assert!(found.is_empty(), "{rule}: {found:?}");
        for says in [
            "1 in `/usr/lib/debug` and 1 in `/usr/lib/firmware`",
            "not for this system's own programs",
        ] {
            assert!(note.contains(says), "{rule}: {note}");
        }
        let (found, note) = answer(tool, true, rule);
        assert_eq!(found, [TOOL], "{rule}");
        assert!(note.contains("1 in `/usr/lib/debug`"), "{rule}: {note}");
        assert!(!note.contains("`/usr/lib/firmware`"), "{rule}: {note}");
    }
}

/// What a program loads by its path can be called anything, and nobody has to
/// have the right to start it.
#[test]
fn a_library_is_one_by_what_is_in_it() {
    let (fits, hardened) = ("programs-fit-the-machine", "programs-hardened");
    let foreign = Make {
        soname: Some("plug".to_string()),
        ..Make::program(AARCH64)
    };
    let loose = Make {
        stack: Some(7),
        ..library("plug")
    };
    let build = "/usr/lib/node_modules/m/build/Release/m.node";
    for path in ["/opt/x/lib/plug", build] {
        let little = good();
        little.file(path, 0o644, foreign.bytes());
        assert_eq!(says(&little, None, fits), [path]);
        little.file(path, 0o644, loose.bytes());
        assert_eq!(says(&little, None, hardened), [path]);
        assert_eq!(says(&little, None, fits), ["pass"]);
    }
    // One of many, for whoever has that processor.
    let little = good();
    let prebuilt = "/usr/lib/node_modules/m/prebuilds/linux-arm64/m.node";
    little.file(prebuilt, 0o644, foreign.bytes());
    assert_eq!(says(&little, None, fits), ["pass"]);
    // What is no library: a program nobody may start, a part of one, half a one.
    let fixed = Make {
        class: Class::Fixed,
        ..Make::program(AARCH64)
    };
    let half = library("plug").bytes()[..70].to_vec();
    little
        .file("/opt/x/one", 0o644, fixed.bytes())
        .file("/opt/x/two.o", 0o644, part(AARCH64))
        .file("/opt/x/three", 0o644, half);
    assert_eq!(says(&little, None, fits), ["pass"]);
    assert_eq!(says(&little, None, START), ["pass"]);
}

/// Some packages put all of a program into `/usr/share`, and tools for building
/// lie in `/usr/src`. They are linked; firmware is linked with nothing.
#[test]
fn what_is_linked_belongs_to_this_system_among_shared_files_too() {
    let (fits, hardened) = ("programs-fit-the-machine", "programs-hardened");
    for place in ["/usr/share/code", "/usr/src/headers/scripts"] {
        let (program, plugin) = (format!("{place}/code"), format!("{place}/libx.so"));
        let little = good();
        little.file(&program, 0o755, needing("libgone.so.1").bytes());
        assert_eq!(says(&little, None, START), [&program[..]]);
        let fixed = Make {
            class: Class::Fixed,
            ..linked()
        };
        little.file(&program, 0o755, fixed.bytes());
        assert_eq!(says(&little, None, hardened), [&program[..]]);
        let foreign = Make {
            needed: vec!["libc.so.6".to_string()],
            soname: Some("libx.so".to_string()),
            ..Make::program(AARCH64)
        };
        little
            .remove(&program)
            .file(&plugin, 0o644, foreign.bytes());
        assert_eq!(says(&little, None, fits), [&plugin[..]]);
        let anywhere = Make {
            runpath: Some("/tmp/lib".to_string()),
            needed: vec!["libc.so.6".to_string()],
            ..library("libx.so")
        };
        little
            .dir("/tmp", 0o1777)
            .file(&plugin, 0o644, anywhere.bytes());
        assert_eq!(says(&little, None, "library-paths-safe"), [&plugin[..]]);
    }
    let little = good();
    let linked_for_another = Make {
        needed: vec!["libc.so.6".to_string()],
        soname: Some("fw".to_string()),
        ..Make::program(AARCH64)
    };
    little
        .file(
            "/usr/share/qemu/fw.elf",
            0o755,
            Make::program(AARCH64).bytes(),
        )
        .file("/usr/lib/firmware/fw", 0o755, linked_for_another.bytes());
    assert_eq!(says(&little, None, fits), ["pass"]);
    let rules = little.look(None);
    let note = of(&rules, fits).note.clone().unwrap();
    for left_out in ["1 in `/usr/share`", "1 in `/usr/lib/firmware`"] {
        assert!(note.contains(left_out), "{note}");
    }
}

/// Where not one program can be read, the declaration says which processor it is:
/// what is wrong with a library is said, and also what could not be asked.
#[test]
fn a_library_counts_where_no_program_can_be_read() {
    let little = Little::new();
    let library = Make {
        soname: Some("libx.so.1".to_string()),
        stack: Some(7),
        ..Make::program(AARCH64)
    };
    little.file("/usr/lib/libx.so.1", 0o644, library.bytes());
    let mut system = declared();
    system.arch = Some(crate::system::Arch::Aarch64);
    let rules = little.look(Some(&system));
    let hardened = of(&rules, "programs-hardened");
    assert_eq!(hardened.findings.len(), 1, "{hardened:?}");
    assert_eq!(hardened.findings[0].what, "/usr/lib/libx.so.1");
    let note = hardened.note.clone().unwrap();
    assert!(note.contains("ot one program that could be read"), "{note}");
    little.remove("/usr/lib/libx.so.1");
    let rules = little.look(Some(&system));
    let hardened = of(&rules, "programs-hardened");
    assert_eq!(hardened.outcome, Outcome::NotAnswered);
}

/// A file that says nothing about its stack gets what the C library and the
/// processor are used to: for most processors one that code can run on.
#[test]
fn a_file_that_says_nothing_of_its_stack_gets_the_usual_one() {
    use crate::elf::RISCV;

    let rule = "programs-hardened";
    let system = |machine: u16, loader: &str, silent: bool| {
        let stack = (!silent).then_some(6);
        let program = Make {
            interpreter: Some(loader.to_string()),
            needed: vec!["libx.so.1".to_string()],
            ..Make::program(machine)
        };
        let library = Make {
            soname: Some("libx.so.1".to_string()),
            stack,
            ..Make::program(machine)
        };
        let little = Little::new();
        little
            .file("/usr/bin/tool", 0o755, program.bytes())
            .file("/usr/lib/libx.so.1", 0o644, library.bytes())
            .file("/usr/bin/silent", 0o755, Make { stack, ..program }.bytes());
        little
    };
    let (program, library) = ("/usr/bin/silent", "/usr/lib/libx.so.1");
    for (machine, loader, found) in [
        (
            X86_64,
            "/lib64/ld-linux-x86-64.so.2",
            vec![program, library],
        ),
        (X86, "/lib/ld-linux.so.2", vec![program, library]),
        (ARM, "/lib/ld-linux-armhf.so.3", vec![program, library]),
        (AARCH64, "/lib/ld-linux-aarch64.so.1", vec!["pass"]),
        (RISCV, "/lib/ld-linux-riscv64-lp64d.so.1", vec!["pass"]),
        // This one asks no library, and the program is the kernel's affair.
        (X86_64, "/lib/ld-musl-x86_64.so.1", vec![program]),
    ] {
        assert_eq!(says(&system(machine, loader, false), None, rule), ["pass"]);
        let little = system(machine, loader, true);
        assert_eq!(says(&little, None, rule), found, "{loader}");
    }
    let little = system(X86_64, "/lib64/ld-linux-x86-64.so.2", true);
    little.remove("/usr/bin/silent");
    let says_so = why(&little, rule);
    assert!(
        says_so.contains("does not say") && says_so.contains("glibc"),
        "{says_so}"
    );
    // A library that asks for one gets it from glibc, and not from musl.
    let asks = Make {
        stack: Some(7),
        ..super::library("libx.so.1")
    };
    for (loader, gets) in [
        ("/lib64/ld-linux-x86-64.so.2", true),
        ("/lib/ld-musl-x86_64.so.1", false),
    ] {
        let little = system(X86_64, loader, false);
        little.file(library, 0o644, asks.bytes());
        let rules = little.look(None);
        let found = &of(&rules, rule).findings;
        assert_eq!(found.len(), 1, "{loader}");
        assert_eq!(
            found[0]
                .why
                .contains("every program that starts with it gets one"),
            gets
        );
        assert_eq!(found[0].severity.is_none(), gets, "{loader}");
    }
}

/// Many programs are started by a script that says where their libraries are,
/// often put together while it runs. Where that leads nobody follows, and the
/// note names the scripts.
#[test]
fn a_script_that_says_where_libraries_are_is_named() {
    let rule = "library-paths-safe";
    let note = |little: &Little| {
        let rules = little.look(None);
        assert_eq!(of(&rules, rule).outcome, Outcome::Pass);
        of(&rules, rule).note.clone().unwrap_or_default()
    };
    let little = good();
    little
        .file(
            "/usr/bin/other",
            0o755,
            "#!/bin/sh\n# LD_LIBRARY_PATH=/x\ntrue\n",
        )
        .file(
            "/usr/share/x/text",
            0o644,
            "#!/bin/sh\nLD_LIBRARY_PATH=/x y\n",
        );
    assert!(!note(&little).contains("LD_"), "{}", note(&little));
    little
        .file(
            "/opt/app/start",
            0o755,
            "#!/bin/sh\nhere=$(dirname \"$0\")\n  export LD_LIBRARY_PATH=\"$here/lib\"\nexec \"$here/app\"\n",
        )
        .file("/usr/bin/app", 0o755, "#!/bin/sh\nLD_PRELOAD=/opt/x.so exec y\n");
    let says = note(&little);
    assert!(
        says.contains("2 scripts say") && says.contains("`/opt/app/start` and `/usr/bin/app`"),
        "{says}"
    );
}
