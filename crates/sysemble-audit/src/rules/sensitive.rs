//! Files that are not everybody's: what root goes by, which nobody else may
//! change, and what is secret, which not everybody may read. One row for each
//! kind of thing, and only when the system has such a thing.

use std::collections::BTreeMap;

use super::files::{from_the_start, seen_whole};
use super::table::{row, verdict, Answer, Row};
use super::{disks, kernel_build, Verdict};
use crate::catalogue::Severity;
use crate::facts::access::{Others, State, READ, START, WRITE};
use crate::facts::loader::command;
use crate::facts::Facts;
use crate::text::shown;
use crate::tree::{name, tell, within, Entry, Found};

const SETTINGS_MAX: u64 = 16 * 1024 * 1024;

/// What is asked of each file.
enum Asked {
    /// Nobody but root can change it.
    Kept,
    /// Nobody but root and this account, as which the program runs that goes by
    /// it.
    KeptBy(&'static str),
    /// Not everybody can read it.
    Secret,
    /// The second, when what is in it is what it is called.
    SecretIf(fn(&[u8]) -> bool),
    /// The first, and the second as soon as this is so of what is in it.
    SecretWith(fn(&[u8]) -> bool),
    /// No group and no access list gives anybody the right to change it. For
    /// what other rules go through: whose it is, and what everybody can change.
    OfNoGroup,
    /// Nobody but its owner changes anything in it, and others cannot look into
    /// it.
    Home,
}

/// A place, and what has to be so of what is in a file there.
type When = (&'static str, fn(&[u8]) -> bool);

/// How a path begins, and the programs that go by what is there. Of several the
/// first counts.
type Readers = (&'static str, &'static [&'static str]);

const SSHD: &[&str] = &["sshd", "sshd.pam", "sshd.krb5"];
/// Since polkit 0.106 the older kind of rules is read by a program of its own.
/// Debian had 0.105 for many years more, in a directory of that name.
const PKLA: &[&str] = &["pkla-check-authorization", "policykit-1/polkitd"];
const ZSH: &[&str] = &["zsh"];

pub(crate) struct Kind {
    pub row: Row,
    asked: Asked,
    /// Where, as patterns. One that ends with a slash is about everything below
    /// that directory too.
    places: &'static [&'static str],
    /// More places, for the files of which this is so.
    when: &'static [When],
    /// The programs that go by it, where nothing comes of it without them.
    read_by: &'static [Readers],
}

const fn kind(row: Row, asked: Asked, places: &'static [&'static str]) -> Kind {
    Kind {
        row,
        asked,
        places,
        when: &[],
        read_by: &[],
    }
}

impl Kind {
    const fn when(mut self, places: &'static [When]) -> Kind {
        self.when = places;
        self
    }

    const fn read_by(mut self, readers: &'static [Readers]) -> Kind {
        self.read_by = readers;
        self
    }
}

#[rustfmt::skip]
pub(crate) const TABLE: &[Kind] = &[
    kind(row!("cron", High,
        "Nobody but root can change what is started by the clock",
        "Whoever can has his own commands run as root, unless cron passes over the file because of that.",
        [nist "AC-6(1)", nist "CM-5(6)", cis "3.3", cra "(2)(f)", etsi "MI-PRIV"],
        ["file_groupowner_crontab", "file_owner_crontab", "file_permissions_crontab",
         "file_groupowner_cron_d", "file_owner_cron_d", "file_permissions_cron_d",
         "file_groupowner_cron_hourly", "file_owner_cron_hourly", "file_permissions_cron_hourly",
         "file_groupowner_cron_daily", "file_owner_cron_daily", "file_permissions_cron_daily",
         "file_groupowner_cron_weekly", "file_owner_cron_weekly", "file_permissions_cron_weekly",
         "file_groupowner_cron_monthly", "file_owner_cron_monthly", "file_permissions_cron_monthly",
         "file_groupowner_cron_yearly", "file_owner_cron_yearly", "file_permissions_cron_yearly",
         "file_groupowner_cron_allow", "file_owner_cron_allow", "file_permissions_cron_allow",
         "file_groupowner_cron_deny", "file_owner_cron_deny",
         "file_groupowner_at_allow", "file_owner_at_allow", "file_permissions_at_allow",
         "file_groupowner_at_deny", "file_owner_at_deny", "file_permissions_at_deny"]),
        Asked::Kept,
        &["/etc/crontab", "/etc/anacrontab", "/etc/cron.d/", "/etc/cron.hourly/", "/etc/cron.daily/",
          "/etc/cron.weekly/", "/etc/cron.monthly/", "/etc/cron.yearly/", "/etc/periodic/",
          "/etc/cron.allow", "/etc/cron.deny", "/etc/at.allow", "/etc/at.deny",
          "/etc/crontabs/", "/var/spool/cron", "/var/spool/cron/root", "/var/spool/cron/crontabs/root"])
        // The last one makes units for systemd out of them.
        .read_by(&[("", &["cron", "crond", "anacron", "fcron", "dcron", "atd", "systemd-crontab-generator"])]),
    kind(row!("sudo", High,
        "Nobody but root can change who may do things as root",
        "Whoever can gives himself that right, unless sudo or doas passes over the file because of that: then nobody has it any more.",
        [nist "AC-6(1)", nist "CM-5(6)", cis "5.4", cra "(2)(f)", etsi "MI-PRIV"],
        ["file_groupowner_etc_sudoers", "file_owner_etc_sudoers", "file_permissions_etc_sudoers",
         "directory_groupowner_etc_sudoersd", "directory_owner_etc_sudoersd", "directory_permissions_etc_sudoersd"]),
        Asked::Kept, &["/etc/sudoers", "/etc/sudoers.d/", "/etc/doas.conf", "/etc/doas.d/"])
        .read_by(&[("", &["sudo", "sudo-rs", "doas", "opendoas"])]),
    // Up to 121 polkit's own installation gave the rules to its account; since
    // then they are root's.
    kind(row!("polkit", High,
        "Nobody but root and polkit's own account can change whom polkit lets do things as root",
        "Whoever can gives himself that right.",
        [nist "AC-6(1)", nist "CM-5(6)", cis "5.4", cra "(2)(f)", etsi "MI-PRIV"], []),
        Asked::KeptBy("polkitd"),
        &["/etc/polkit-1/", "/usr/local/share/polkit-1/rules.d/", "/usr/share/polkit-1/rules.d/",
          "/usr/share/polkit-1/actions/",
          "/var/lib/polkit-1/localauthority/"])
        .read_by(&[("/etc/polkit-1/localauthority", PKLA), ("/var/lib/polkit-1/localauthority", PKLA),
                   ("", &["polkitd"])]),
    kind(row!("startup", High,
        "Nobody but root can change what the system follows when it starts",
        "Whoever changes one that the system still reads has it do whatever he wants as root at the next start.",
        [nist "AC-6(1)", nist "CM-5(6)", cis "3.3", cra "(2)(f)", etsi "MI-PRIV"], []),
        Asked::Kept,
        &["/etc/systemd/", "/etc/init.d/", "/etc/rc.d/", "/etc/rc?.d/", "/etc/rc.local", "/etc/rc.common",
          "/etc/inittab", "/etc/conf.d/", "/etc/local.d/", "/etc/runlevels/", "/etc/default/", "/etc/sysconfig/",
          "/etc/udev/rules.d/", "/etc/tmpfiles.d/", "/etc/fstab", "/etc/network/", "/etc/hotplug.d/",
          "/etc/rc.button/", "/etc/uci-defaults/"]),
    kind(row!("login-shells", High,
        "Nobody but root can change what the shell of everybody goes by",
        "Whoever can has his own commands run by whoever logs in next, also by root.",
        [nist "AC-6(1)", nist "CM-5(6)", cis "3.3", cra "(2)(f)", etsi "MI-PRIV"], []),
        Asked::Kept,
        &["/etc/environment", "/etc/environment.d/", "/etc/profile", "/etc/profile.d/", "/etc/bash.bashrc",
          "/etc/bashrc", "/etc/zsh/", "/etc/zshenv", "/etc/zprofile", "/etc/zshrc", "/etc/zlogin",
          "/etc/csh.cshrc", "/etc/csh.login", "/etc/fish/", "/etc/skel/"])
        .read_by(&[("/etc/environment", &["pam_env.so", "30-systemd-environment-d-generator"]), ("/etc/bash", &["bash"]),
                   ("/etc/zsh", ZSH), ("/etc/zprofile", ZSH), ("/etc/zlogin", ZSH), ("/etc/csh", &["csh", "tcsh"]),
                   ("/etc/fish", &["fish"])]),
    kind(row!("library-settings", High,
        "Nobody but root can change where programs look for libraries, and what is loaded into every one of them",
        "Whoever can has his own code run in every program that starts, also in those of root.",
        [nist "CM-5(6)", nist "AC-6(1)", cis "3.3", cra "(2)(f)", etsi "MI-PRIV"], []),
        Asked::Kept,
        &["/etc/ld.so.preload", "/etc/ld.so.cache", "/etc/ld.so.conf", "/etc/ld.so.conf.d/", "/etc/ld-musl-*.path"]),
    kind(row!("name-lookup", Medium,
        "Nobody but root can change how names are looked up",
        "Whoever can leads programs that ask for a machine by its name to one of his.",
        [nist "AC-6(1)", nist "CM-5(6)", cis "3.3", cra "(2)(f)"], []),
        Asked::Kept,
        &["/etc/hosts", "/etc/resolv.conf", "/etc/nsswitch.conf"]),
    kind(row!("boot-loader", Medium,
        "Nobody but root can change what the boot loader starts, or read its password where it has one",
        "Whoever can starts the system without its protections, or tries out guesses at the password.",
        [nist "AC-6(1)", nist "CM-6(a)", cis "3.3", cra "(2)(f)"],
        ["file_groupowner_grub2_cfg", "file_owner_grub2_cfg", "file_permissions_grub2_cfg",
         "file_groupowner_user_cfg", "file_owner_user_cfg", "file_permissions_user_cfg",
         "file_groupowner_efi_grub2_cfg", "file_owner_efi_grub2_cfg", "file_permissions_efi_grub2_cfg",
         "file_groupowner_efi_user_cfg", "file_owner_efi_user_cfg", "file_permissions_efi_user_cfg",
         "file_groupowner_boot_grub2", "file_owner_boot_grub2", "file_permissions_boot_grub2"]),
        Asked::SecretWith(has_a_loaders_password),
        &["/boot/grub", "/boot/grub2", "/boot/grub*/*.cfg", "/boot/grub*/grubenv",
          "/boot/efi/EFI/*/*.cfg", "/boot/loader/", "/boot/extlinux/", "/boot/*.txt",
          "/etc/grub.d/", "/etc/kernel/"]),
    kind(row!("ssh-settings", High,
        "Nobody but root can change the settings of SSH, the public keys of this machine and which machines are trusted",
        "Whoever can lets himself in, or has people trust a machine that is not the one they mean.",
        [nist "AC-6(1)", nist "AC-17", cis "3.3", cra "(2)(f)", etsi "MI-ACCS"],
        ["file_groupowner_sshd_config", "file_owner_sshd_config", "file_permissions_sshd_config",
         "directory_groupowner_sshd_config_d", "directory_owner_sshd_config_d", "directory_permissions_sshd_config_d",
         "file_groupowner_sshd_drop_in_config", "file_owner_sshd_drop_in_config", "file_permissions_sshd_drop_in_config",
         "file_groupowner_etc_sysconfig_sshd", "file_owner_etc_sysconfig_sshd", "file_permissions_etc_sysconfig_sshd",
         "file_groupownership_sshd_pub_key", "file_ownership_sshd_pub_key", "file_permissions_sshd_pub_key"]),
        Asked::Kept,
        &["/etc/ssh/sshd_config", "/etc/ssh/sshd_config.d/", "/etc/ssh/*_key.pub", "/etc/sysconfig/sshd",
          "/etc/default/ssh", "/etc/config/dropbear", "/etc/dropbear/", "/etc/dropbear-initramfs/",
          "/etc/hosts.equiv", "/etc/ssh/shosts.equiv", "/etc/ssh/ssh_known_hosts", "/etc/ssh/ssh_config",
          "/etc/ssh/ssh_config.d/"])
        .read_by(&[("/etc/dropbear", &["dropbear"]), ("/etc/config/dropbear", &["dropbear"]), ("/etc/ssh/ssh_known", &["ssh"]),
                   ("/etc/ssh/ssh_config", &["ssh"]), ("", SSHD)]),
    kind(row!("ssh-host-keys", High,
        "Not everybody can read the private keys of the SSH server",
        "Whoever has one can pretend to be this machine, and OpenSSH itself no longer uses one that others can read.",
        [nist "AC-17", nist "SC-12", cis "3.3", cra "(2)(e)", etsi "MI-CRED"],
        ["file_groupownership_sshd_private_key", "file_ownership_sshd_private_key"]),
        Asked::Secret,
        &["/etc/ssh/*_key", "/etc/dropbear/*_host_key", "/etc/dropbear/initramfs/*_host_key",
          "/etc/dropbear-initramfs/*_host_key"])
        .read_by(&[("/etc/dropbear", &["dropbear"]), ("", SSHD)]),
    kind(row!("service-secrets", High,
        "Not everybody can read the files services keep their passwords, keys and seeds of random numbers in",
        "Whatever is kept there can be read by any program on the system, and with it by whoever gets one of them to do something for him.",
        [nist "IA-5(6)", nist "AC-3", cis "3.3", cra "(2)(e)", etsi "MI-CRED"],
        ["file_groupowner_etc_chrony_keys", "file_owner_etc_chrony_keys", "file_permissions_etc_chrony_keys",
         "file_groupowner_etc_ipsec_secrets", "file_owner_etc_ipsec_secrets", "file_permissions_etc_ipsec_secrets",
         "directory_groupowner_apt_auth_conf_d", "directory_owner_apt_auth_conf_d", "directory_permissions_apt_auth_conf_d",
         "file_groupowner_apt_auth_conf_d", "file_owner_apt_auth_conf_d", "file_permissions_apt_auth_conf_d"]),
        Asked::Secret,
        &["/etc/NetworkManager/system-connections/*", "/etc/apt/auth.conf", "/etc/apt/auth.conf.d/*",
          "/etc/chrony.keys", "/etc/chrony/chrony.keys", "/etc/config/wireless", "/etc/hostapd/*.conf",
          "/etc/ipsec.secrets", "/etc/krb5.keytab", "/etc/ppp/*-secrets", "/etc/ssl/private/*",
          "/etc/pki/tls/private/*",
          "/etc/sssd/sssd.conf", "/etc/wireguard/*.conf", "/etc/wpa_supplicant/*.conf",
          "/etc/wpa_supplicant.conf", "/etc/security/opasswd", "/etc/security/opasswd.old",
          "/etc/samba/*.tdb", "/var/lib/samba/private/*.tdb", "/var/lib/samba/private/*.ldb",
          "/var/lib/samba/private/*.keytab", "/etc/cryptsetup-keys.d/*", "/etc/letsencrypt/live/*/privkey*.pem",
          "/etc/letsencrypt/archive/*/privkey*.pem", "/etc/kubernetes/pki/*.key", "/etc/kubernetes/pki/etcd/*.key",
          "/var/lib/systemd/credential.secret", "/etc/credstore/*", "/etc/mysql/debian.cnf",
          "/var/lib/systemd/random-seed", "/var/lib/urandom/random-seed", "/var/lib/seedrng/seed.*credit",
          "/etc/urandom.seed"])
        // These are for everybody to read as long as there is no password and no key in them.
        .when(&[("/etc/netplan/*.yaml", has_a_secret), ("/etc/kubernetes/*.conf", has_a_secret),
                ("/etc/network/interfaces", has_a_secret), ("/etc/network/interfaces.d/*", has_a_secret)]),
    kind(row!("package-sources", High,
        "Nobody but root can change where packages come from and which keys they are checked with",
        "Whoever can has a say in what the next update installs, or in what is run along with it.",
        [nist "CM-5(6)", nist "SI-7", cis "2.6", cra "(2)(f)", etsi "MI-PRIV"],
        ["directory_groupowner_apt_sources_list_d", "directory_owner_apt_sources_list_d", "directory_permissions_apt_sources_list_d",
         "file_groupowner_apt_sources_list_d", "file_owner_apt_sources_list_d", "file_permissions_apt_sources_list_d",
         "directory_groupowner_apt_trusted_gpg_d", "directory_owner_apt_trusted_gpg_d", "directory_permissions_apt_trusted_gpg_d",
         "directory_groupowner_usr_share_keyrings", "directory_owner_usr_share_keyrings", "directory_permissions_usr_share_keyrings",
         "file_groupowner_apt_gpg_keys", "file_owner_apt_gpg_keys", "file_permissions_apt_gpg_keys"]),
        Asked::Kept,
        &["/etc/apt/", "/usr/share/keyrings/", "/etc/yum.conf", "/etc/dnf/", "/etc/yum.repos.d/",
          "/etc/pki/rpm-gpg/", "/etc/apk/", "/etc/opkg.conf", "/etc/opkg/", "/etc/zypp/", "/etc/pacman.conf", "/etc/pacman.d/", "/etc/xbps.d/", "/var/db/xbps/keys/", "/etc/portage/", "/etc/nix/nix.conf"]),
    kind(row!("protections", Medium,
        "Nobody but root can change the settings of the firewall, the kernel, logins and the audit",
        "Whoever can switches them off for the next start, where the system reads the file.",
        [nist "AC-6(1)", nist "CM-5(6)", cis "3.3", cra "(2)(f)"],
        ["directory_groupowner_etc_iptables", "directory_owner_etc_iptables", "directory_permissions_etc_iptables",
         "directory_groupowner_etc_nftables", "directory_owner_etc_nftables", "directory_permissions_etc_nftables",
         "directory_groupowner_etc_ipsecd", "directory_owner_etc_ipsecd", "directory_permissions_etc_ipsecd",
         "directory_groupowner_etc_selinux", "directory_owner_etc_selinux", "directory_permissions_etc_selinux",
         "directory_groupowner_etc_sysctld", "directory_owner_etc_sysctld", "directory_permissions_etc_sysctld",
         "file_groupowner_etc_crypttab", "file_owner_etc_crypttab", "file_permissions_etc_crypttab",
         "file_groupowner_etc_hosts_allow", "file_owner_etc_hosts_allow", "file_permissions_etc_hosts_allow",
         "file_groupowner_etc_hosts_deny", "file_owner_etc_hosts_deny", "file_permissions_etc_hosts_deny",
         "file_groupowner_etc_ipsec_conf", "file_owner_etc_ipsec_conf", "file_permissions_etc_ipsec_conf",
         "file_groupowner_etc_sestatus_conf", "file_owner_etc_sestatus_conf", "file_permissions_etc_sestatus_conf",
         "file_groupowner_etc_shells", "file_owner_etc_shells", "file_permissions_etc_shells",
         "file_groupownership_audit_configuration", "file_ownership_audit_configuration", "file_permissions_audit_configuration",
         "file_permissions_etc_audit_auditd", "file_permissions_etc_audit_rules", "file_permissions_etc_audit_rulesd"]),
        Asked::Kept,
        &["/etc/iptables/", "/etc/nftables.conf", "/etc/nftables/", "/etc/firewalld/", "/etc/config/firewall",
          "/etc/ipsec.conf", "/etc/ipsec.d/", "/etc/selinux/", "/etc/apparmor.d/", "/etc/sysctl.conf",
          "/etc/sysctl.d/", "/etc/modprobe.d/", "/etc/crypttab", "/etc/hosts.allow", "/etc/hosts.deny",
          "/etc/sestatus.conf", "/etc/shells", "/etc/pam.d/", "/etc/security/", "/etc/audit/",
          "/etc/login.defs"]),
    kind(row!("login-messages", Low,
        "Nobody but root can change what is shown before and after a login",
        "People believe what they read there, also when it asks them for something.",
        [nist "AC-8", nist "AC-6(1)", cis "3.3"],
        ["file_groupowner_etc_issue", "file_owner_etc_issue", "file_permissions_etc_issue",
         "file_groupowner_etc_issue_net", "file_owner_etc_issue_net", "file_permissions_etc_issue_net",
         "file_groupowner_etc_motd", "file_owner_etc_motd", "file_permissions_etc_motd"]),
        Asked::Kept, &["/etc/issue", "/etc/issue.net", "/etc/issue.d/", "/etc/motd", "/etc/motd.d/", "/etc/update-motd.d/"])
        .read_by(&[("/etc/update-motd.d", &["pam_motd.so"])]),
    kind(row!("kernel-addresses", Low,
        "Not everybody can read the list of the kernel's addresses",
        "An attack reads there how far apart the parts of the kernel lie, and where each one is when the kernel lies at the same place at every start.",
        [nist "CM-6(a)", cis "3.3", cra "(2)(j)"],
        ["file_groupowner_systemmap", "file_owner_systemmap", "file_permissions_systemmap"]),
        Asked::SecretIf(has_addresses), &["/boot/System.map*", "/usr/lib/modules/*/System.map"]),
    kind(row!("programs", High,
        "No group and no access list lets anybody but root change programs and libraries",
        "Whoever can puts his own code into what others start.",
        [nist "CM-5(6)", nist "AC-6(1)", cis "3.3", cra "(2)(f)", etsi "MI-PRIV"],
        ["file_permissions_binary_dirs", "dir_permissions_binary_dirs", "dir_groupownership_binary_dirs",
         "file_permissions_library_dirs", "dir_permissions_library_dirs", "dir_group_ownership_library_dirs",
         "file_permissions_system_commands_dirs", "file_groupownership_system_commands_dirs",
         "dir_system_commands_group_root_owned", "root_permissions_syslibrary_files"]),
        Asked::OfNoGroup,
        &["/bin/", "/sbin/", "/lib/", "/lib32/", "/lib64/", "/usr/bin/", "/usr/sbin/", "/usr/lib/", "/usr/lib32/",
          "/usr/lib64/", "/usr/libexec/", "/usr/local/bin/", "/usr/local/sbin/", "/usr/local/lib/"]),
    kind(row!("homes", Medium,
        "Nobody but their owners can change what is in the homes of people, and others cannot look into them",
        "Keys, passwords and what somebody typed are kept there.",
        [nist "AC-6(1)", nist "AC-3", cis "3.3", cra "(2)(e)", etsi "MI-ISO-4"],
        ["file_permissions_home_directories", "file_ownership_home_directories"]),
        Asked::Home, &[]),
];

/// `ffffffff81000000 T _text`: one line of them is enough. Some packages put a
/// file with another text in its place.
fn has_addresses(bytes: &[u8]) -> bool {
    let is_one = |line: &[u8]| {
        let parts: Vec<&[u8]> = line.split(|b| *b == b' ').collect();
        let [address, [_], name] = parts[..] else {
            return false;
        };
        let digits = address.iter().all(u8::is_ascii_hexdigit);
        digits && matches!(address.len(), 8 | 16) && !name.is_empty()
    };
    bytes.split(|b| *b == b'\n').any(is_one)
}

/// `password_pbkdf2 root grub.pbkdf2.…`, `password root <as it is>`. Red Hat's
/// has the first without a password: `password_pbkdf2 root ${GRUB2_PASSWORD}`,
/// for the one that another file may have. An example in a comment has some word
/// where the hash would be.
fn has_a_loaders_password(bytes: &[u8]) -> bool {
    let plain = |line: &[u8]| {
        let words = line.split(u8::is_ascii_whitespace);
        let words: Vec<&[u8]> = words.filter(|word| !word.is_empty()).collect();
        matches!(words[..], [b"password", _, says, ..] if !says.contains(&b'$'))
    };
    bytes.split(|b| *b == b'\n').any(|line| {
        // One of its length can be guessed at, wherever it stands.
        let least = match line.trim_ascii_start().starts_with(b"#") {
            true => 32,
            false => 1,
        };
        plain(line) || has_a_loaders_hash(line, least)
    })
}

/// `grub.pbkdf2.sha512.10000.<salt>.<hash>`: how often it was hashed, and two
/// numbers of at least so many digits.
fn has_a_loaders_hash(line: &[u8], least: usize) -> bool {
    const HASHED: &[u8] = b"grub.pbkdf2.";
    let mut places = line.windows(HASHED.len()).enumerate();
    places.any(|(at, word)| {
        let mut parts = line[at..].split(|b| *b == b'.').skip(3);
        let mut digits = |is_one: fn(&u8) -> bool| {
            let part = parts.next().unwrap_or_default();
            part.iter().take_while(|b| is_one(b)).count()
        };
        word == HASHED
            && digits(u8::is_ascii_digit) > 0
            && digits(u8::is_ascii_hexdigit) >= least
            && digits(u8::is_ascii_hexdigit) >= least
    })
}

/// A line with a password or a key in it: `password: x`, `wpa-psk x`,
/// `auth: {key-management: psk, password: x}`.
fn has_a_secret(bytes: &[u8]) -> bool {
    const NAMES: &[&[u8]] = &[
        b"client-key-data",
        b"passphrase",
        b"password",
        b"private",
        b"shared",
        b"token",
        b"wireless-key",
        b"wpa-psk",
    ];
    let bare = |mut text: &[u8]| -> Vec<u8> {
        let around = |b: &u8| b.is_ascii_whitespace() || b"\"':-".contains(b);
        while let Some((_, rest)) = text.split_first().filter(|(first, _)| around(first)) {
            text = rest;
        }
        while let Some((_, rest)) = text.split_last().filter(|(last, _)| around(last)) {
            text = rest;
        }
        text.to_vec()
    };
    let lines = bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii);
    let lines = lines.filter(|line| !line.starts_with(b"#"));
    let mut parts = lines.flat_map(|line| line.split(|b| b"{},".contains(b)));
    parts.any(|part| {
        let part = bare(part);
        let end = part
            .iter()
            .position(|b| *b == b':' || b.is_ascii_whitespace());
        let Some((name, value)) = end.map(|end| (bare(&part[..end]), bare(&part[end..]))) else {
            return false;
        };
        // For a tunnel `key` can also be a number that is no secret.
        let of_wireguard = name == b"key" && value.len() == 44 && value.ends_with(b"=");
        !value.is_empty() && (of_wireguard || NAMES.contains(&&name[..]))
    })
}

/// What somebody else can do with one of them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Can {
    Change,
    Read,
    /// For a directory: only see the names of what is in it.
    See,
}

/// Which programs are on the disk, as far as somebody asked: that goes through
/// everything there is.
type There = BTreeMap<&'static str, bool>;

/// Whether a program is on the disk that is called like this, wherever that is.
/// One that starts something of the same name lies in `/etc`.
fn is_there(facts: &Facts, called: &'static str, there: &mut There) -> bool {
    *there.entry(called).or_insert_with(|| {
        let end = format!("/{called}").into_bytes();
        let is_one = |entry: &Entry| {
            let starts = entry.meta.starts() || entry.meta.is_file() && end.ends_with(b".so");
            starts && entry.path.ends_with(&end) && !within(&entry.path, b"/etc")
        };
        command(facts.tree, called.as_bytes()).is_some() || facts.walk.entries.iter().any(is_one)
    })
}

/// Whether a program here is brought into memory by musl's loader, or by another
/// one.
fn has_a_loader(facts: &Facts, of_musl: bool, there: &mut There) -> bool {
    let called = if of_musl { "ld-musl-" } else { "ld.so" };
    *there.entry(called).or_insert_with(|| {
        let mut loaders = facts
            .elves()
            .filter_map(|(.., elf)| elf.interpreter.as_ref());
        loaders.any(|loader| name(loader).starts_with(b"ld-musl-") == of_musl)
    })
}

/// Why nothing comes of one of these files as the system is now.
fn goes_unread(facts: &Facts, kind: &Kind, path: &[u8], there: &mut There) -> Option<&'static str> {
    const NOTHING: &str = "nothing that reads it is on the disk now";
    if [&b"/etc/hosts.equiv"[..], b"/etc/ssh/shosts.equiv"].contains(&path) {
        const KEYS: [&str; 1] = ["hostbasedauthentication"];
        let by_ssh = facts.ssh.open_ssh.as_ref().is_some_and(|server| {
            matches!(server.config, Found::Unread(_))
                || server.value(KEYS[0]).is_some_and(|line| line.is("yes"))
                || server.for_some(&KEYS).any(|line| line.is("yes"))
        });
        let mut older = ["in.rlogind", "in.rshd", "rlogind", "rshd"].into_iter();
        let by_others = path == b"/etc/hosts.equiv" && older.any(|one| is_there(facts, one, there));
        return (!by_ssh && !by_others).then_some("nothing here lets a machine in by it now");
    }
    // Two kinds of loaders, and each has files of its own. Which there are the
    // programs say, where any can be read.
    if kind.row.id == "library-settings" {
        let of_musl = path.starts_with(b"/etc/ld-musl-");
        let is_known = facts.elves().next().is_some();
        return (is_known && !has_a_loader(facts, of_musl, there)).then_some(NOTHING);
    }
    let mut readers = kind.read_by.iter();
    let (_, programs) = readers.find(|(begins, _)| path.starts_with(begins.as_bytes()))?;
    let is_read = programs.iter().any(|one| is_there(facts, one, there));
    (!is_read).then_some(NOTHING)
}

/// Whether the settings of the SSH server name other keys and not this one. Where
/// they name none it looks for these three.
fn is_no_key_of_the_server(facts: &Facts, path: &[u8]) -> bool {
    const USUAL: [&str; 3] = ["rsa", "ecdsa", "ed25519"];
    let Some(server) = &facts.ssh.open_ssh else {
        return false;
    };
    if matches!(server.config, Found::Unread(_)) || !within(path, b"/etc/ssh") {
        return false;
    }
    let named: Vec<&Vec<u8>> = server
        .all("hostkey")
        .filter_map(|line| line.values.first())
        .collect();
    let is_it = |other: &[u8]| facts.tree.resolve(other).is_ok_and(|real| real == path);
    match named.is_empty() {
        true => !USUAL
            .iter()
            .any(|kind| is_it(format!("/etc/ssh/ssh_host_{kind}_key").as_bytes())),
        false => !named.into_iter().any(|key| is_it(key)),
    }
}

/// What follows for whoever is made anew: a shell runs some of these files, and
/// into the directory somebody can put one.
fn for_new_accounts(path: &[u8]) -> &'static str {
    const RUN: &[&[u8]] = &[
        b"skel",
        b".profile",
        b".bashrc",
        b".bash_profile",
        b".bash_login",
        b".bash_logout",
        b".zshrc",
        b".zshenv",
        b".zprofile",
        b".zlogin",
        b".cshrc",
        b".tcshrc",
        b".login",
        b".kshrc",
        b".mkshrc",
    ];
    match RUN.contains(&name(path)) {
        true => "Whoever can has his own commands run by every account that is made from now on.",
        false => "Every account that is made from now on begins with what he puts there.",
    }
}

/// What the start does with one of the files that say how the system starts.
fn at_the_next_start(facts: &Facts, path: &[u8]) -> Option<&'static str> {
    // Many of these only have a few settings in them: for a keyboard, or for how
    // long something is kept.
    const SETTINGS: [&[u8]; 4] = [
        b"/etc/default",
        b"/etc/sysconfig",
        b"/etc/conf.d",
        b"/etc/systemd",
    ];
    let startup = &facts.startup;
    let decides = &startup.decides;
    let called = &facts.tree.called(path)[..];
    // Whoever can change a directory can put another file in the place of one.
    let below = || [path, b"/"].concat()..;
    let is_in = |one: Option<&Vec<u8>>| one.is_some_and(|one| within(one, path));
    let is_followed = startup.by_root.contains(path)
        || startup.scripts.contains(path)
        || decides.contains_key(path)
        || is_in(startup.by_root.range(below()).next())
        || is_in(startup.scripts.range(below()).next())
        || is_in(decides.range(below()).next().map(|(one, _)| one));
    let units = [&b"/etc/systemd/system"[..], b"/etc/systemd/user"];
    let has_units = called == b"/etc/systemd" || units.iter().any(|place| within(called, place));
    let has_settings = SETTINGS.iter().any(|place| within(called, place)) && !has_units;
    match (is_followed, has_settings) {
        (true, _) => Some("Whoever can has it do whatever he wants as root at the next start."),
        (_, true) => Some(
            "Whoever can has a say in how the system starts, as far as anything goes by it then.",
        ),
        _ => None,
    }
}

/// What follows on this disk when one of them is open.
fn follows(facts: &Facts, kind: &Kind, path: &[u8], can: Can, there: &mut There) -> String {
    let called = &facts.tree.called(path)[..];
    let below = |place: &str| within(called, place.as_bytes());
    let why = match kind.row.id {
        "cron" if path.ends_with(b".allow") || path.ends_with(b".deny") => {
            return "Whoever can decides who may have commands run by the clock.".to_string();
        }
        "kernel-addresses" => {
            let and = |more: &str| format!("{}; {more}.", kind.row.why.trim_end_matches('.'));
            return match kernel_build::one(facts, "CONFIG_RANDOMIZE_BASE") {
                Answer::Holds => and("this one lies at another one each time"),
                Answer::Fails(_) => and("this one does"),
                _ => kind.row.why.to_string(),
            };
        }
        "startup" => at_the_next_start(facts, path),
        "login-shells" if below("/etc/skel") => Some(for_new_accounts(path)),
        "login-shells" if called.starts_with(b"/etc/environment") => Some(
            "Whoever can chooses the variables that everybody's programs start with, and with some \
             of them which code they run.",
        ),
        "library-settings" if called.starts_with(b"/etc/ld.so.conf") => Some(
            "Whoever can has his own code run in every program that starts, once `ldconfig` has \
             run again.",
        ),
        "boot-loader" if can == Can::Read => {
            Some("Whoever can finds the password there, or what to try guesses at it on.")
        }
        "boot-loader" => Some("Whoever can starts the system without its protections."),
        "login-messages" if below("/etc/update-motd.d") => Some(
            "Whoever can has his own commands run as root as soon as somebody logs in.",
        ),
        "ssh-host-keys" if is_no_key_of_the_server(facts, path) => Some(
            "The SSH server uses others, as it is set up: whoever has this one can pretend to be \
             this machine only to those who know it by this key.",
        ),
        "homes" if can == Can::Read => Some(
            "What people leave open there can be read by everybody: keys and passwords, too, \
             unless the program that wrote them shut them away.",
        ),
        "homes" if can == Can::See => Some("They tell what somebody has and works on."),
        _ => None,
    };
    let why = why.unwrap_or(kind.row.why);
    match goes_unread(facts, kind, path, there) {
        Some(more) => format!("{}; {more}.", why.trim_end_matches('.')),
        None => why.to_string(),
    }
}

/// Without a finding, and why that is no defect:
/// * a file that is not there;
/// * a file in the place of the kernel's list that has no addresses in it, and
///   settings of the network and of a cluster with no password and no key;
/// * a right of a group nobody is in, or of an account nobody can be;
/// * for secrets: a group that may read them, for services read their keys that
///   way; and a file in a directory not everybody gets into;
/// * for programs: what belongs to somebody else or is open to everybody. Two
///   other rules go through these.
pub(crate) fn protected(facts: &Facts) -> Verdict {
    let mut unsure = Vec::new();
    let answers: Vec<(&Row, Answer)> = TABLE
        .iter()
        .map(|kind| (&kind.row, answer(facts, kind, &mut unsure)))
        .collect();
    let nothing = "The system has none of these files in `/etc`, `/boot` and where programs are.";
    let verdict = verdict(answers, Severity::High, nothing).without(&unsure);
    seen_whole(facts, from_the_start(facts, verdict))
}

/// The entries of the walk that a row is about, by their numbers.
fn entries(facts: &Facts, kind: &Kind, unsure: &mut Vec<String>) -> Vec<usize> {
    let all = &facts.walk.entries;
    let mut found = Vec::new();
    if matches!(kind.asked, Asked::Home) {
        let accounts = facts.accounts.all().iter();
        let people = accounts.filter(|one| one.uid == 0 || one.uid >= 1000);
        let homes = people.filter_map(|one| facts.tree.directory(&one.home));
        // The home of `nobody` and the like is no home.
        let homes = homes.filter(|home| facts.tree.is_in(home, &["/home", "/root"]));
        found.extend(homes.filter_map(|home| facts.walk.find(&home)));
    }
    for (place, is_so) in kind.when {
        for path in facts.tree.glob(place.as_bytes(), unsure) {
            let real = facts.tree.resolve(&path).ok();
            let Some(index) = real.and_then(|real| facts.walk.find(&real)) else {
                continue;
            };
            let says = facts.tree.says(&all[index].path, SETTINGS_MAX, unsure);
            found.extend(says.filter(|says| is_so(says)).map(|_| index));
        }
    }
    for place in kind.places {
        let below = place.strip_suffix('/');
        for path in facts.tree.glob(below.unwrap_or(place).as_bytes(), unsure) {
            let real = facts.tree.resolve(&path).ok();
            let Some(first) = real.and_then(|real| facts.walk.find(&real)) else {
                continue;
            };
            found.push(first);
            if below.is_none() || !all[first].meta.is_directory() {
                continue;
            }
            // With what links in it lead to, where that goes by their names.
            let led = facts.tree.led_to_from(&path).into_iter();
            let led = led.filter_map(|real| facts.walk.find(&real));
            for start in std::iter::once(first).chain(led) {
                let inside = |entry: &&Entry| within(&entry.path, &all[start].path);
                let many = all[start..].iter().take_while(inside).count();
                found.extend(start..start + many);
            }
        }
    }
    if kind.row.id == "service-secrets" {
        // Where the key of an encrypted disk is, only its table says.
        let keys = disks::keys(facts, unsure).into_iter();
        let keys = keys.filter_map(|key| facts.tree.resolve(&key).ok());
        found.extend(keys.filter_map(|key| facts.walk.find(&key)));
    }
    found.sort_unstable();
    found.dedup();
    // Whose a link is does not matter, and what it leads to is asked by itself.
    found.retain(|index| all[*index].meta.is_file() || all[*index].meta.is_directory());
    found
}

fn answer(facts: &Facts, kind: &Kind, unsure: &mut Vec<String>) -> Answer {
    let entries = entries(facts, kind, unsure);
    if entries.is_empty() {
        return Answer::NotHere;
    }
    let (mut wrong, mut there) = (Vec::new(), There::new());
    let mut sure = true;
    for index in entries {
        let path = &facts.walk.entries[index].path;
        let at_start = facts.at_start.of(path).map(|made| made.state());
        let mut said = Vec::new();
        for state in [facts.state(index)].into_iter().chain(at_start) {
            let why = match asked(facts, kind, &state) {
                Ok(why) => why,
                Err(why) => {
                    tell(unsure, why);
                    sure = false;
                    continue;
                }
            };
            if let Some((can, why)) = why.filter(|(_, why)| !said.contains(why)) {
                let more = follows(facts, kind, path, can, &mut there);
                let whole = state.since(format!("{why} {more}"));
                wrong.push((state.place(shown(path)), whole));
                said.push(why);
            }
        }
    }
    match (wrong.is_empty(), sure) {
        (false, _) => Answer::Fails(wrong),
        (true, true) => Answer::Holds,
        (true, false) => Answer::CannotTell,
    }
}

/// What is wrong with one of them, as a sentence, and what somebody else can do
/// with it.
fn asked(facts: &Facts, kind: &Kind, state: &State) -> Result<Option<(Can, String)>, String> {
    let mode = state.meta.mode;
    let sentence = |others: Others, can: &str| match others {
        Others::Nobody => Ok(None),
        Others::These(who) => {
            let who = who.can(can);
            let says = format!(
                "{}{} (mode {mode:04o}).",
                who[..1].to_uppercase(),
                &who[1..]
            );
            Ok(Some((Can::Change, says)))
        }
        Others::CannotTell(why) => Err(why),
    };
    let everybody_reads = || {
        let file = state.meta.is_file() && state.reachable && state.given(READ).everybody;
        let says = format!("Everybody can read it (mode {mode:04o}).");
        file.then_some((Can::Read, says))
    };
    match kind.asked {
        Asked::Kept => sentence(facts.others_can_write(state), "change it"),
        Asked::KeptBy(account) => {
            let mut state = state.clone();
            if facts.accounts.number_of(true, account) == Some(state.meta.uid) {
                state.meta.uid = 0;
            }
            let group = facts.accounts.members(state.meta.gid);
            if state.list.is_none() && group.iter().all(|one| *one == account) {
                state.meta.mode &= !0o020;
            }
            sentence(facts.others_can_write(&state), "change it")
        }
        Asked::Secret => Ok(everybody_reads()),
        Asked::SecretIf(is_so) => {
            let Some(why) = everybody_reads() else {
                return Ok(None);
            };
            let mut head = vec![0; 64 * 1024];
            let read = |file: crate::tree::Reading| file.read_at(&mut head, 0);
            match facts.tree.open(state.path).and_then(read) {
                Ok(length) => Ok(is_so(&head[..length]).then_some(why)),
                Err(error) => Err(format!("`{}` cannot be read: {error}", shown(state.path))),
            }
        }
        Asked::SecretWith(is_so) => {
            if let Some(why) = sentence(facts.others_can_write(state), "change it")? {
                return Ok(Some(why));
            }
            match everybody_reads() {
                None => Ok(None),
                Some(why) => match facts.tree.read(state.path, SETTINGS_MAX) {
                    Found::There(bytes) => Ok(is_so(&bytes).then_some(why)),
                    Found::Unread(why) => Err(why),
                    Found::Absent => Ok(None),
                },
            }
        }
        Asked::OfNoGroup => {
            if state.meta.uid != 0 || state.given(WRITE).everybody {
                return Ok(None);
            }
            sentence(facts.others_can_write(state), "change it")
        }
        Asked::Home => {
            let given = [READ, WRITE, START].map(|right| state.given(right));
            if given[2].everybody {
                let says = format!("Everybody gets into it (mode {mode:04o}).");
                return Ok(Some((Can::Read, says)));
            }
            if given[0].everybody {
                let says = format!("Everybody sees the names of what is in it (mode {mode:04o}).");
                return Ok(Some((Can::See, says)));
            }
            // His own group is his as well: often he is the only one in it.
            let owner = facts.accounts.names_of(state.meta.uid);
            let group = facts.accounts.members(state.meta.gid);
            let others = group.iter().any(|name| !owner.contains(name));
            let whose = facts.accounts.all().iter().any(|one| {
                one.uid == state.meta.uid
                    && facts.tree.directory(&one.home).as_deref() == Some(state.path)
            });
            let says = if !whose {
                let owner = facts.accounts.call_user(state.meta.uid);
                Some(format!("It belongs to {owner}, whose home it is not."))
            } else if others && given[1].group {
                let group = facts.accounts.call_group(state.meta.gid);
                Some(format!(
                    "The group {group} can change what is in it (mode {mode:04o})."
                ))
            } else {
                None
            };
            Ok(says.map(|says| (Can::Change, says)))
        }
    }
}
