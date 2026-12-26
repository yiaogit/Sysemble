//! Files that are not everybody's.

use super::ways::with_first;
use super::*;

const RULE: &str = "sensitive-files-protected";

fn answer(little: &Little) -> RuleResult {
    let rules = little.look(Some(&declared()));
    of(&rules, RULE).clone()
}

/// What is wrong, as `row what`.
fn wrong(little: &Little) -> Vec<String> {
    let answer = answer(little);
    let one = |one: &crate::report::Finding| {
        format!("{} {}", one.row.as_deref().unwrap_or_default(), one.what)
    };
    answer.findings.iter().map(one).collect()
}

#[test]
fn nobody_else_changes_what_root_goes_by() {
    let little = good();
    little
        .file("/etc/crontab", 0o644, "")
        .file("/etc/cron.d/x", 0o644, "")
        .file("/etc/sudoers", 0o440, "")
        .file("/etc/ssh/sshd_config", 0o600, "")
        .file("/etc/apt/sources.list.d/a.sources", 0o644, "");
    let fine = answer(&little);
    assert_eq!(fine.outcome, Outcome::Pass, "{fine:?}");
    assert_eq!(
        fine.held,
        [
            "cron",
            "sudo",
            "startup",
            "ssh-settings",
            "package-sources",
            "programs",
            "homes"
        ]
    );
    // A group with somebody in it, a list, an owner, and at every start.
    little
        .owner("/etc/crontab", 0, 990)
        .mode("/etc/crontab", 0o664)
        .owner("/etc/cron.d", 990, 0)
        .list(
            "/etc/sudoers",
            &crate::facts::access::make(0o440, &[(true, 990, 6)], 6),
        )
        .mode("/etc/sudoers", 0o460)
        .owner("/etc/apt/sources.list.d/a.sources", 0, 990)
        .file("/usr/bin/systemd-tmpfiles", 0o755, linked().bytes())
        .file(
            "/etc/tmpfiles.d/x.conf",
            0o644,
            "z /etc/ssh/sshd_config 0666\n",
        );
    let found = [
        "cron /etc/cron.d",
        "cron /etc/crontab",
        "sudo /etc/sudoers",
        "ssh-settings /etc/tmpfiles.d/x.conf: /etc/ssh/sshd_config",
    ];
    assert_eq!(wrong(&little), found);
    assert!(answer(&little).findings[1]
        .why
        .contains("`www` can change it, by the group"));
}

#[test]
fn not_everybody_reads_what_is_secret() {
    let little = good();
    little
        .file("/etc/ssh/ssh_host_ed25519_key", 0o600, "")
        .file("/etc/wpa_supplicant/wlan0.conf", 0o640, "")
        .file("/boot/grub/grub.cfg", 0o644, "menuentry x")
        .file("/etc/NetworkManager/system-connections/a", 0o644, "")
        .mode("/etc/NetworkManager/system-connections", 0o700);
    assert_eq!(wrong(&little), Vec::<String>::new());
    little
        .mode("/etc/ssh/ssh_host_ed25519_key", 0o644)
        .mode("/etc/wpa_supplicant/wlan0.conf", 0o644)
        .file(
            "/boot/grub/grub.cfg",
            0o644,
            "password_pbkdf2 root grub.pbkdf2.sha512.1.A.B",
        )
        .mode("/etc/NetworkManager/system-connections", 0o755);
    let found = [
        "boot-loader /boot/grub/grub.cfg",
        "ssh-host-keys /etc/ssh/ssh_host_ed25519_key",
        "service-secrets /etc/NetworkManager/system-connections/a",
        "service-secrets /etc/wpa_supplicant/wlan0.conf",
    ];
    assert_eq!(wrong(&little), found);
}

#[test]
fn no_group_changes_programs_and_nobody_looks_into_a_home() {
    let little = good();
    little
        .owner("/usr/bin/tool", 0, 990)
        .mode("/usr/bin/tool", 0o775);
    assert_eq!(wrong(&little), ["programs /usr/bin/tool"]);
    // A group nobody is in.
    little.file("/etc/group", 0o644, "root:x:0:\nwww:x:990:\nstaff:x:50:\n");
    little.owner("/usr/bin/tool", 0, 50);
    assert_eq!(wrong(&little), Vec::<String>::new());
    let people = "root:x:0:0:root:/root:/bin/sh\nann:x:1000:1000::/home/ann:/bin/sh\n";
    little
        .file("/etc/passwd", 0o644, people)
        .dir("/home/ann", 0o755)
        .owner("/home/ann", 1000, 1000)
        .mode("/root", 0o755);
    assert_eq!(wrong(&little), ["homes /home/ann", "homes /root"]);
    little.mode("/root", 0o700).mode("/home/ann", 0o750);
    assert_eq!(wrong(&little), Vec::<String>::new());
    little.owner("/home/ann", 0, 0).mode("/home/ann", 0o770);
    assert_eq!(wrong(&little), ["homes /home/ann"]);
}

/// What the sentence says follows has to follow on this disk.
#[test]
fn what_follows_is_so_on_this_disk() {
    let says = |little: &Little, row: &str| {
        let findings = answer(little).findings;
        let mut found = findings
            .into_iter()
            .filter(|one| one.row.as_deref() == Some(row));
        found.next().map(|one| one.why)
    };
    const LIST: &str = "0000000000000000 D __per_cpu_start\nffffffff81000000 T _text\n";
    let little = with_first("busybox");
    // A few words where the list would be.
    little
        .file(
            "/boot/vmlinuz-6.12.1",
            0o644,
            crate::facts::kernel::make("6.12.1"),
        )
        .file(
            "/boot/System.map-6.12.1",
            0o644,
            "The real one is in a package of its own.\n",
        );
    assert_eq!(says(&little, "kernel-addresses"), None);
    little.file("/boot/System.map-6.12.1", 0o644, LIST);
    let why = says(&little, "kernel-addresses").unwrap();
    assert!(
        why.contains("when the kernel lies at the same place"),
        "{why}"
    );
    for (config, line, ends) in [
        (
            "CONFIG_RANDOMIZE_BASE=y",
            "quiet",
            "this one lies at another one each time.",
        ),
        ("CONFIG_RANDOMIZE_BASE=y", "nokaslr", "this one does."),
        (
            "# CONFIG_RANDOMIZE_BASE is not set",
            "quiet",
            "this one does.",
        ),
    ] {
        little
            .file(
                "/boot/config-6.12.1",
                0o644,
                format!("# Linux/x86 6.12.1 Kernel\nCONFIG_X86_64=y\n{config}\n"),
            )
            .file(
                "/boot/cmdline.txt",
                0o644,
                format!("root=/dev/sda2 {line}\n"),
            );
        let why = says(&little, "kernel-addresses").unwrap();
        assert!(why.ends_with(ends), "{config} {line}: {why}");
    }
    // Who may have jobs is another thing than what root's are.
    let little = with_first("busybox");
    little
        .file("/usr/sbin/cron", 0o755, linked().bytes())
        .file("/etc/cron.allow", 0o666, "");
    let why = says(&little, "cron").unwrap();
    assert!(why.contains("who may") && !why.contains("as root"), "{why}");
    // Nothing is there that would run them.
    little
        .remove("/etc/cron.allow")
        .file("/etc/cron.d/x", 0o666, "");
    let why = says(&little, "cron").unwrap();
    assert!(why.contains("run as root"), "{why}");
    little.remove("/usr/sbin/cron");
    let why = says(&little, "cron").unwrap();
    assert!(
        why.contains("nothing that reads it is on the disk"),
        "{why}"
    );
}

/// Whoever looks at a partition with FAT from outside gives its files the rights
/// that he sees there. In the system they have those of its table of mounts.
#[test]
fn rights_on_fat_are_those_of_the_mount() {
    const MAP: &str = "/boot/System.map-6.12.1";
    let little = with_first("busybox");
    little.file(MAP, 0o755, "ffffffff81000000 T _text\n").file(
        "/boot/extlinux/extlinux.conf",
        0o755,
        "x\n",
    );
    assert_eq!(with(&little, "sensitive-files-protected"), [MAP]);
    let mounted = |options: &str| {
        let line = format!("LABEL=boot /boot vfat {options} 0 2\n");
        little.file("/etc/fstab", 0o644, line);
        with(&little, "sensitive-files-protected")
    };
    assert_eq!(mounted("defaults"), [MAP]);
    assert_eq!(mounted("fmask=0022,dmask=0022"), [MAP]);
    for closed in [
        "umask=077",
        "umask=0077,uid=0,gid=0",
        "dmask=077",
        "fmask=0137",
    ] {
        assert_eq!(mounted(closed), ["pass"], "{closed}");
    }
    // Whose they are and who changes them stands there as well.
    let open = mounted("umask=000");
    assert!(
        open.contains(&"/boot/extlinux/extlinux.conf".to_string()),
        "{open:?}"
    );
    let of_www = mounted("uid=990");
    assert!(
        of_www.contains(&"/boot/extlinux/extlinux.conf".to_string()),
        "{of_www:?}"
    );
    // Another kind keeps what the disk has.
    little.file("/etc/fstab", 0o644, "LABEL=boot /boot ext4 umask=077 0 2\n");
    assert_eq!(with(&little, "sensitive-files-protected"), [MAP]);
}

/// What is followed when the system starts, at every login and by every program
/// that starts, and how names are looked up.
#[test]
fn nobody_else_changes_what_everything_else_goes_by() {
    for (row, path) in [
        ("startup", "/etc/systemd/system/x.service"),
        ("startup", "/etc/systemd/system/x.service.d/10-x.conf"),
        ("startup", "/etc/init.d/x"),
        ("startup", "/etc/rc.d/rc.local"),
        ("startup", "/etc/rc.local"),
        ("startup", "/etc/conf.d/x"),
        ("startup", "/etc/local.d/x.start"),
        ("startup", "/etc/runlevels/default/x"),
        ("startup", "/etc/default/x"),
        ("startup", "/etc/sysconfig/x"),
        ("startup", "/etc/udev/rules.d/x.rules"),
        ("startup", "/etc/tmpfiles.d/x.conf"),
        ("startup", "/etc/fstab"),
        ("startup", "/etc/network/interfaces"),
        ("startup", "/etc/hotplug.d/net/x"),
        ("login-shells", "/etc/environment"),
        ("login-shells", "/etc/profile"),
        ("login-shells", "/etc/profile.d/x.sh"),
        ("login-shells", "/etc/bash.bashrc"),
        ("login-shells", "/etc/bashrc"),
        ("login-shells", "/etc/zsh/zshrc"),
        ("library-settings", "/etc/ld.so.preload"),
        ("library-settings", "/etc/ld.so.cache"),
        ("library-settings", "/etc/ld.so.conf"),
        ("library-settings", "/etc/ld.so.conf.d/x.conf"),
        ("library-settings", "/etc/ld-musl-x86_64.path"),
        ("name-lookup", "/etc/hosts"),
        ("name-lookup", "/etc/resolv.conf"),
        ("name-lookup", "/etc/nsswitch.conf"),
        ("login-shells", "/etc/skel/.profile"),
        ("boot-loader", "/etc/grub.d/40_custom"),
        ("boot-loader", "/etc/kernel/cmdline"),
        ("ssh-settings", "/etc/hosts.equiv"),
        ("ssh-settings", "/etc/ssh/ssh_known_hosts"),
        ("ssh-settings", "/etc/ssh/ssh_config.d/x.conf"),
        ("ssh-settings", "/etc/dropbear/authorized_keys"),
        ("ssh-settings", "/etc/dropbear/initramfs/authorized_keys"),
        ("ssh-settings", "/etc/dropbear-initramfs/config"),
        ("protections", "/etc/login.defs"),
        ("package-sources", "/etc/pacman.conf"),
        ("package-sources", "/etc/zypp/repos.d/x.repo"),
        ("package-sources", "/etc/xbps.d/x.conf"),
        ("polkit", "/etc/polkit-1/rules.d/x.rules"),
        ("polkit", "/usr/share/polkit-1/rules.d/x.rules"),
        ("polkit", "/usr/share/polkit-1/actions/x.policy"),
        ("polkit", "/etc/polkit-1/localauthority/50-local.d/x.pkla"),
        (
            "polkit",
            "/var/lib/polkit-1/localauthority/50-local.d/x.pkla",
        ),
        ("cron", "/var/spool/cron/crontabs/root"),
        ("cron", "/var/spool/cron/root"),
    ] {
        let little = good();
        little.file(path, 0o664, "").owner(path, 0, 990);
        assert_eq!(wrong(&little), [format!("{row} {path}")]);
        little.owner(path, 0, 0);
        assert_eq!(wrong(&little), Vec::<String>::new(), "{path}");
    }
    // Whoever can put a link there says what is started.
    let little = good();
    little.dir("/etc/rc3.d", 0o775).owner("/etc/rc3.d", 0, 990);
    assert_eq!(wrong(&little), ["startup /etc/rc3.d"]);
}

/// Up to its release 121 polkit's own installation gives the directories of its
/// rules to the account it runs as, and nobody can be that one.
#[test]
fn polkits_own_account_may_change_its_rules() {
    let little = good();
    let place = "/usr/share/polkit-1/rules.d";
    let file = format!("{place}/50-default.rules");
    little
        .file(
            "/etc/passwd",
            0o644,
            "root:x:0:0::/root:/bin/sh\nwww:x:990:990::/srv/www:/bin/false\n\
             polkitd:x:989:989::/:/bin/false\n",
        )
        .file(
            "/etc/group",
            0o644,
            "root:x:0:\nwww:x:990:\npolkitd:x:989:\n",
        )
        .file(&file, 0o644, "")
        .mode(place, 0o700)
        .owner(place, 989, 0);
    assert_eq!(wrong(&little), Vec::<String>::new());
    little.mode(place, 0o770).owner(place, 0, 989);
    assert_eq!(wrong(&little), Vec::<String>::new());
    // Somebody else, and everybody.
    let found = [format!("polkit {place}")];
    little.owner(place, 0, 990);
    assert_eq!(wrong(&little), found);
    little.owner(place, 990, 0).mode(place, 0o700);
    assert_eq!(wrong(&little), found);
    little.owner(place, 989, 989).mode(place, 0o777);
    assert_eq!(wrong(&little), found);
    little.mode(place, 0o750).owner(&file, 990, 0);
    assert_eq!(wrong(&little), [format!("polkit {file}")]);
    // Nothing else is that account's.
    little.owner(&file, 0, 0);
    little
        .file("/etc/sudoers", 0o440, "")
        .owner("/etc/sudoers", 989, 0);
    assert_eq!(wrong(&little), ["sudo /etc/sudoers"]);
}

/// More files that services keep a secret in, and some that only may have one.
#[test]
fn not_everybody_reads_the_passwords_and_keys_of_services() {
    let one = format!("{}=", "k".repeat(43));
    let row = "service-secrets";
    let all = [
        (row, "/etc/security/opasswd", String::new()),
        (row, "/etc/samba/secrets.tdb", String::new()),
        (row, "/var/lib/samba/private/passdb.tdb", String::new()),
        (row, "/etc/cryptsetup-keys.d/root.key", String::new()),
        (
            row,
            "/etc/letsencrypt/archive/x/privkey1.pem",
            String::new(),
        ),
        (row, "/etc/kubernetes/pki/ca.key", String::new()),
        (row, "/etc/kubernetes/pki/etcd/ca.key", String::new()),
        (
            row,
            "/etc/kubernetes/admin.conf",
            "users:\n- user:\n    client-key-data: QUJD\n".into(),
        ),
        (
            row,
            "/etc/kubernetes/boot.conf",
            "    token: abcdef.0123456789abcdef\n".into(),
        ),
        (row, "/var/lib/systemd/credential.secret", String::new()),
        (row, "/var/lib/systemd/random-seed", "\u{1}\u{2}".into()),
        (row, "/etc/urandom.seed", "\u{1}\u{2}".into()),
        (row, "/etc/pki/tls/private/localhost.key", String::new()),
        (
            "ssh-host-keys",
            "/etc/dropbear/initramfs/dropbear_rsa_host_key",
            String::new(),
        ),
        (row, "/etc/credstore/db", String::new()),
        (row, "/etc/mysql/debian.cnf", String::new()),
        (
            row,
            "/etc/netplan/50.yaml",
            "  \"home\":\n    password: \"x y\"\n".into(),
        ),
        (
            row,
            "/etc/netplan/51.yaml",
            "    auth: {key-management: psk, password: x}\n".into(),
        ),
        (
            row,
            "/etc/netplan/52.yaml",
            format!("    mode: wireguard\n    key: {one}\n"),
        ),
        (
            row,
            "/etc/network/interfaces",
            "iface w inet dhcp\n  wpa-psk 0123abcd\n".into(),
        ),
        (
            "boot-loader",
            "/boot/grub2/user.cfg",
            "GRUB2_PASSWORD=grub.pbkdf2.sha512.1.A.B\n".into(),
        ),
        (
            "boot-loader",
            "/boot/grub/custom.cfg",
            "set superusers=root\n  password root x\n".into(),
        ),
    ];
    for (row, path, says) in &all {
        let little = good();
        little.file(path, 0o644, says);
        assert_eq!(wrong(&little), [format!("{row} {path}")]);
        // A group is how a service gets to read it.
        little.mode(path, 0o640);
        assert_eq!(wrong(&little), Vec::<String>::new(), "{path}");
    }
    // Nothing of that kind is in these.
    let little = good();
    little
        .file(
            "/etc/netplan/01.yaml",
            0o644,
            "network:\n  version: 2\n  # password: x\n  key: 7\n",
        )
        .file(
            "/etc/kubernetes/kubelet.conf",
            0o644,
            "    client-key: /var/lib/k/pem\n    token:\n",
        )
        .file(
            "/etc/network/interfaces",
            0o644,
            "auto lo\niface lo inet loopback\n",
        )
        .file("/var/lib/samba/private/krb5.conf", 0o644, "[libdefaults]\n")
        .file(
            "/boot/grub/grub.cfg",
            0o644,
            "# password root x\nmenuentry x\n",
        );
    assert_eq!(wrong(&little), Vec::<String>::new());
}

/// The key of an encrypted disk is where its table says, as long as somebody
/// goes by the table.
#[test]
fn a_key_that_a_table_of_disks_names_is_a_secret() {
    const KEY: &str = "/etc/otter.key";
    const GENERATORS: &str = "/usr/lib/systemd/system-generators";
    let system = |files: &[(&str, &str)]| {
        let little = super::startup::with_systemd();
        for table in ["fstab", "cryptsetup", "integritysetup"] {
            let path = format!("{GENERATORS}/systemd-{table}-generator");
            little.file(&path, 0o755, linked().bytes());
        }
        little.file(KEY, 0o644, "x\n");
        for (path, says) in files {
            little.file(path, 0o644, says);
        }
        little
    };
    let found = |little: &Little| {
        let rules = little.look(None);
        let findings = &of(&rules, RULE).findings;
        findings.iter().any(|one| one.what == KEY)
    };
    for (table, line, is_named) in [
        ("crypttab", "x UUID=1 /etc/otter.key luks", true),
        ("crypttab", "x UUID=1 /etc/otter.key luks,nofail", true),
        ("crypttab", "x UUID=1 /etc/otter.key noauto", true),
        ("integritytab", "x /dev/vda2 /etc/otter.key", true),
        ("crypttab", "# x UUID=1 /etc/otter.key luks", false),
        (
            "crypttab",
            "x UUID=1 none luks,header=/etc/otter.key",
            false,
        ),
        // This one is on another disk.
        ("crypttab", "x UUID=1 /etc/otter.key:UUID=2 luks", false),
        ("crypttab", "x UUID=1 /dev/urandom swap", false),
        ("veritytab", "x UUID=1 UUID=2 1f", false),
    ] {
        let little = system(&[(&format!("/etc/{table}"), &format!("{line}\n"))]);
        assert_eq!(found(&little), is_named, "{table}: {line}");
        little.mode(KEY, 0o600);
        assert!(!found(&little), "{table}: {line}");
    }
    // Without systemd's program nobody reads the table.
    let little = system(&[("/etc/crypttab", "x UUID=1 /etc/otter.key luks\n")]);
    little.remove(&format!("{GENERATORS}/systemd-cryptsetup-generator"));
    assert!(!found(&little));
    // OpenRC's script has a file of its own.
    for (says, is_named) in [
        ("target=x\nsource='/dev/vda2'\nkey='/etc/otter.key'\n", true),
        ("target=x\nkey=/etc/otter.key:gpg\n", true),
        ("# key='/etc/otter.key'\n", false),
        (
            "target=x\nkey='/etc/otter.key'\nremdev='/dev/sdb1'\n",
            false,
        ),
        (
            "target=x\nremdev=/dev/sdb1\nkey=/a\ntarget=y\nkey=/etc/otter.key\n",
            true,
        ),
    ] {
        let little = good();
        little
            .file("/etc/init.d/dmcrypt", 0o755, "#!/sbin/openrc-run\n")
            .file("/etc/conf.d/dmcrypt", 0o644, says)
            .file(KEY, 0o644, "x\n");
        assert_eq!(found(&little), is_named, "{says}");
    }
}

const UNREAD: &str = "; nothing that reads it is on the disk now.";

/// What is said of one file or directory.
fn said_of(little: &Little, what: &str) -> String {
    let findings = answer(little).findings;
    let found = findings.into_iter().find(|one| one.what == what);
    found.unwrap_or_else(|| panic!("{what}")).why
}

/// [`good`] with a file that everybody can change.
fn open_to_all(path: &str, says: &str) -> Little {
    let little = good();
    little.file(path, 0o666, says);
    little
}

/// Not every file of a kind is read by the same program, and one that is not on
/// the disk reads none.
#[test]
fn whether_anything_reads_a_file_goes_by_the_file() {
    let polkitd = "/usr/lib/polkit-1/polkitd";
    for (path, program) in [
        ("/etc/zsh/zshrc", "/usr/bin/zsh"),
        ("/etc/zprofile", "/usr/bin/zsh"),
        ("/etc/csh.cshrc", "/usr/bin/tcsh"),
        ("/etc/fish/config.fish", "/usr/bin/fish"),
        ("/etc/bash.bashrc", "/usr/bin/bash"),
        (
            "/etc/environment",
            "/usr/lib/x86_64-linux-gnu/security/pam_env.so",
        ),
        ("/etc/polkit-1/rules.d/x.rules", polkitd),
        (
            "/etc/polkit-1/localauthority/50-local.d/x.pkla",
            "/usr/bin/pkla-check-authorization",
        ),
        (
            "/var/lib/polkit-1/localauthority/50-local.d/x.pkla",
            "/usr/lib/policykit-1/polkitd",
        ),
        ("/etc/dropbear/authorized_keys", "/usr/sbin/dropbear"),
        ("/etc/ssh/ssh_config", "/usr/bin/ssh"),
        ("/etc/ssh/sshd_config", "/usr/sbin/sshd"),
        (
            "/etc/crontab",
            "/usr/lib/systemd/system-generators/systemd-crontab-generator",
        ),
        (
            "/etc/update-motd.d/10-x",
            "/usr/lib/x86_64-linux-gnu/security/pam_motd.so",
        ),
    ] {
        let little = open_to_all(path, "x\n");
        assert!(said_of(&little, path).ends_with(UNREAD), "{path}");
        // A script that starts it is not the program.
        little.file(
            &format!("/etc/init.d/{}", program.rsplit('/').next().unwrap()),
            0o755,
            "#!/bin/sh\n",
        );
        assert!(said_of(&little, path).ends_with(UNREAD), "{path}");
        let mode = if program.ends_with(".so") {
            0o644
        } else {
            0o755
        };
        little.file(program, mode, linked().bytes());
        let why = said_of(&little, path);
        assert!(!why.contains("nothing that reads it"), "{path}: {why}");
    }
    let path = "/etc/polkit-1/localauthority/50-local.d/x.pkla";
    let little = open_to_all(path, "x\n");
    little.file(polkitd, 0o755, linked().bytes());
    assert!(said_of(&little, path).ends_with(UNREAD));
}

/// These name machines whose people get in without a password, where the server
/// takes such a word at all.
#[test]
fn a_list_of_trusted_machines_counts_where_somebody_goes_by_it() {
    let nobody = "nothing here lets a machine in by it now.";
    for (config, path, is_read) in [
        ("UsePAM yes\n", "/etc/hosts.equiv", false),
        ("HostbasedAuthentication yes\n", "/etc/hosts.equiv", true),
        (
            "HostbasedAuthentication yes\n",
            "/etc/ssh/shosts.equiv",
            true,
        ),
        (
            "Match User a\n HostbasedAuthentication yes\n",
            "/etc/hosts.equiv",
            true,
        ),
        (
            "HostbasedAuthentication no\n",
            "/etc/ssh/shosts.equiv",
            false,
        ),
    ] {
        let little = with_ssh(config);
        little.file(path, 0o666, "x\n");
        let why = said_of(&little, path);
        assert_eq!(!why.ends_with(nobody), is_read, "{config}: {path}: {why}");
        little.file("/usr/sbin/in.rshd", 0o755, linked().bytes());
        let is_read = is_read || path == "/etc/hosts.equiv";
        let why = said_of(&little, path);
        assert_eq!(!why.ends_with(nobody), is_read, "{config}: {path}: {why}");
    }
}

/// A key the server does not use makes nobody this machine, but for those who
/// know it by that key.
#[test]
fn a_key_that_the_server_does_not_use_is_told_from_its_own() {
    const OTHERS: &str = "The SSH server uses others, as it is set up";
    let key = |kind: &str| format!("/etc/ssh/ssh_host_{kind}_key");
    let little = with_ssh("UsePAM yes\n");
    for kind in ["rsa", "ecdsa", "ed25519", "dsa"] {
        little.file(&key(kind), 0o644, "x\n");
        let is_used = kind != "dsa";
        let why = said_of(&little, &key(kind));
        assert_eq!(!why.contains(OTHERS), is_used, "{kind}: {why}");
        assert_eq!(why.contains("OpenSSH itself no longer uses"), is_used);
    }
    let named = format!("HostKey {}\n", key("dsa"));
    little.file("/etc/ssh/sshd_config", 0o600, named);
    for kind in ["rsa", "ecdsa", "ed25519", "dsa"] {
        let why = said_of(&little, &key(kind));
        assert_eq!(!why.contains(OTHERS), kind == "dsa", "{kind}: {why}");
    }
}

/// Each kind of loader has files of its own, and one of them goes by its list of
/// places only when that is made anew.
#[test]
fn where_libraries_are_looked_for_goes_by_the_loader() {
    let (list, musls) = ("/etc/ld.so.conf", "/etc/ld-musl-x86_64.path");
    let with_loader = |loader: &str| {
        let little = Little::new();
        let program = crate::elf::make::Make {
            interpreter: Some(loader.to_string()),
            ..crate::elf::make::Make::program(X86_64)
        };
        little
            .file("/usr/bin/x", 0o755, program.bytes())
            .file(list, 0o666, "/usr/lib\n")
            .file("/etc/ld.so.preload", 0o666, "\n")
            .file(musls, 0o666, "/lib\n");
        little
    };
    let glibc = with_loader("/lib64/ld-linux-x86-64.so.2");
    let why = said_of(&glibc, list);
    assert!(why.ends_with("once `ldconfig` has run again."), "{why}");
    let why = said_of(&glibc, "/etc/ld.so.preload");
    assert!(why.ends_with("also in those of root."), "{why}");
    assert!(said_of(&glibc, musls).ends_with(UNREAD));
    let musl = with_loader("/lib/ld-musl-x86_64.so.1");
    assert!(said_of(&musl, list).ends_with(UNREAD));
    assert!(said_of(&musl, "/etc/ld.so.preload").ends_with(UNREAD));
    let why = said_of(&musl, musls);
    assert!(why.ends_with("also in those of root."), "{why}");
    // Where no program can be read nobody knows what loads them.
    musl.file("/usr/bin/x", 0o755, "x");
    assert!(!said_of(&musl, list).ends_with(UNREAD));
}

/// Some files only have a few settings in them. What a script of the start reads
/// in is run by it, whatever it was meant for.
#[test]
fn not_every_file_of_the_start_does_what_somebody_wants() {
    const ALL: &str = "has it do whatever he wants as root at the next start.";
    const A_SAY: &str = "has a say in how the system starts";
    let (keyboard, more) = ("/etc/default/keyboard", "/etc/default/more");
    let little = open_to_all(keyboard, "XKBLAYOUT=es\n");
    little.file(more, 0o666, "A=1\n");
    for path in [keyboard, more] {
        let why = said_of(&little, path);
        assert!(why.contains(A_SAY) && !why.contains(ALL), "{path}: {why}");
    }
    little.file("/etc/init.d/rcS", 0o755, "#!/bin/sh\n. /etc/default/more\n");
    assert!(said_of(&little, keyboard).contains(A_SAY));
    assert!(said_of(&little, more).contains(ALL));
    // Whoever can change the directory puts another file in its place.
    little.mode("/etc/default", 0o777);
    assert!(said_of(&little, "/etc/default").contains(ALL));
    for path in ["/etc/systemd/system/x.service", "/etc/fstab"] {
        let why = said_of(&open_to_all(path, "# x\n"), path);
        assert!(why.contains(ALL), "{path}: {why}");
    }
    let conf = "/etc/systemd/logind.conf";
    assert!(said_of(&open_to_all(conf, "# x\n"), conf).contains(A_SAY));
}

/// What a login goes by, and what the ones that come later begin with.
#[test]
fn what_is_for_everybody_is_told_from_what_is_for_those_to_come() {
    for (path, says) in [
        ("/etc/profile", "run by whoever logs in next, also by root."),
        (
            "/etc/skel/.bashrc",
            "run by every account that is made from now on.",
        ),
        ("/etc/skel/.face", "begins with what he puts there."),
        ("/etc/issue", "also when it asks them for something."),
    ] {
        let why = said_of(&open_to_all(path, "x\n"), path);
        assert!(why.ends_with(says), "{path}: {why}");
    }
    let little = open_to_all("/etc/environment", "LANG=C\n");
    let why = said_of(&little, "/etc/environment");
    assert!(
        why.contains("with some of them which code they run"),
        "{why}"
    );
    let hook = "/etc/update-motd.d/10-x";
    let why = said_of(&open_to_all(hook, "#!/bin/sh\n"), hook);
    assert!(
        why.contains("run as root as soon as somebody logs in"),
        "{why}"
    );
    assert!(!why.contains("People believe"), "{why}");
}

/// Red Hat's settings ask for a password that another file may have, and have
/// none themselves.
#[test]
fn a_password_of_the_loader_is_one_that_stands_there() {
    const MENU: &str = "/boot/grub2/grub.cfg";
    let program = "if [ -f ${prefix}/user.cfg ]; then\n  source ${prefix}/user.cfg\n\
                   if [ -n \"${GRUB2_PASSWORD}\" ]; then\n set superusers=\"root\"\n\
                   password_pbkdf2 root ${GRUB2_PASSWORD}\n fi\nfi\n";
    let little = good();
    little.file(MENU, 0o644, program);
    assert_eq!(wrong(&little), Vec::<String>::new());
    little.file(MENU, 0o644, "password root ${ITS}\n");
    assert_eq!(wrong(&little), Vec::<String>::new());
    little.file(MENU, 0o666, program);
    let why = said_of(&little, MENU);
    assert!(
        why.ends_with("starts the system without its protections."),
        "{why}"
    );
    for says in [
        "password_pbkdf2 root grub.pbkdf2.sha512.1.A.B\n",
        "password root x\n",
    ] {
        little.file(MENU, 0o644, says);
        let why = said_of(&little, MENU);
        assert!(
            why.contains("Everybody can read it") && why.contains("password there"),
            "{why}"
        );
    }
}

/// GRUB's manual and the scripts that write its menu show how such a line looks.
#[test]
fn an_example_of_a_password_of_the_loader_is_none() {
    const SCRIPT: &str = "/etc/grub.d/40_custom";
    let begins = "#!/bin/sh\nexec tail -n +3 $0\n";
    let hash = "0123456789ABCDEF".repeat(8);
    for (says, is_one) in [
        (
            "#password_pbkdf2 root grub.pbkdf2.sha512.10000.biglongstring",
            false,
        ),
        (
            "#password_pbkdf2 root grub.pbkdf2.sha512.10000.<salt>.<hash>",
            false,
        ),
        (
            "# password_pbkdf2 root grub.pbkdf2.sha512.10000.AB.CD",
            false,
        ),
        ("# grub.pbkdf2 and superusers: see the manual", false),
        ("#password root secret", false),
        (
            "password_pbkdf2 root grub.pbkdf2.sha512.10000.${salt}.${hash}",
            false,
        ),
        ("password_pbkdf2 root grub.pbkdf2.sha512.10000.@.@", true),
        (
            "  password_pbkdf2 root \"grub.pbkdf2.sha512.10000.@.@\"",
            true,
        ),
        // Somebody took it out of use, and can have it elsewhere still.
        ("#password_pbkdf2 root grub.pbkdf2.sha512.10000.@.@", true),
        ("password root secret", true),
    ] {
        let little = good();
        let says = says.replace('@', &hash);
        little.file(SCRIPT, 0o755, format!("{begins}{says}\n"));
        assert_eq!(!wrong(&little).is_empty(), is_one, "{says}");
    }
}

/// An open door is not yet an open drawer.
#[test]
fn what_is_in_an_open_home_may_be_shut_away() {
    let little = good();
    let why = |mode: u32, owner: u32| {
        little.mode("/root", mode).owner("/root", owner, 0);
        said_of(&little, "/root")
    };
    let open = why(0o755, 0);
    assert!(
        open.contains("Everybody gets into it") && open.contains("unless the program that wrote"),
        "{open}"
    );
    let names = why(0o744, 0);
    assert!(
        names.contains("the names of what is in it") && !names.contains("keys"),
        "{names}"
    );
    let anothers = why(0o700, 990);
    assert!(anothers.contains("whose home it is not"), "{anothers}");
    assert!(!anothers.contains("by everybody"), "{anothers}");
}
