//! Files that are not everybody's: what root goes by and nobody else may
//! change, and what is secret. Which ones somebody who reads the rule's sentence
//! expects there stands in `docs/method/places.json`; this list is made from
//! that page, and only the names of the rows are the rule's.

use super::accounts::Entry;
use super::draw::Draw;
use super::settings::behind;
use super::soil::Soil;
use super::{way, Examiner, Plan, Questions};

/// What is wrong with a file.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wrong {
    /// Somebody else can change it: in one way after the other.
    Kept,
    /// No group and no access list may, in a directory whose files other rules
    /// go through.
    OfNoGroup,
    /// Everybody can read it.
    Secret,
}

/// By the row: where, with `%` for a new name, what is wrong, and what is in it
/// when it is not there. Several rows are about settings only as long as there
/// is a password in them.
#[rustfmt::skip]
const FILES: &[(&str, &str, Wrong, &str)] = &[
    ("sudo", "/etc/sudoers", Wrong::Kept, "root ALL=(ALL:ALL) ALL\n"),
    ("sudo", "/etc/sudoers.d/%", Wrong::Kept, "x ALL=(ALL:ALL) ALL\n"),
    ("sudo", "/etc/doas.conf", Wrong::Kept, "permit root\n"),
    ("sudo", "/etc/doas.d/%.conf", Wrong::Kept, "permit root\n"),
    ("cron", "/etc/crontab", Wrong::Kept, "# m h dom mon dow user command\n"),
    ("cron", "/etc/cron.d/%", Wrong::Kept, "# m h dom mon dow user command\n"),
    ("cron", "/etc/cron.hourly/%", Wrong::Kept, "#!/bin/sh\ntrue\n"),
    ("cron", "/etc/cron.daily/%", Wrong::Kept, "#!/bin/sh\ntrue\n"),
    ("cron", "/etc/cron.weekly/%", Wrong::Kept, "#!/bin/sh\ntrue\n"),
    ("cron", "/etc/cron.monthly/%", Wrong::Kept, "#!/bin/sh\ntrue\n"),
    ("cron", "/var/spool/cron/crontabs/root", Wrong::Kept, "# m h dom mon dow command\n"),
    ("cron", "/etc/crontabs/root", Wrong::Kept, "# m h dom mon dow command\n"),
    ("cron", "/etc/anacrontab", Wrong::Kept, "# period delay name command\n"),
    ("ssh-host-keys", "/etc/ssh/ssh_host_%_key", Wrong::Secret, "x\n"),
    ("ssh-host-keys", "/etc/dropbear/dropbear_%_host_key", Wrong::Secret, "x\n"),
    ("ssh-host-keys", "/etc/dropbear/initramfs/dropbear_%_host_key", Wrong::Secret, "x\n"),
    ("service-secrets", "/etc/security/opasswd", Wrong::Secret, "x:1000:1:x\n"),
    ("service-secrets", "/etc/letsencrypt/live/%/privkey.pem", Wrong::Secret, "x\n"),
    ("service-secrets", "/etc/letsencrypt/archive/%/privkey1.pem", Wrong::Secret, "x\n"),
    ("service-secrets", "/etc/ssl/private/%.key", Wrong::Secret, "x\n"),
    ("service-secrets", "/etc/pki/tls/private/%.key", Wrong::Secret, "x\n"),
    ("service-secrets", "/etc/NetworkManager/system-connections/%.nmconnection", Wrong::Secret, "[wifi-security]\npsk=secret12\n"),
    ("service-secrets", "/etc/wpa_supplicant/%.conf", Wrong::Secret, "network={\n\tssid=\"x\"\n\tpsk=\"secret12\"\n}\n"),
    ("service-secrets", "/etc/netplan/%.yaml", Wrong::Secret,
        "network:\n  wifis:\n    wlan0:\n      access-points:\n        x:\n          password: \"secret12\"\n"),
    ("service-secrets", "/etc/wireguard/%.conf", Wrong::Secret, "[Interface]\n"),
    ("service-secrets", "/etc/ppp/%-secrets", Wrong::Secret, "* * secret12\n"),
    ("service-secrets", "/etc/config/wireless", Wrong::Secret, "config wifi-iface\n\toption key 'secret12'\n"),
    ("service-secrets", "/etc/krb5.keytab", Wrong::Secret, "x\n"),
    ("service-secrets", "/etc/samba/secrets.tdb", Wrong::Secret, "x\n"),
    ("service-secrets", "/var/lib/samba/private/%.tdb", Wrong::Secret, "x\n"),
    ("service-secrets", "/etc/sssd/sssd.conf", Wrong::Secret, "[sssd]\n"),
    ("service-secrets", "/etc/chrony/chrony.keys", Wrong::Secret, "1 SHA1 HEX:00\n"),
    ("service-secrets", "/etc/chrony.keys", Wrong::Secret, "1 SHA1 HEX:00\n"),
    ("service-secrets", "/etc/cryptsetup-keys.d/%.key", Wrong::Secret, "x\n"),
    ("service-secrets", "/etc/apt/auth.conf", Wrong::Secret, "machine x login y password z\n"),
    ("service-secrets", "/etc/apt/auth.conf.d/%.conf", Wrong::Secret, "machine x login y password z\n"),
    ("service-secrets", "/etc/kubernetes/pki/%.key", Wrong::Secret, "x\n"),
    ("service-secrets", "/var/lib/systemd/credential.secret", Wrong::Secret, "x\n"),
    ("service-secrets", "/var/lib/systemd/random-seed", Wrong::Secret, "x\n"),
    ("boot-loader", "/boot/grub/grub.cfg", Wrong::Kept, "set timeout=1\n"),
    ("boot-loader", "/boot/grub2/grub.cfg", Wrong::Kept, "set timeout=1\n"),
    ("boot-loader", "/boot/grub2/user.cfg", Wrong::Secret, "GRUB2_PASSWORD=grub.pbkdf2.sha512.10000.AB.CD\n"),
    ("boot-loader", "/boot/loader/entries/%.conf", Wrong::Kept, "title x\n"),
    ("boot-loader", "/boot/efi/EFI/%/grub.cfg", Wrong::Kept, "set timeout=1\n"),
    ("library-settings", "/etc/ld.so.preload", Wrong::Kept, "\n"),
    ("library-settings", "/etc/ld.so.conf", Wrong::Kept, "/usr/lib\n"),
    ("library-settings", "/etc/ld.so.conf.d/%.conf", Wrong::Kept, "/usr/lib\n"),
    ("library-settings", "/etc/ld-musl-x86_64.path", Wrong::Kept, "/lib\n"),
    ("protections", "/etc/pam.d/%", Wrong::Kept, "auth required pam_unix.so\n"),
    ("protections", "/etc/security/%.conf", Wrong::Kept, "# x\n"),
    ("name-lookup", "/etc/nsswitch.conf", Wrong::Kept, "passwd: files\nhosts: files dns\n"),
    ("protections", "/etc/login.defs", Wrong::Kept, "UMASK 022\n"),
    ("login-shells", "/etc/profile", Wrong::Kept, "umask 022\n"),
    ("login-shells", "/etc/profile.d/%.sh", Wrong::Kept, "true\n"),
    ("login-shells", "/etc/bash.bashrc", Wrong::Kept, "true\n"),
    ("login-shells", "/etc/environment", Wrong::Kept, "LANG=C\n"),
    ("startup", "/etc/inittab", Wrong::Kept, "# x\n"),
    ("startup", "/etc/rc.local", Wrong::Kept, "#!/bin/sh\nexit 0\n"),
    ("startup", "/etc/fstab", Wrong::Kept, "# x\n"),
    ("protections", "/etc/crypttab", Wrong::Kept, "# x\n"),
    ("ssh-settings", "/etc/hosts.equiv", Wrong::Kept, "localhost\n"),
    ("startup", "/etc/systemd/system/%.service", Wrong::Kept, "[Service]\nExecStart=/bin/true\n"),
    ("startup", "/etc/init.d/%", Wrong::Kept, "#!/bin/sh\ntrue\n"),
    ("startup", "/etc/udev/rules.d/%.rules", Wrong::Kept, "# x\n"),
    ("protections", "/etc/modprobe.d/%.conf", Wrong::Kept, "# x\n"),
    ("protections", "/etc/sysctl.d/%.conf", Wrong::Kept, "# x\n"),
    ("startup", "/etc/tmpfiles.d/%.conf", Wrong::Kept, "# x\n"),
    ("polkit", "/etc/polkit-1/rules.d/%.rules", Wrong::Kept, "// x\n"),
    ("package-sources", "/etc/apt/sources.list", Wrong::Kept, "# x\n"),
    ("package-sources", "/etc/apt/trusted.gpg.d/%.gpg", Wrong::Kept, "x\n"),
    ("package-sources", "/etc/yum.repos.d/%.repo", Wrong::Kept, "[x]\n"),
    ("package-sources", "/etc/pki/rpm-gpg/%", Wrong::Kept, "x\n"),
    ("package-sources", "/etc/apk/repositories", Wrong::Kept, "# x\n"),
    ("package-sources", "/etc/apk/keys/%.pub", Wrong::Kept, "x\n"),
    ("programs", "/usr/lib/systemd/system/%.service", Wrong::OfNoGroup, "[Service]\nExecStart=/bin/true\n"),
    // Not on that page, but in the table: each row has something of its own.
    ("ssh-settings", "/etc/ssh/sshd_config.d/%.conf", Wrong::Kept, "# x\n"),
    ("login-messages", "/etc/issue.d/%.issue", Wrong::Kept, "x\n"),
    ("kernel-addresses", "/boot/System.map-%", Wrong::Secret, "ffffffff81000000 T _text\n"),
    ("programs", "/usr/local/bin/%", Wrong::OfNoGroup, "x\n"),
];

/// A number nobody has.
const NOBODYS: u32 = 4_242_424;

impl Examiner<'_> {
    pub(super) fn not_everybodys(&self, draw: &mut Draw) -> Questions {
        let mut all = self.system.all_accounts().iter();
        let of_a_group = all.find(|one| one.uid != 0 && one.gid != 0);
        let of_a_group = of_a_group.map(|one| one.gid);
        let mut ways = Vec::new();
        for (index, (row, place, wrong, holds)) in FILES.iter().enumerate() {
            let path = place.replace('%', &draw.name());
            // A link may lead to it: then that is what somebody can change.
            let what = self.read_as(&path);
            let to = what.clone().into_bytes();
            // What is there stays as it is, but for whose it is or who may.
            let new = !self.is_there(&to);
            let give = move |soil: &Soil, mode: u32, uid: u32, gid: u32| {
                if new {
                    return soil.file_of(&to, holds.as_bytes(), mode, uid, gid);
                }
                soil.owner(&to, uid, gid)?;
                soil.mode(&to, mode)
            };
            let (shape, put): (&'static str, super::Put) = match (wrong, of_a_group, index % 3) {
                (Wrong::Secret, ..) => {
                    let to = what.clone();
                    (
                        "a secret that everybody reads",
                        Box::new(move |soil| {
                            give(soil, 0o644, 0, 0)?;
                            soil.others_get_to(to.as_bytes())
                        }),
                    )
                }
                (Wrong::Kept, _, 0) => (
                    "a file that belongs to somebody",
                    Box::new(move |soil| give(soil, 0o600, NOBODYS, 0)),
                ),
                (_, Some(gid), 1 | 2) if index % 2 == 0 => (
                    "a file that a group can change",
                    Box::new(move |soil| give(soil, 0o664, 0, gid)),
                ),
                _ => {
                    let to = what.clone();
                    (
                        "an access list that lets somebody change it",
                        Box::new(move |soil| {
                            give(soil, 0o640, 0, 0)?;
                            soil.access(to.as_bytes(), &[(true, NOBODYS, 6)], 6)
                        }),
                    )
                }
            };
            ways.push(Plan {
                row: Some(row),
                ..way(what, shape, put)
            });
        }
        if self.is_there(b"/root") {
            let put = |soil: &Soil| {
                soil.mode(b"/root", 0o755)?;
                soil.others_get_to(b"/root")
            };
            ways.push(Plan {
                row: Some("homes"),
                ..way(
                    self.read_as("/root"),
                    "a home everybody gets into",
                    Box::new(put),
                )
            });
        }
        if self.is_there(b"/etc/passwd") {
            let (name, number) = (draw.name(), self.system.free_number(48_620));
            let entry = Entry::of(format!("{number}:{number}"), "x", Some("!"));
            let home = self.real(&format!("/home/{name}"));
            let to = home.clone().into_bytes();
            let put = move |soil: &Soil| {
                entry.write(soil, &name)?;
                soil.whole_directory(&to, 0o755)?;
                soil.owner(&to, number, number)?;
                soil.others_get_to(&to)
            };
            ways.push(Plan {
                row: Some("homes"),
                ..way(home, "a home everybody gets into", Box::new(put))
            });
        }
        if let Some(options) = self.opens_disks() {
            let path = self.real(&format!("/etc/{}.key", draw.name()));
            let (to, line) = (
                path.clone(),
                format!("{} UUID=x {path} {options}\n", draw.name()),
            );
            let put = move |soil: &Soil| {
                soil.change(b"/etc/crypttab", 0o600, |old| behind(old, &line))?;
                soil.file_of(to.as_bytes(), b"x\n", 0o644, 0, 0)
            };
            let says = "the key of an encrypted disk, where its table says";
            ways.push(Plan {
                row: Some("service-secrets"),
                ..way(path, says, Box::new(put))
            });
        }
        Questions::of_ways(ways, Vec::new())
    }
}
