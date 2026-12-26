//! What came of looking at real systems of other makers: each of these was
//! wrong on one of them.

use super::*;

const ORIGIN: &str = "every-file-has-an-origin";
const SECRETS: &str = "no-secrets-on-disk";
const PRIVILEGED: &str = "privileged-programs-accounted-for";

fn key(name: &str) -> String {
    format!(
        "-----BEGIN {name}-----\n{}\n-----END {name}-----\n",
        ["MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7VJTUt9Us8cKj"; 6].join("\n")
    )
}

/// apk and opkg keep their lists where programs and libraries are.
#[test]
fn a_package_managers_own_files_have_an_origin() {
    let little = good();
    let installed = "P:musl\nV:1.2.5-r9\nF:lib\nR:libc.so.6\nR:ld-linux-x86-64.so.2\n\n";
    little
        .file("/lib/apk/db/installed", 0o644, installed)
        .file("/lib/apk/db/triggers", 0o644, "x")
        .file("/lib/apk/db/scripts.tar.gz", 0o644, "x");
    let strays = |little: &Little| {
        let mut strays = says(little, None, ORIGIN);
        strays.retain(|path| path.contains("/db") || path.contains("opkg"));
        strays
    };
    assert_eq!(strays(&little), Vec::<String>::new());
    // A program is none of its lists, wherever it hides.
    little.file("/lib/apk/db/x", 0o755, linked().bytes());
    assert_eq!(strays(&little), ["/lib/apk/db/x"]);
    // opkg keeps the scripts of its packages beside the lists.
    little
        .remove("/lib/apk/db/x")
        .file(
            "/usr/lib/opkg/status",
            0o644,
            "Package: a\nVersion: 1\nStatus: install ok installed\n\n",
        )
        .file("/usr/lib/opkg/info/a.list", 0o644, "/usr/bin/tool\n")
        .file("/usr/lib/opkg/info/a.postinst", 0o755, "#!/bin/sh\n");
    assert_eq!(strays(&little), Vec::<String>::new());
}

/// A key that every copy of a package shares is the worst kind of one, and one
/// line in a package's list hid any key.
#[test]
fn a_key_that_a_package_brings_is_found() {
    let little = good();
    little
        .file("/usr/lib/site/server.key", 0o600, key("RSA PRIVATE KEY"))
        .file("/lib/apk/db/installed", 0o644, "P:site\nV:1\n\n");
    let without = why(&little, SECRETS);
    let installed = "P:site\nV:1\nF:usr/lib/site\nR:server.key\n\n";
    little.file("/lib/apk/db/installed", 0o644, installed);
    assert_eq!(with(&little, SECRETS), ["/usr/lib/site/server.key"]);
    let of_a_package = why(&little, SECRETS);
    assert!(!without.contains("package") && of_a_package.contains("every system with"));
    // How grave it is does not go by what somebody wrote into that list.
    let severity = |little: &Little| {
        let rules = little.look(Some(&declared()));
        of(&rules, SECRETS).findings[0].severity
    };
    assert_eq!(severity(&little), None);
    // An example that is there to be read, and one in a program, which may only
    // test itself with it.
    little.remove("/usr/lib/site/server.key").file(
        "/usr/share/doc/site/examples/server.key",
        0o644,
        key("RSA PRIVATE KEY"),
    );
    assert_eq!(severity(&little), Some(crate::catalogue::Severity::Low));
    assert!(why(&little, SECRETS).contains("example"));
    let mut program = linked().bytes();
    program.extend(key("RSA PRIVATE KEY").into_bytes());
    little
        .remove("/usr/share/doc/site/examples/server.key")
        .file("/usr/bin/signs", 0o755, program);
    assert_eq!(severity(&little), Some(crate::catalogue::Severity::Medium));
}

/// "Whoever starts it" is nobody where nobody gets in: root's home, and the
/// layers containers are made of.
#[test]
fn a_program_nobody_gets_to_gives_nobody_anything() {
    let severity = |little: &Little| {
        let rules = little.look(Some(&declared()));
        let rule = of(&rules, PRIVILEGED);
        assert_eq!(rule.findings.len(), 1, "{rule:?}");
        (rule.findings[0].severity, rule.findings[0].why.clone())
    };
    let little = good();
    little
        .file("/var/lib/app/parts/a/su", 0o4755, "x")
        .mode("/var/lib/app", 0o710);
    let (low, why) = severity(&little);
    assert_eq!(low, Some(crate::catalogue::Severity::Low));
    assert!(
        why.contains("nobody but root gets into `/var/lib/app`"),
        "{why}"
    );
    // Somebody does.
    little.owner("/var/lib/app", 0, 990);
    let (grave, why) = severity(&little);
    assert_eq!(grave, None);
    assert!(why.contains("`www`"), "{why}");
    little.mode("/var/lib/app", 0o755);
    assert_eq!(severity(&little).0, None);
}

/// Some systems make `/etc` when they start for the first time.
#[test]
fn a_disk_without_accounts_does_not_say_who_there_is() {
    let little = good();
    little.remove("/etc").file("/usr/lib/sysimage/x", 0o644, "");
    let system = declared();
    for empty in [false, true] {
        if empty {
            little.dir("/etc", 0o755);
        }
        for rule in [
            "accounts-as-declared",
            "one-root-account",
            "no-empty-password",
            "password-login-as-declared",
            "password-hash-strong",
            "account-files-protected",
            "login-keys-as-declared",
            "every-owner-exists",
        ] {
            assert_eq!(
                says(&little, Some(&system), rule),
                ["not_answered"],
                "{rule}"
            );
        }
    }
}

/// Fedora keeps the configuration of its kernel in two places.
#[test]
fn one_kernel_is_one_kernel() {
    let little = good();
    let config = "# Linux/arm64 6.12.1 Kernel Configuration\nCONFIG_ARM64=y\nCONFIG_MODULES=y\n\
                  # CONFIG_GCC_PLUGIN_STACKLEAK is not set\n";
    little
        .file("/lib/modules/6.12.1/kernel/a.ko.xz", 0o644, "x")
        .file("/lib/modules/6.12.1/vmlinuz", 0o644, vec![1; 70 * 1024])
        .file("/lib/modules/6.12.1/config", 0o644, config)
        .file("/boot/config-6.12.1", 0o644, config);
    let settings = |little: &Little| {
        let rules = little.look(Some(&declared()));
        of(&rules, "kernel-settings").clone()
    };
    let why = |settings: &RuleResult, row: &str| {
        let one = settings.findings.iter().find(|one| one.what == row);
        one.unwrap().why.clone()
    };
    let once = settings(&little);
    // By the name it had then: today's came with 6.17.
    let erase = why(&once, "CONFIG_KSTACK_ERASE");
    assert_eq!(erase.matches("is not set").count(), 1, "{erase}");
    assert!(
        erase.contains("`CONFIG_GCC_PLUGIN_STACKLEAK` is not set"),
        "{erase}"
    );
    assert!(!once.note.unwrap_or_default().contains("configured"));
    // Two that do not say the same: which one is true?
    little.file(
        "/boot/config-6.12.1",
        0o644,
        format!("{config}CONFIG_BUG=y\n"),
    );
    let note = settings(&little).note.unwrap();
    assert!(
        note.contains("/boot/config-6.12.1") && note.contains("not the same"),
        "{note}"
    );
}

/// `sync` and `halt` are accounts for one command at the login. Locked, nobody
/// is them; an account without a shell is what a service runs as.
#[test]
fn an_account_nobody_can_be_is_nobody() {
    let little = good();
    let people = "root:x:0:0:root:/root:/bin/sh\nsync:x:5:0::/sbin:/bin/sync\n\
                  halt:x:7:0::/sbin:/sbin/halt\nwww:x:990:990::/srv/www:/bin/false\n";
    little
        .file("/etc/passwd", 0o644, people)
        .file(
            "/etc/shadow",
            0o600,
            "root:!::::::\nsync:!::::::\nhalt:*::::::\nwww:!::::::\n",
        )
        .mode("/etc/init.d/rcS", 0o775);
    let rule = "system-files-owned-by-root";
    assert_eq!(with(&little, rule), ["pass"]);
    // One that lets somebody in, and a service's.
    little.file(
        "/etc/shadow",
        0o600,
        "root:!::::::\nsync:::::::\nhalt:*::::::\nwww:!::::::\n",
    );
    assert_eq!(with(&little, rule), ["/etc/init.d/rcS"]);
    let locked = "root:!::::::\nsync:!::::::\nhalt:*::::::\nwww:!::::::\n";
    little
        .file("/etc/shadow", 0o600, locked)
        .owner("/etc/init.d/rcS", 0, 990);
    assert_eq!(with(&little, rule), ["/etc/init.d/rcS"]);
}
