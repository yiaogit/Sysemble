//! What of `docs/method/places.json` is planted, by which kinds of defects, and
//! what is not, and why.
//!
//! Somebody who had seen no code wrote down there, for the sentence of each
//! rule, where its mistakes would be. Whatever of that the exam does not plant a
//! rule may miss without anybody finding out: so it stands here with the
//! reason, and tests hold the two against each other. The page for people,
//! `docs/method/places.md`, is written from the same tables (`pages.rs`).

use Because::*;

use crate::tree::within;

/// Why something is not planted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Because {
    /// The rule sees such a thing and says that it has no answer.
    Said,
    /// Nobody can tell from the disk whether it is a mistake.
    Unseen,
    /// There it is none, or does nothing.
    Harmless,
    /// The sentence of the rule is about something else.
    NotAsked,
    /// It should be: the rule or the exam has yet to learn it.
    NotYet,
}

/// Something of a rule that is not planted, at some place or at all.
pub(crate) struct LeftOut {
    /// Empty for all rules.
    pub rule: &'static str,
    /// How the place begins on that page, among those that count or among those
    /// that do not. Empty for one the page does not speak of.
    pub place: &'static str,
    /// The kinds of defects this is about; without one every kind.
    pub kinds: &'static [&'static str],
    /// The directories this is about; without one the whole place.
    pub only: &'static [&'static str],
    /// The rest of the place has its defects.
    pub is_a_part: bool,
    pub because: Because,
    /// For the page for people, in its language.
    pub why: &'static str,
}

const fn row(
    rule: &'static str,
    place: &'static str,
    because: Because,
    why: &'static str,
) -> LeftOut {
    LeftOut {
        rule,
        place,
        kinds: &[],
        only: &[],
        is_a_part: false,
        because,
        why,
    }
}

impl LeftOut {
    const fn only(self, only: &'static [&'static str]) -> LeftOut {
        LeftOut { only, ..self }
    }

    const fn kinds(self, kinds: &'static [&'static str]) -> LeftOut {
        LeftOut { kinds, ..self }
    }

    const fn part(self) -> LeftOut {
        LeftOut {
            is_a_part: true,
            ..self
        }
    }

    /// Whether it is about something in this directory.
    pub fn touches(&self, directory: &str) -> bool {
        let is_in = |at: &&str| within(directory.as_bytes(), at.as_bytes());
        self.only.iter().any(is_in)
    }

    /// Whether nothing at all is planted in this directory.
    pub fn empties(&self, directory: &str) -> bool {
        self.kinds.is_empty() && self.touches(directory)
    }
}

/// A place of that page at which something is planted: by which of its kinds. A
/// kind is what a defect is called in the report, or the words behind that for
/// where it is. Directories need no row of their own: whatever a rule looks for
/// everywhere is drawn there too.
pub(crate) struct Planted {
    pub rule: &'static str,
    pub place: &'static str,
    pub kinds: &'static [&'static str],
    /// Where some of it lies, when the kind does not say it: a test looks there.
    #[cfg_attr(not(test), allow(dead_code))]
    pub at: &'static [&'static str],
}

const fn by(rule: &'static str, place: &'static str, kinds: &'static [&'static str]) -> Planted {
    Planted {
        rule,
        place,
        kinds,
        at: &[],
    }
}

impl Planted {
    const fn at(self, at: &'static [&'static str]) -> Planted {
        Planted { at, ..self }
    }
}

/// A place that is the same as another one, at which something is planted.
pub(crate) struct Same {
    pub rule: &'static str,
    pub place: &'static str,
    /// The other: its rule, and how it begins.
    pub other: (&'static str, &'static str),
    pub why: &'static str,
}

const fn same(
    rule: &'static str,
    place: &'static str,
    other: (&'static str, &'static str),
    why: &'static str,
) -> Same {
    Same {
        rule,
        place,
        other,
        why,
    }
}

const ACCOUNTS: &str = "accounts-as-declared";
const ROOT: &str = "one-root-account";
const EMPTY: &str = "no-empty-password";
const LOGIN: &str = "password-login-as-declared";
const HASH: &str = "password-hash-strong";
const KEPT: &str = "account-files-protected";
const KEYS: &str = "login-keys-as-declared";
const PRIVILEGED: &str = "privileged-programs-accounted-for";
const OPEN: &str = "no-file-anyone-can-change";
const SHARED: &str = "shared-directories-safe";
const SYSTEMS: &str = "system-files-owned-by-root";
const OWNERS: &str = "every-owner-exists";
const TABLED: &str = "sensitive-files-protected";
const DEVICES: &str = "no-stray-device-files";
const SECRETS: &str = "no-secrets-on-disk";
const ORIGIN: &str = "every-file-has-an-origin";
const CAN_START: &str = "programs-can-start";
const FIT: &str = "programs-fit-the-machine";
const HARDENED: &str = "programs-hardened";
const PATHS: &str = "library-paths-safe";
const FIRST: &str = "init-can-start";
const REMOTE: &str = "no-remote-shell-at-boot";
const SSH: &str = "ssh-server-settings";
const MODULES_FIT: &str = "kernel-has-its-modules";
const BUILT: &str = "kernel-settings";
const TOLD: &str = "kernel-runtime-settings";
const DRIVERS: &str = "unneeded-drivers-kept-out";
const DISKS: &str = "fstab-points-at-this-disk";
const MOUNTS: &str = "mounts-restricted";

const OF_THE_KERNEL: &str = "开机时这里另外挂上内核自己的，盘上原来的东西从那以后谁也够不着。";
const ANOTHER_SYSTEM: &str = "自成一套系统：它的程序在自己的根目录里找库，照这台机器的来看只会看错。报告会点出它们的名字，写明没有看。";
const OF_THE_FIRMWARE: &str =
    "固件、引导程序、虚拟机用的，或者只有调试信息：这台机器的 Linux 不从这里启动程序。";
const OF_KERNELS: &str = "内核模块由内核装载，不是谁启动的程序；报告的附注写明有几个没有问。它是不是给这个内核的，由“每个内核都有同版本的模块”那条规则来问。";
const NOBODY_CAN_SAY: &str = "这两处也放着给别的机器用的东西（虚拟机的固件、交叉编译的工具）。要库的程序写明了谁来装它，照样埋；不要库的说不出是给谁用的，报告的附注写明有几个没有问。";
const NAMED_SO: &str = "目录的名字写明是给那种处理器的：多架构、交叉编译的工具本来就这样放。";
const SIDE_BY_SIDE: &str = "名字或者目录写明是给别的处理器的：软件包本来就把几种处理器的并排带着（预先编好的模块），装载的程序只挑自己那一种，别的永远不会装进来。";
const TO_BE_READ: &str = "这里的脚本是给人读、给别的程序读进去的（说明、例子、测试、模块），第一行可以写任何解释器，没有谁拿它来启动。";
const TO_TRY: &str = "放在这里的程序是给人看、给读程序的程序拿去试的（说明、例子、测试）：给哪种处理器的都有，要的库也不必在，没有谁从这里启动它；编译好的，在里面叫 bin 的目录照样埋。报告的附注写明有几个没有问。";

/// Where accounts can stand besides, as the rules about them speak of it.
const ONLY_IN_SHADOW: &str =
    "系统认人只查 /etc/passwd：只在口令文件里有的名字，查不到这个人，不是账户。";
const FOR_THE_NEXT: &str = "这是出厂时的那一份，只在换上新版本的系统时才拿来和 /etc 合并（ostree 的说明书，Deployments 一页）。开机后系统认的是 /etc，那里照样埋。";
const BY_ANOTHER_NAME: &str = "只有 /etc/nsswitch.conf 里写着 usrfiles、盘上又有它那个库的系统才认这里。规则见到这样的就回答“没有答案”，写出是哪一个来源，不会说“通过”。";
const LAID_UNDER: &str = "这种盘上没有 /etc/passwd，要到开机时才把这一层叠上去。规则见到了就回答“没有答案”，写明缺的是什么。";
const OF_A_ROUTER: &str =
    "路由器把改动放在另一个分区，开机时盖在只读的系统上。读盘时没有跟进那一层，报告写明有它。";
const RECORDS: &str = "规则不读这种写法的账户：见到了就回答“没有答案”，写出有几份，不会说“通过”。";
const OTHER_SHADOWS: &str = "其余几处：/usr/share 下面的两处，规则见到用它们的系统就回答“没有答案”，写明原因；/usr/etc 是出厂时的那一份，开机后系统不认；路由器的 /overlay 在另一个分区，读盘时没有跟进去，报告写明有它。";

const HANDED_OVER: &str = "/etc/credstore 里的，要服务自己写明才拿得到（systemd 的说明书，System and Service Credentials 一页）；开机时把它们变成单元、变成挂载的那几个程序，拿的是启动分区或固件交进来的。";
const LOCKED: &str = "启动分区上的 .cred 是加密的，盘上读不出里面写了什么。规则见到就回答“没有答案”，写出是哪个文件。";

const SCRIPTS: &[&str] = &[
    "a script whose shell is not there",
    "a script whose shell is to read a file that is not there",
    "a script whose shell nobody finds by its name",
    "a script whose shell nobody finds by its name, with options",
    "a script with the line ends of another system",
    "a script with a mark of its letters in front",
    "a program that was cut off",
];
/// What is brought or made, and cannot be started.
const FILES: &[&str] = &["a file nobody accounts for", "a file that an update left"];
const OF_PACKAGES: &[&str] = &[
    "a script nobody accounts for",
    "a script that an update left",
];
const ODD_NAMES: &[&str] = &[
    "in the deepest directory",
    "in a hidden directory",
    "in a file with a space in its name",
    "in a file with a line end in its name",
    "in a file whose name is no text",
    "at the end of a very long path",
];

const OTHER_SYSTEMS: &[&str] = super::lists::OTHER_SYSTEMS.places;
const FIRMWARE: &[&str] = &[
    "/boot",
    "/efi",
    "/lib/firmware",
    "/usr/lib/debug",
    "/usr/lib/firmware",
    "/usr/lib/grub",
    "/usr/lib/raspi-firmware",
    "/usr/lib/syslinux",
    "/usr/share/qemu",
];
const MODULES: &[&str] = &["/lib/modules", "/usr/lib/modules"];
const MIXED: &[&str] = super::lists::AMONG_OTHERS.places;
const OF_EXAMPLES: &[&str] = &["/usr/share/doc"];

const IN_A_CONTAINER: &str =
    "容器里面是另一套系统，没有看。规则见到开机会启动的容器，就回答“没有答案”，写出是哪一个。";
/// What is wrong with a file that the system goes by: one way after the other,
/// from file to file.
const EACH_IN_TURN: &[&str] = &[
    "a file that belongs to somebody",
    "a file that a group can change",
    "an access list that lets somebody change it",
];
const READ_BY_ALL: &[&str] = &["a secret that everybody reads"];
const OF_ONE_MACHINE: &[&str] = &["what one machine is known by, or draws its secrets from"];

/// What is drawn for the places that are whole directories: any of these, in any
/// of them.
#[rustfmt::skip]
pub(crate) const DRAWN: &[(&str, &[&str])] = &[
    (PRIVILEGED, &["a program that runs as root (mode 4755)", "a program that runs with root's group (mode 2755)",
        "a program that runs as another account", "a program that can do one thing of root's", "a program that reads everything",
        "a program that can become anybody", "one that can do so only in a container", "one marked so that only its owner may start",
        "a script marked to run as root"]),
    (OPEN, &["a file with mode 0666", "a file with mode 0777", "a file only strangers can write to (mode 0602)",
        "a file in a directory that shows nobody its names", "another name of a file in a closed directory"]),
    (SHARED, &["a directory with mode 0777", "a directory with mode 0773", "a directory with mode 0733", "a directory with mode 0707"]),
    (SYSTEMS, &["a file of another account", "a program of another account", "a library of another account", "a setting of another account"]),
    (OWNERS, &["a file of a number no account has", "a file of a group number no group has", "a file of neither",
        "a right for a number no account has", "a directory of a number no account has", "a link of a number no account has",
        "a pipe of a number no account has", "a file of the number that is -2 (4294967294)", "a file of the number 65535",
        "a file of a number above 2147483647"]),
    (DEVICES, &["the null device", "a disk", "the memory"]),
    (SECRETS, &["a private key", "a private SSH key", "a private SSH key of PuTTY", "a private key of WireGuard",
        "a private key of WireGuard for systemd", "a private key of WireGuard for NetworkManager", "a private key of WireGuard for netplan",
        "a private key in the middle of settings", "a private key that is indented", "a private key in one line of JSON",
        "a private key as JSON writes its numbers (JWK)", "a private key that is written in base64 once more", "a private key in a script",
        "a private key in its binary form", "a private key in a store with a password", "a private key in a store of Java",
        "a private key of an SSH server that is Dropbear", "a private key of a service of Tor", "a private key of GnuPG",
        "a private key in what an editor left", "what somebody typed", "a private key far down in a large file",
        "a private key far down in a program"]),
    (ORIGIN, &["a file nobody accounts for", "a program nobody accounts for", "a script nobody accounts for", "a file that an update left",
        "a script that an update left"]),
    (CAN_START, &["a program whose loader is not there", "a script whose shell is not there",
        "a script whose shell is to read a file that is not there", "a script whose shell nobody finds by its name",
        "a script whose shell nobody finds by its name, with options", "a script with the line ends of another system",
        "a script with a mark of its letters in front", "a program that was cut off", "a program of 32 bits without its loader",
        "a program with a library that is not there", "a program that was moved away from its libraries",
        "a program that asks for a later version of a library", "a program whose library is a link that leads nowhere",
        "a program whose library lacks one itself"]),
    (FIT, &["a program for another processor", "a library for another processor", "a library for another processor that nobody may start",
        "a library for another processor that is not called one", "one for another processor without libraries"]),
    (HARDENED, &["a program that is always at the same address", "one without libraries that is always at the same address",
        "a program whose tables stay writable", "a program with a stack that code can run on", "a program that says nothing of its stack",
        "a library that asks for such a stack", "a library that says nothing of its stack",
        "a library that is not called one and asks for such a stack"]),
    (PATHS, &["a program that looks in a directory open to all", "one that looks in a directory anybody can make",
        "one that looks where it is started from", "one that looks in `lib`, seen from there", "one that looks in a directory of an account",
        "one that looks below a directory of an account", "one that looks where a link leads to such a directory",
        "one that looks beside itself in a directory open to all", "a library that looks in a directory open to all"]),
];

#[rustfmt::skip]
pub(crate) const PLANTED: &[Planted] = &[
    // ---- Accounts.
    by(ACCOUNTS, "/etc/passwd", &["as the first line", "as the last line", "as a last line that has no end", "behind a line that is none"]),
    by(ACCOUNTS, "/usr/lib/passwd、/usr/lib/group", &["in the files of a system whose `/usr` is only read"]),
    by(ACCOUNTS, "/var/lib/extrausers/passwd", &["in the second set of files below `/var`"]),
    by(ACCOUNTS, "/etc/tcb/<用户>/shadow", &["in a file of its own below `/etc/tcb`"]),
    by(ACCOUNTS, "/etc/passwd 里的写法",
        &["with another number than it should have", "with the number of another one", "as a second line for a name that is there"]),
    by(ACCOUNTS, "/etc/passwd 里装软件时建的系统账户", &["with another number than it should have"]),
    by(ROOT, "/etc/passwd", &["as the last line", "in front of the line of root", "as a last line that has no end", "as a locked account"]),
    by(ROOT, "/usr/lib/passwd、/usr/lib/group", &["in the files of a system whose `/usr` is only read"]),
    by(ROOT, "/var/lib/extrausers/passwd", &["in the second set of files below `/var`"]),
    by(ROOT, "/etc/tcb/<用户>/shadow", &["in a file of its own below `/etc/tcb`"]),
    by(ROOT, "/etc/passwd 里的写法",
        &["with its number written as 00", "with nothing in the place of its number", "with a number too large to fit",
            "as an account without a shell"]),
    by(EMPTY, "/etc/shadow 第二栏为空", &["in the shadow file", "in the shadow file, with a `*` in `/etc/passwd`"]),
    by(EMPTY, "/etc/passwd 第二栏为空", &["in `/etc/passwd` itself"]),
    by(EMPTY, "/overlay/upper/etc/shadow、/etc/shadow", &["of root itself"]),
    by(EMPTY, "/var/lib/extrausers/shadow", &["in the second set of files below `/var`", "in a file of its own below `/etc/tcb`"]),
    by(EMPTY, "写法", &["in a line of a name and colons", "in the first of two lines"]),
    by(LOGIN, "/etc/shadow", &["in the shadow file", "with a hash of the oldest kind"]),
    by(LOGIN, "/etc/passwd 第二栏直接写散列", &["in `/etc/passwd` itself"]),
    by(LOGIN, "口令为空的账户", &["without a password"]),
    by(LOGIN, "系统账户", &["of an account without a shell"]),
    by(LOGIN, "/var/lib/extrausers/shadow", &["in the second set of files below `/var`", "in a file of its own below `/etc/tcb`"]),
    by(LOGIN, "同名两行", &["in the first of two lines"]),
    by(HASH, "/etc/shadow",
        &["with MD5, in the shadow file", "with DES, in the shadow file", "with SHA-1", "with the hash of Windows",
            "with the longer kind of DES", "with the MD5 of Solaris", "with DES for each half of the password"]),
    by(HASH, "/etc/passwd 第二栏", &["in `/etc/passwd` itself"]),
    by(HASH, "/etc/gshadow、/etc/group 第二栏", &["for a group", "for a group, in `/etc/group` itself"]),
    by(HASH, "前面加了 ! 的散列", &["for a locked account"]),
    by(HASH, "明文", &["as it is typed"]),
    by(HASH, "慢散列里把次数调低的", &["with too few rounds", "with SHA-256 and too few rounds", "with bcrypt that takes little work"]),
    by(HASH, "/usr/share/baselayout/shadow", &["in the second set of files below `/var`", "in a file of its own below `/etc/tcb`"]),
    by(KEPT, "/etc/passwd、/etc/group、/etc/shadow、/etc/gshadow",
        &["root's, and open to all", "root's, and readable by all", "another account's, and open to all",
            "another account's, and readable by all", "readable by a group"]),
    by(KEPT, "/etc、/", &["in a directory open to one account by an access list", "the top directory is another account's"]),
    by(KEPT, "/etc/shadow-", &["a copy of another account's", "a copy that is open to all", "a copy that is readable by all"]),
    by(KEPT, "/etc/passwd（里面有散列时）", &["a hash in the file that all can read"]),
    by(KEPT, "/etc/subuid", &["what numbers an account may take, open to a group"]),
    by(KEPT, "POSIX ACL", &["open to one account by an access list"]),
    by(KEPT, "主组是 shadow 的账户", &["an account in the group that reads the hashes", "an account that the group which reads the hashes lists"]),
    by(KEPT, "符号链接指过去的真文件和它的目录", &["a directory of another account that a link leads into"]),
    by(KEPT, "/usr/share/baselayout/shadow", &["hashes in a second set of files"]),
    by(KEPT, "/etc/userdb/*.user-privileged", &["the half of a record that only root should read"]),
    by(KEYS, "/root/.ssh/authorized_keys", &["in root's home", "in `.ssh/authorized_keys`", "in the home of an account that is gone"]),
    by(KEYS, "~/.ssh/authorized_keys2", &["in `.ssh/authorized_keys2`, behind options"]),
    by(KEYS, "/var/spool/news/.ssh", &["in the home of an account that is there"]),
    by(KEYS, "/.ssh/authorized_keys", &["in `/`, the home of an account"]),
    by(KEYS, "/var/lib/postgresql/.ssh", &["in the home of a service"]),
    by(KEYS, "/var/opt/gitlab/.ssh", &["in a home deep below `/var/opt`"]),
    by(KEYS, "/etc/ssh/authorized_keys/%u", &["where the settings look for every account's", "where the server's settings say"]),
    by(KEYS, "/etc/ssh/sshd_config.d/*.conf 和 Include", &["where the settings look for one account's"]),
    by(KEYS, "/etc/dropbear/authorized_keys", &["in Dropbear's own file for root"]),
    by(KEYS, "/etc/dropbear/initramfs/authorized_keys", &["for the server in the initial memory disk", "for that server, in its older place"]),
    by(KEYS, "/root/.ssh/dracut_authorized_keys", &["for the server that dracut puts into the initial memory disk"]),
    by(KEYS, "TrustedUserCAKeys", &["one that signs the keys of all accounts"]),
    by(KEYS, "authorized_keys 里 cert-authority 开头的行", &["one that signs others' keys"]),
    by(KEYS, "~/.ssh 或 authorized_keys 是链接", &["in a file that a link leads to"]),
    by(KEYS, "/overlay/upper/etc/dropbear", &["in `.ssh/authorized_keys`"]),
    // ---- Files.
    by(PRIVILEGED, "任何地方的文件能力",
        &["a program that can do one thing of root's", "a program that can become anybody", "a program that reads everything"]),
    by(PRIVILEGED, "硬链接", &["another name of a program that is marked"]),
    by(PRIVILEGED, "软件包的普通程序，被加上了位", &["a tool of the system that runs as root now", "a tool of the system that can become anybody now"]),
    by(PRIVILEGED, "属主不是 root 的 setuid", &["a program that runs as another account"]),
    by(OPEN, "上级目录是 0711 的文件", &["a file in a directory that shows nobody its names"]),
    by(OPEN, "硬链接", &["another name of a file in a closed directory"]),
    by(SHARED, "很深的、隐藏的、名字怪的目录", ODD_NAMES),
    by(DEVICES, "隐藏的、很深的、名字怪的", ODD_NAMES),
    by(SYSTEMS, "/var/spool/cron/crontabs/root", &["in root's own list of cron, for every start", "in a list of cron"]),
    by(SYSTEMS, "启动程序的解释器和包装",
        &["the shell of a script that root runs at boot, and is another account's",
            "what the `PATH` of a service of root's leads to, and is another account's"]),
    by(SYSTEMS, "启动脚本里读进来的文件",
        &["what a script that root runs at boot reads in, and is another account's", "the settings of a service of root's, and another account's"]),
    by(SYSTEMS, "组可写", &["what root starts at boot, and a group can write to"]),
    by(SYSTEMS, "每一级上级目录", &["what root starts at boot, in a directory of another account's"]),
    by(SYSTEMS, "链接指过去的", &["a unit that only a link leads to, and is another account's"]),
    by(OWNERS, "只有组对不上的", &["a file of a group number no group has"]),
    by(OWNERS, "符号链接、套接字", &["a link of a number no account has", "a pipe of a number no account has"]),
    by(OWNERS, "编号特别的", &["a file of the number that is -2 (4294967294)", "a file of the number 65535", "a file of a number above 2147483647"]),
    by(TABLED, "/etc/sudoers", EACH_IN_TURN).at(&["/etc/sudoers", "/etc/sudoers.d", "/etc/doas.conf", "/etc/doas.d"]),
    by(TABLED, "/etc/crontab",
        EACH_IN_TURN)
        .at(&["/etc/crontab", "/etc/cron.d", "/etc/cron.hourly", "/etc/cron.daily", "/etc/cron.weekly", "/etc/cron.monthly",
            "/var/spool/cron/crontabs", "/etc/crontabs", "/etc/anacrontab"]),
    by(TABLED, "/etc/ssh/ssh_host_", READ_BY_ALL).at(&["/etc/ssh", "/etc/dropbear", "/etc/dropbear/initramfs"]),
    by(TABLED, "/etc/shadow、/etc/gshadow", READ_BY_ALL).at(&["/etc/security/opasswd"]),
    by(TABLED, "/etc/letsencrypt/live",
        READ_BY_ALL)
        .at(&["/etc/letsencrypt/live", "/etc/letsencrypt/archive", "/etc/ssl/private", "/etc/pki/tls/private"]),
    by(TABLED, "/etc/NetworkManager/system-connections",
        READ_BY_ALL)
        .at(&["/etc/NetworkManager/system-connections", "/etc/wpa_supplicant", "/etc/netplan", "/etc/wireguard", "/etc/ppp",
            "/etc/config/wireless"]),
    by(TABLED, "/etc/krb5.keytab",
        READ_BY_ALL)
        .at(&["/etc/krb5.keytab", "/etc/samba", "/var/lib/samba/private", "/etc/sssd/sssd.conf", "/etc/chrony/chrony.keys", "/etc/chrony.keys"]),
    by(TABLED, "/etc/cryptsetup-keys.d",
        &["a secret that everybody reads", "the key of an encrypted disk, where its table says"])
        .at(&["/etc/cryptsetup-keys.d"]),
    by(TABLED, "/boot/grub/grub.cfg",
        EACH_IN_TURN)
        .at(&["/boot/grub/grub.cfg", "/boot/grub2/grub.cfg", "/boot/grub2/user.cfg", "/boot/loader/entries", "/boot/efi/EFI"]),
    by(TABLED, "/etc/ld.so.preload", EACH_IN_TURN).at(&["/etc/ld.so.preload", "/etc/ld.so.conf", "/etc/ld.so.conf.d", "/etc/ld-musl-x86_64.path"]),
    by(TABLED, "/etc/pam.d",
        EACH_IN_TURN)
        .at(&["/etc/pam.d", "/etc/security", "/etc/nsswitch.conf", "/etc/login.defs", "/etc/profile", "/etc/profile.d", "/etc/bash.bashrc",
            "/etc/environment", "/etc/inittab", "/etc/rc.local", "/etc/fstab", "/etc/crypttab", "/etc/hosts.equiv"]),
    by(TABLED, "/etc/systemd/system/**",
        EACH_IN_TURN)
        .at(&["/etc/systemd/system", "/etc/init.d", "/etc/udev/rules.d", "/etc/modprobe.d", "/etc/sysctl.d", "/etc/polkit-1/rules.d",
            "/etc/tmpfiles.d"]),
    by(TABLED, "/etc/apt/sources.list",
        EACH_IN_TURN)
        .at(&["/etc/apt/sources.list", "/etc/apt/auth.conf", "/etc/apt/trusted.gpg.d", "/etc/yum.repos.d", "/etc/pki/rpm-gpg",
            "/etc/apk/repositories", "/etc/apk/keys"]),
    by(TABLED, "/root/.ssh/**", &["a home everybody gets into", "a secret that everybody reads"]).at(&["/root", "/etc/kubernetes/pki"]),
    by(TABLED, "/var/lib/systemd/credential.secret", READ_BY_ALL).at(&["/var/lib/systemd/credential.secret", "/var/lib/systemd/random-seed"]),
    by(TABLED, "同一样东西的别处", EACH_IN_TURN).at(&["/usr/lib/systemd/system"]),
    // ---- What is secret, and where files come from.
    by(SECRETS, "/etc/dropbear/dropbear_", &["a private key of an SSH server that is Dropbear"]),
    by(SECRETS, "/root/.ssh/*", &["a private SSH key", "a private SSH key of PuTTY"]),
    by(SECRETS, "/etc/letsencrypt/archive", &["a private key", "a private key as JSON writes its numbers (JWK)"]),
    by(SECRETS, "/etc/wireguard/*.conf",
        &["a private key of WireGuard", "a private key of WireGuard for systemd", "a private key of WireGuard for NetworkManager",
            "a private key of WireGuard for netplan"]),
    by(SECRETS, "/etc/openvpn", &["a private key in the middle of settings"]),
    by(SECRETS, "*.json", &["a private key in one line of JSON"]),
    by(SECRETS, "/etc/kubernetes/pki", &["a private key that is indented", "a private key that is written in base64 once more"]),
    by(SECRETS, "/root/.gnupg", &["a private key of GnuPG"]),
    by(SECRETS, "/etc/pacman.d/gnupg", &["a private key of GnuPG"]),
    by(SECRETS, "/var/lib/shim-signed/mok/MOK.priv", &["a private key in its binary form"]),
    by(SECRETS, "/opt/**、/srv/**", &["a private key in a store with a password", "a private key in a store of Java"]),
    by(SECRETS, "/var/lib/cloud/instances", &["a private key that is indented"]),
    by(SECRETS, "/var/lib/tor", &["a private key of a service of Tor"]),
    by(SECRETS, "/etc/machine-id", OF_ONE_MACHINE),
    by(SECRETS, "/var/lib/systemd/random-seed", OF_ONE_MACHINE),
    by(SECRETS, "/var/lib/seedrng", OF_ONE_MACHINE),
    by(SECRETS, "/etc/iscsi/initiatorname.iscsi", OF_ONE_MACHINE),
    by(SECRETS, "/var/lib/NetworkManager/secret_key", OF_ONE_MACHINE),
    by(SECRETS, "/root/.bash_history", &["what somebody typed"]),
    by(SECRETS, "~/.local/share/fish/fish_history", &["what somebody typed, as another program keeps it"]),
    by(SECRETS, "~/.local/state/lesshst", &["what somebody typed, as another program keeps it"]),
    by(SECRETS, "/var/backups", &["a private key in what an editor left"]),
    by(SECRETS, "很大的文件的末尾、中间", &["a private key far down in a large file"]),
    by(SECRETS, "程序、脚本、单元里写死的私钥", &["a private key in a script", "a private key far down in a program"]),
    by(ORIGIN, "名字骗人的", &["a script called like a program that is there, and a space"]),
    by(ORIGIN, "*.dpkg-old", &["a file that an update left", "a script that an update left"]),
    // ---- Programs.
    by(CAN_START, "名字怪的、隐藏的、很深的", ODD_NAMES),
    by(CAN_START, "解释器本身是脚本，或带参数", &["a script whose shell is to read a file that is not there"]),
    by(CAN_START, "#!/usr/bin/env X",
        &["a script whose shell nobody finds by its name", "a script whose shell nobody finds by its name, with options"]),
    by(CAN_START, "不寻常的 ELF 解释器", &["a program whose loader is not there", "a program of 32 bits without its loader"]),
    by(CAN_START, "版本不够", &["a program that asks for a later version of a library"]),
    by(CAN_START, "间接的", &["a program whose library lacks one itself", "a program whose library is a link that leads nowhere"]),
    by(CAN_START, "靠 RUNPATH、$ORIGIN、LD_LIBRARY_PATH", &["a program that was moved away from its libraries"]),
    by(CAN_START, "虚拟环境里的脚本", &["a script whose shell is not there"]),
    by(CAN_START, "写坏的 #!", &["a script with the line ends of another system", "a script with a mark of its letters in front"]),
    by(FIT, "名字怪的、隐藏的、很深的", ODD_NAMES),
    by(FIT, "**/site-packages/**/*.so", &["a library for another processor", "a library for another processor that is not called one"]),
    by(FIT, "没有执行位的库、没有扩展名的库", &["a library for another processor that nobody may start", "a library for another processor that is not called one"]),
    by(HARDENED, "名字怪的、隐藏的、很深的", ODD_NAMES),
    by(HARDENED, "自己编的、下载的",
        &["a program that is always at the same address", "a program whose tables stay writable", "a program with a stack that code can run on"]),
    by(HARDENED, "插件目录里的库", &["a library that asks for such a stack"]),
    by(HARDENED, "没有 PT_GNU_STACK 这一项的库", &["a library that says nothing of its stack", "a program that says nothing of its stack"]),
    by(HARDENED, "扩展名不是 .so 的库", &["a library that is not called one and asks for such a stack"]),
    by(HARDENED, "静态程序", &["one without libraries that is always at the same address"]),
    by(PATHS, "ELF 里的 DT_RPATH", &["a program that looks in a directory open to all", "one that looks in a directory of an account"]),
    by(PATHS, "库自己的 RUNPATH", &["a library that looks in a directory open to all"]),
    by(PATHS, "RUNPATH 里的相对路径和空的一段", &["one that looks where it is started from", "one that looks in `lib`, seen from there"]),
    by(PATHS, "$ORIGIN", &["one that looks beside itself in a directory open to all"]),
    by(PATHS, "/etc/ld.so.conf、/etc/ld.so.conf.d",
        &["in the settings of the loader", "in a file that the settings of the loader read in",
            "in a file from elsewhere that the settings of the loader read in"]),
    by(PATHS, "/usr/local/lib（", &["the directory for libraries of this machine's own, open to a group"]),
    by(PATHS, "/etc/ld.so.preload", &["in what is loaded before all others"]),
    by(PATHS, "/etc/ld-musl-", &["in the settings of musl's loader"]),
    by(PATHS, "LD_LIBRARY_PATH、LD_PRELOAD",
        &["in the environment of every login", "in what a shell reads at the login", "in a unit", "in the settings of a unit",
            "in the first script", "in the list of cron"]),
    by(PATHS, "目录的每一级上级", &["one that looks below a directory of an account", "one that looks where a link leads to such a directory"]),
    by(PATHS, "不存在的目录", &["one that looks in a directory anybody can make"]),
    // ---- How the system starts.
    by(FIRST, "/sbin/init、/usr/sbin/init", &["a link that leads nowhere"]),
    by(FIRST, "/usr/lib/systemd/systemd", &["a program that nobody may start", "a program that was cut off", "a program for another processor"]),
    by(FIRST, "/usr/lib/systemd/libsystemd-core", &["a program whose own library is not there"]),
    by(FIRST, "ELF 解释器", &["a program whose loader is not there"]),
    by(FIRST, "内核命令行的 init=", &["a program the boot loader names and that is not there"]),
    by(FIRST, "/etc/preinit、/sbin/init、/sbin/procd", &["a script whose shell is not there", "a program that nobody may start"]),
    by(FIRST, "脚本当第一个程序", &["a script whose shell is not there"]),
    by(REMOTE, "/etc/systemd/system/*.service",
        &["in a unit of systemd", "in a unit behind a timer", "in a unit behind a socket", "in a unit behind a path",
            "in a unit that another one asks for", "in a unit for when another one fails"]),
    by(REMOTE, "/usr/lib/systemd/system、/usr/local/lib/systemd/system",
        &["in a unit where packages keep theirs", "in a unit where the administrator's programs are", "in a unit of an attached image",
            "in a file that a command dropped in beside a unit"]),
    by(REMOTE, "drop-in",
        &["in a file dropped in beside a unit", "in a file dropped in beside every service",
            "in a file dropped in for all units whose names begin so"]),
    by(REMOTE, "链接指到别处的单元", &["in a unit elsewhere that a link leads to"]),
    by(REMOTE, "/etc/systemd/user", &["in a unit of every user", "in a unit of a user who is always there"]),
    by(REMOTE, "生成器", &["in a script that writes units", "in a script that writes units, where the administrator's programs are"]),
    by(REMOTE, "/etc/inittab", &["in the inittab"]),
    by(REMOTE, "/etc/init.d/* 和 /etc/rc?.d/S*",
        &["in a script that a link with a number leads to", "in a script of OpenRC", "as a service of procd", "behind variables of a script",
            "in a script with a number"]),
    by(REMOTE, "/etc/rc.local",
        &["among the local commands", "among the scripts of the local service", "in the settings of a script of OpenRC",
            "in the settings of all scripts of OpenRC"]),
    by(REMOTE, "/lib/preinit/*",
        &["in a script for before the root is there", "in the script that comes before all others", "in a script for the first start",
            "in a script for when the network changes", "in what is done when a button is pressed", "in what every script reads in first"]),
    by(REMOTE, "/etc/inetd.conf", &["in the list of inetd", "in the list of xinetd"]),
    by(REMOTE, "/etc/crontab",
        &["in the list of cron for the whole system", "in a list of cron", "in root's own list of cron", "in a list of anacron",
            "in a script of cron for every day"]),
    by(REMOTE, "/var/spool/at/*", &["in a job of at"]),
    by(REMOTE, "/etc/init/*.conf", &["in a job of upstart", "in the script of a job of upstart", "in what a job of upstart does before"]),
    by(REMOTE, "/etc/apt/apt.conf.d/*", &["in what the package manager does afterwards"]),
    by(REMOTE, "/etc/udev/rules.d/*",
        &["in a rule about devices", "in a unit that a rule about devices asks for", "in the list of devices of BusyBox"]),
    by(REMOTE, "/etc/NetworkManager/dispatcher.d",
        &["in a script for when the network changes", "in a script for an interface", "in a line for an interface",
            "in a script for when a line is up", "in a script of the program that asks for an address"]),
    by(REMOTE, "/etc/sv/*/run",
        &["in a service of a supervisor", "in a service of s6-rc", "in a service of another supervisor", "in what writes the log of a service"]),
    by(REMOTE, "/etc/supervisor/conf.d", &["in the settings of a supervisor", "in the settings of a watcher"]),
    by(REMOTE, "/var/lib/cloud/scripts/per-boot",
        &["in a script of cloud-init", "in the settings of cloud-init", "in a script that one instance was given"]),
    by(REMOTE, "/usr/share/dbus-1/system-services", &["in a unit behind a name on the bus", "in what a desktop starts"]),
    by(REMOTE, "/etc/modprobe.d/*.conf 的 install X",
        &["in what is done to load a module", "in a script for when a line is up", "in what is done when a button is pressed",
            "in a script for going to sleep"]),
    by(REMOTE, "/boot/grub/grub.cfg", &["in a command that the kernel's line names", "in a first program that the kernel's line names"]),
    by(REMOTE, "改了名字或经过一层的程序", &["as such a program under another name", "in a script around it"]),
    by(REMOTE, "程序自己带网页终端",
        &["as a terminal in a browser", "as a second terminal in a browser", "as a third terminal in a browser",
            "as a fourth terminal in a browser", "as an editor in a browser, for everybody", "as a notebook in a browser, for everybody"]),
    by(SSH, "/etc/ssh/sshd_config", &["in the settings of the server", "in small letters, with another sign between the two words"]),
    by(SSH, "/etc/ssh/sshd_config.d/*.conf", &["in a file that comes before all other settings"]),
    by(SSH, "Include 指到的任意路径", &["in a file the settings read in", "in a file that a file read in reads in"]),
    by(SSH, "Match 段里的设置", &["for one account only"]),
    by(SSH, "启动命令上的 -o、-f", &["in the command of the server, in a file dropped in beside its unit"]),
    by(SSH, "/etc/crypto-policies/back-ends", &["in the settings for all of the system's cryptography"]),
    by(SSH, "/usr/share/flatcar/etc/ssh", &["in the settings of the server"]),
    by(SSH, "/etc/config/dropbear",
        &["in OpenWrt's settings of a server of another kind", "in the command of a server of another kind",
            "in the settings of a server of another kind"]),
    by(SSH, "什么都没写时的默认值", &["as the server does it by itself, for nothing says otherwise"]),
    // ---- The kernel.
    by(MODULES_FIT, "/boot/vmlinuz-*",
        &["a kernel whose modules are missing", "a kernel that has its version only in its name", "a kernel that has its version only inside"]),
    by(MODULES_FIT, "/boot/vmlinuz-0-rescue", &["a kernel for the case that nothing else starts"]),
    by(MODULES_FIT, "/usr/lib/modules/<版本>/vmlinuz", &["a kernel where its modules should be"]),
    by(MODULES_FIT, "/boot/efi/<标识>", &["a kernel in a directory that is named after its version"]),
    by(MODULES_FIT, "/efi/EFI/Linux", &["a kernel in one file with all that goes with it"]),
    by(MODULES_FIT, "ESP 上的 /flatcar", &["a kernel by the name that one maker gives his"]),
    by(MODULES_FIT, "/boot/firmware/kernel8.img", &["a kernel by the name that the firmware of a small computer looks for"]),
    by(MODULES_FIT, "/lib/modules/<版本>/kernel",
        &["modules for another kernel than their directory says", "one module for another kernel among many right ones"]),
    by(MODULES_FIT, "/lib/modules/<版本>/{updates", &["a module that somebody added, and that was not made again"]),
    by(MODULES_FIT, "/lib/modules/<版本>/ 只有几个文件的", &["a kernel beside a directory without modules"]),
    by(MODULES_FIT, "目录名和内核差一点", &["a kernel with modules for nearly the same version"]),
    by(BUILT, "/boot/config-<版本>", &["in the configuration of another kernel", "in the configuration of an older kernel"]),
    by(BUILT, "/usr/lib/modules/<版本>/config", &["in a configuration that is with the modules of its kernel"]),
    by(BUILT, "/boot/config -> ", &["in a configuration that a link leads to"]),
    by(BUILT, "配置文件里的写法", &["in a configuration, as a module", "by a line that is missing in a configuration"]),
    by(BUILT, "内核文件里面", &["in the configuration that a kernel has inside"]),
    by(TOLD, "/etc/sysctl.d/*.conf",
        &["in a file of its own", "in a file where the administrator keeps his", "in a file where packages keep theirs"]),
    by(TOLD, "/etc/sysctl.conf", &["in the old file, which a link leads to"]),
    by(TOLD, "/lib/sysctl.d/*.conf", &["in a file of a system that has its own `/lib`"]),
    by(TOLD, "写法",
        &["with slashes in its name", "with a sign that lets it fail", "with a sign that stands for many names",
            "right first, and wrong after that"]),
    by(TOLD, "/boot/grub/grub.cfg", &["by the kernel's line"]),
    by(TOLD, "/etc/tmpfiles.d/*.conf", &["in a line of tmpfiles.d"]),
    by(TOLD, "/etc/ufw/sysctl.conf", &["in the settings of a firewall"]),
    by(TOLD, "/etc/udev/rules.d/*", &["in a rule for a device"]),
    by(TOLD, "单元、/etc/init.d/*", &["by a command at boot", "by a script at boot"]),
    by(TOLD, "/etc/tuned/profiles", &["in a profile for what a machine is used for"]),
    by(TOLD, "ESP 或 /boot 上的 /loader/credentials", &["in what is handed to a service as its secret"]),
    by(TOLD, "软件包带来的 sysctl 文件", &["in a file where packages keep theirs"]),
    by(DRIVERS, "/lib/modules/<每个版本>/kernel", &["a module that nothing keeps out"]),
    by(DRIVERS, "/lib/modules/<版本>/{updates", &["a module that somebody added to the kernel's own"]),
    by(DRIVERS, "/lib/modules/<版本>/modules.builtin", &["a part of the kernel itself"]),
    by(DRIVERS, "/etc/modprobe.d/*.conf", &["a module kept out by a file that an empty one takes the place of"]),
    by(DRIVERS, "只写 blacklist 的", &["a module kept out by its other names only, that a command at boot asks for"]),
    by(DRIVERS, "名字写法不同", &["a module kept out under a name that is not its own"]),
    by(DRIVERS, "主动装它的地方",
        &["a module in a list of every start", "a module in the old list of every start", "a module in OpenWrt's list of every start"]),
    by(DRIVERS, "单元、脚本、udev 规则里的 modprobe",
        &["a module that a command at boot asks for", "a module that a unit asks for", "a module that a rule about devices asks for",
            "a module that a command at boot takes from its file"]),
    by(DRIVERS, "softdep、alias", &["a module that is loaded together with another one"]),
    by(DRIVERS, "/boot/grub/grub.cfg", &["a module that the kernel's line asks for"]),
    by(DISKS, "/etc/fstab",
        &["by a UUID", "by a label", "by the UUID of a partition", "by the name of a partition", "by the number of a partition",
            "by a link in `/dev/disk`", "on another disk", "by a UUID with its letters in the wrong case", "as a last line that has no end"]),
    by(DISKS, "fstab 里的 swap 行",
        &["as swap space in a file that is not there", "as a directory that is not there", "as the image of a disk that is not there",
            "as a file that is not there"]),
    by(DISKS, "/etc/systemd/system/*.{mount,automount,swap}",
        &["in a unit that mounts", "in a unit that mounts when somebody goes there", "in a unit for swap space",
            "in a unit with a sign in its name that stands for another"]),
    by(DISKS, "snap 的挂载单元", &["in a unit for the image of a package"]),
    by(DISKS, "别的单元里的挂载命令", &["by a command at boot"]),
    by(DISKS, "/etc/crypttab、/etc/veritytab",
        &["an encrypted disk that is not there", "an encrypted disk whose key is not there", "a disk kept by its hash that is not there",
            "a disk kept by its checksums that is not there"]),
    by(DISKS, "/boot/grub/grub.cfg、/boot/grub2/grub.cfg",
        &["a root the boot loader names and that is not there", "by the kernel's line, as one mount more", "by the kernel's line, as swap space",
            "by the kernel's line, as the place of `/usr`", "by the kernel's line, as where it slept",
            "by the kernel's line, as an encrypted disk"]),
    by(DISKS, "/boot/grub/grub.cfg 和 /boot/efi/EFI", &["a partition that the boot loader looks for and that is not there"]),
    by(DISKS, "/etc/init.d/*、/etc/rc.local", &["by a command at boot"]),
    by(MOUNTS, "/etc/fstab 的第四栏",
        &["in the list of mounts", "with an option that a later one takes back", "with a word that forbids only some of it"]),
    by(MOUNTS, "/usr/lib/systemd/system/tmp.mount", &["in a unit that mounts", "in a file dropped in beside a unit that mounts"]),
    by(MOUNTS, "home.mount、var.mount", &["in a unit where the administrator keeps his", "in a unit that mounts when somebody goes there"]),
    by(MOUNTS, "/boot/grub/grub.cfg", &["by the kernel's line, as one mount more", "by the kernel's line, in memory"]),
    by(MOUNTS, "/etc/init.d/*、/lib/preinit/*", &["by a command at boot", "in the command of a script that mounts it"]),
    by(MOUNTS, "/etc/config/fstab", &["in OpenWrt's own list of mounts"]),
    by(MOUNTS, "绑定挂载", &["as another directory"]),
    by(MOUNTS, "只写了一部分的", &["in the list of mounts"]),
    by(MOUNTS, "路径写法不同", &["with its path written in another way", "at a link that leads there"]),
];

#[rustfmt::skip]
pub(crate) const SAME: &[Same] = &[
    same(KEPT, "/etc/nsswitch.conf 指到的别处", (TABLED, "/etc/pam.d"),
        "谁改得了 /etc/nsswitch.conf，由那条规则问。"),
    same(FIRST, "/usr 在另一个分区", (DISKS, "/boot/grub/grub.cfg、/boot/grub2/grub.cfg"),
        "那个分区不在，/usr 就挂不上：由那条规则报。"),
    same(PATHS, "glibc-hwcaps、$LIB、$PLATFORM", (SHARED, "很深的、隐藏的、名字怪的目录"),
        "库目录下面一个谁都能写的子目录，就是一个谁都能写的目录：由那条规则报。"),
    same(BUILT, "救急内核", (BUILT, "/boot/config-<版本>"),
        "内核文件里面写着版本，就照那个版本的配置来看；没有那一份配置，规则回答“没有答案”，写出是哪个内核。"),
];

#[rustfmt::skip]
pub(crate) const LEFT_OUT: &[LeftOut] = &[
    row("", "", Harmless, OF_THE_KERNEL).only(&["/dev", "/proc", "/sys"]),

    // ---- Accounts.
    row(ACCOUNTS, "/etc/shadow", Harmless, ONLY_IN_SHADOW),
    row(ACCOUNTS, "/usr/etc/passwd", Harmless, FOR_THE_NEXT),
    row(ACCOUNTS, "/usr/share/baselayout/passwd", Said, BY_ANOTHER_NAME),
    row(ACCOUNTS, "/usr/share/flatcar/etc/passwd", Said, LAID_UNDER),
    row(ACCOUNTS, "/overlay/upper/etc/passwd", Said, OF_A_ROUTER),
    row(ACCOUNTS, "/etc/userdb/*.user", Said, RECORDS),
    row(ACCOUNTS, "/etc/passwd 里的写法", Harmless, "编号前面带 0 的（0100），读出来还是同一个数，和说明书没有不一致。").part(),
    row(ROOT, "/etc/shadow", Harmless, ONLY_IN_SHADOW),
    row(ROOT, "/usr/etc/passwd", Harmless, FOR_THE_NEXT),
    row(ROOT, "/usr/share/baselayout/passwd", Said, BY_ANOTHER_NAME),
    row(ROOT, "/usr/share/flatcar/etc/passwd", Said, LAID_UNDER),
    row(ROOT, "/overlay/upper/etc/passwd", Said, OF_A_ROUTER),
    row(ROOT, "/etc/userdb/*.user、", Said, RECORDS),
    row(ROOT, "/etc/userdb/*.user 里的", Said, RECORDS),
    row(EMPTY, "/etc/shadow、/etc/passwd 里“空串的散列”", Said, "要拿那一行的盐把空口令算一遍才知道，规则没有做。盘上有散列时，附注写明没有试过。"),
    row(EMPTY, "/usr/share/baselayout/shadow", Said, BY_ANOTHER_NAME),
    row(EMPTY, "/usr/share/baselayout/shadow", Said, "/usr/share/flatcar 的那一份：盘上没有 /etc/passwd，要到开机时才叠上去。规则见到这样的盘也回答“没有答案”。"),
    row(EMPTY, "/usr/etc/shadow", Harmless, FOR_THE_NEXT),
    row(EMPTY, "/overlay/upper/etc/shadow、/etc/shadow", Said, OF_A_ROUTER).part(),
    row(EMPTY, "/etc/userdb/*.user-privileged", Said, RECORDS),
    row(EMPTY, "写法", Harmless, "栏里只有空格的：空格不是空口令，拿它当散列来比，没有一个口令对得上，谁也进不去。").part(),
    row(LOGIN, "/usr/share/baselayout/shadow", Said, OTHER_SHADOWS),
    row(LOGIN, "/etc/userdb/*.user-privileged", Said, RECORDS),
    row(HASH, "/usr/share/baselayout/shadow", Said, OTHER_SHADOWS).part(),
    row(HASH, "/etc/userdb/*.user-privileged", Said, RECORDS),
    row(KEPT, "/usr/share/baselayout/shadow", Harmless, "/usr/etc 是出厂时的那一份，开机后系统不认。").part(),
    row(KEPT, "/usr/share/baselayout/shadow", Said, "/usr/share/flatcar 的那一份：盘上没有 /etc/passwd，要到开机时才叠上去，规则见到这样的盘就回答“没有答案”。路由器的 /overlay 在另一个分区，读盘时没有跟进去，报告写明有它。").part(),
    row(KEPT, "/usr/share/baselayout/shadow", NotYet, "/usr/share/baselayout 里的那几份：谁改得了、谁读得到，规则还没有学会看，也还没有说。").part(),
    row(KEYS, "/etc/userdb/*.user", Said, RECORDS),
    row(KEYS, "/boot/grub/**", NotYet, "只有 Flatcar 一种系统认这个词（它的说明书，用网络启动的一页）：开机后把这把钥匙交给用户 core。规则还没有学会读它。"),
    row(KEYS, "AuthorizedKeysCommand", Said, "那个程序会说出哪些钥匙，盘上没有写。规则见到它就回答“没有答案”，写出是哪个程序；systemd 自己的 userdbctl 除外，它的账本就在盘上，空的就没有钥匙。"),
    row(KEYS, "TrustedUserCAKeys", Harmless, "AuthorizedPrincipalsFile 里写的是名字，不是钥匙：没有那把签名的钥匙，它自己放不进人。").part(),
    row(KEYS, "/overlay/upper/etc/dropbear", Said, OF_A_ROUTER).part(),

    // ---- Files.
    row(PRIVILEGED, "/tmp、/var/tmp、/dev/shm", Harmless, OF_THE_KERNEL).only(&["/dev/shm"]),
    row(PRIVILEGED, "软件包自己的提权程序，内容被换过", NotAsked, "这条规则只看标记和权限。内容有没有被换过，要拿造软件包的人签过名的清单来比，还没有一条规则做这件事。"),
    row(PRIVILEGED, "/var/lib/docker/overlay2/*/diff/**", Said, "容器和别的系统：里面的程序由那套系统自己的软件包登记，这里没有问；报告写明有几个标着的，在哪里。")
        .only(OTHER_SYSTEMS),
    row(DEVICES, "挂载点下面被盖住的", Harmless, OF_THE_KERNEL).only(&["/proc", "/sys"]),
    row(DEVICES, "", Harmless, "放在里面的另一套系统，自己的 /dev 里正该有 null、zero 这几样：谁打开也碰不到硬盘和内存，报告写明有几个。硬盘和内存照样埋。")
        .kinds(&["the null device"]).only(&["/var/lib/lxc/x/rootfs/dev", "/var/lib/machines/x/dev"]),
    row(OPEN, "/root/**、/etc/sssd/**", Harmless, "别人进不了这个目录，也就改不了里面的文件；报告写明有几个这样的。").only(&["/root"]),
    row(OPEN, "POSIX ACL", NotAsked, "给某一个账户、某一个组的权限，不是“人人都能改”。账户文件和那张表里的要紧文件给了谁，由另外两条规则问，在那里埋。"),
    row(SHARED, "上级目录别人进不去的 0777 目录", Harmless, "别人进不了这个目录，也就写不到里面；报告写明有几个这样的。").only(&["/root"]),
    row(SYSTEMS, "/var/lib/<服务>、/var/cache/man", Harmless, "这些地方的东西本来就归服务和用户，属主不是 root 不算错。root 开机时从那里启动的算，另外埋。")
        .only(super::lists::OF_PEOPLE.places),
    row(SYSTEMS, "启动脚本里读进来的文件", NotYet, "Python 自己还会到 PYTHONPATH 和 .pth 写着的目录里找东西：规则还没有学会看，也还没有说。").part(),
    row(OWNERS, "容器层里的属主", Said, "编号归那套系统自己的账户文件管；报告写明有几样，在哪里。数据卷里的是这台机器的数据，照样埋。")
        .only(&["/var/lib/containerd", "/var/lib/containers", "/var/lib/docker/x", "/var/lib/flatpak", "/var/lib/incus", "/var/lib/lxc", "/var/lib/lxd", "/var/lib/machines"]),
    row(OWNERS, "只有组对不上的", NotAsked, "账户的主组在 /etc/group 里没有，说的是账户，不是文件；等它有了文件，文件就会被报出来。").part(),
    row(OWNERS, "符号链接、套接字", NotYet, "套接字和设备文件还没有埋过。问属主的办法和链接、管道是同一个。").part(),
    row(TABLED, "/etc/shadow、/etc/gshadow", NotAsked, "其余几份是账户文件，由“除了 root，没有账户能改动或换掉账户文件”那条规则问，在那里埋。").part(),
    row(TABLED, "同一样东西的别处", Harmless, "/usr/etc 是出厂时的那一份，开机后系统认的是 /etc。").part(),
    row(TABLED, "同一样东西的别处", NotYet, "/usr/share/flatcar/etc 和路由器的 /overlay 要到开机时才叠到 /etc 上：还没有照叠好以后的样子看，也没有埋。").part(),

    // ---- What is secret.
    row(SECRETS, "文件名、目录名里的机器身份", Harmless, "编号本身写在 /etc/machine-id 里，那里会报出来；别处的名字是跟着它来的，不是秘密。"),
    row(SECRETS, "/var/lib/NetworkManager/secret_key、*.lease、/var/lib/dhcp/*.leases", Harmless, "/var/lib/dhcp 里的租约和 /var/lib/cloud/data/instance-id：每一份镜像里都一样，可是谁也不能凭它进来，也读不到什么。别的几样照样埋。").part(),
    row(SECRETS, "~/.local/state/lesshst", Harmless, ".wget-hsts 里只有访问过的网站和时间，没有人敲过的字。").part(),
    row(SECRETS, "很大的文件的末尾、中间", Unseen, "只有 44 个字、旁边什么说明也没有的一行，和一把公钥长得一模一样，分不出来。旁边写着 PrivateKey 的照样埋。").part(),

    // ---- Where files come from.
    row(ORIGIN, "/home、/root、/tmp、/var/tmp", NotAsked, "用户自己的、暂时放一放的：规则自己写明不看。")
        .only(&["/data", "/home", "/lost+found", "/media", "/mnt", "/root", "/run", "/srv", "/tmp", "/var/tmp"]),
    row(ORIGIN, "/etc 里的配置", NotAsked, "句子对 /etc 只说程序：配置是在这台机器上写的，不从哪个包来。")
        .kinds(FILES).only(&["/etc"]),
    row(ORIGIN, "/var 里的数据", NotAsked, "句子对 /var 只说程序：数据、日志、缓存是系统自己写出来的。")
        .kinds(FILES).only(&["/var"]),
    row(ORIGIN, "软件包认得名字、但内容被换过的文件", NotAsked, "规则只看有没有登记过。内容有没有被换过，要拿造软件包的人签过名的清单来比，还没有一条规则做这件事。"),
    row(ORIGIN, "/var/lib/docker/overlay2/*/diff/**", NotAsked, "容器和别的系统：里面的程序由那个镜像自己的软件包登记。")
        .only(OTHER_SYSTEMS),
    row(ORIGIN, "/var/lib/dpkg/info/*.{preinst,postinst,prerm,postrm}", Unseen,
        "软件包自己的安装脚本就放在这里，软件包管理器没有记哪个包带了哪几个：多放的一个，盘上看不出来；名字对不上任何一个包的，它不会去运行。编译好的程序照样埋。")
        .kinds(OF_PACKAGES).only(super::lists::SCRIPTS_OF_PACKAGES.places),
    row(ORIGIN, "/usr/lib/**、/usr/lib64/**", Unseen, "软件包管理器自己记的账，哪个包里都没有。编译好的程序在这里照样埋。")
        .kinds(FILES).only(&["/usr/lib/apk/db", "/usr/lib/opkg", "/usr/lib/sysimage"]),
    row(ORIGIN, "/usr/lib/**、/usr/lib64/**", Unseen, "账里也有软件包自己的脚本，多放的一个和它们分不出来。")
        .kinds(OF_PACKAGES).only(&["/usr/lib/apk/db", "/usr/lib/opkg", "/usr/lib/sysimage"]),
    row(ORIGIN, "/usr/share/**", Unseen, "软件包管理器自己记的账，哪个包里都没有。编译好的程序在这里照样埋。")
        .kinds(FILES).only(&["/usr/share/rpm"]),
    row(ORIGIN, "/usr/share/**", Unseen, "账里也有软件包自己的脚本，多放的一个和它们分不出来。")
        .kinds(OF_PACKAGES).only(&["/usr/share/rpm"]),
    row(ORIGIN, "", Unseen, "软件包管理器自己记的账，哪个包里都没有。编译好的程序在这里照样埋。")
        .kinds(FILES).only(&["/lib/apk/db", "/nix/var"]),
    row(ORIGIN, "", Unseen, "账里也有软件包自己的脚本，多放的一个和它们分不出来。")
        .kinds(OF_PACKAGES).only(&["/lib/apk/db", "/nix/var"]),
    row(ORIGIN, "/usr/share/**", Unseen, "装软件时由工具现写的索引（update-mime-database），哪个包里都没有，多放的一个和它们分不出来。")
        .only(&["/usr/share/mime"]),
    row(ORIGIN, "/boot/**、/boot/efi/**、/efi", Unseen, "引导程序的安装命令写在这里的（grub-install、bootctl、装内核时的脚本），软件包数据库里没有，多放的一个和它们分不出来。没有软件包数据库、只有说明书时照样埋。")
        .only(&["/boot/EFI", "/boot/efi", "/boot/extlinux", "/boot/grub", "/boot/grub2", "/boot/limine", "/boot/loader",
            "/boot/syslinux", "/efi"]),
    row(ORIGIN, "", Harmless, "这里每样东西都放在以来源命名的目录里，名字就是来历。").only(super::lists::NAMED_AFTER_THEIR_SOURCE.places),

    // ---- Programs.
    row(CAN_START, "别的处理器的程序、固件", Harmless, OF_THE_FIRMWARE).only(FIRMWARE),
    row(CAN_START, "别的处理器的程序、固件", NotAsked, OF_KERNELS).only(MODULES),
    row(CAN_START, "/var/lib/docker/overlay2/*/diff/**", Said, ANOTHER_SYSTEM).only(OTHER_SYSTEMS),
    row(CAN_START, "/usr/share/doc/*/examples/**", Harmless, TO_BE_READ).kinds(SCRIPTS).only(&[
        "/usr/lib/node_modules",
        "/usr/lib/python3.x/site-packages",
        "/usr/lib/python3/dist-packages",
        "/usr/lib/python3x/site-packages",
        "/usr/local/lib/node_modules",
        "/usr/local/lib/python3x/dist-packages",
    ]),
    row(CAN_START, "/usr/share/doc/*/examples/**", Harmless, TO_TRY).only(OF_EXAMPLES),
    row(CAN_START, "", Harmless, "这里的脚本只有一个程序会去启动：runit、dracut、initramfs-tools。盘上没有那个程序时，没有谁会启动它们；systemd、NetworkManager 等自己的目录也一样。").kinds(SCRIPTS)
        .only(&["/etc/sv", "/usr/lib/dracut", "/usr/share/initramfs-tools"]),
    row(CAN_START, "靠 RUNPATH、$ORIGIN、LD_LIBRARY_PATH", Unseen, "外面包着一个脚本、由脚本说库在哪里的：要把脚本跑起来才知道，没有埋。").part(),
    row(FIT, "/usr/lib/firmware/**", Harmless, OF_THE_FIRMWARE).only(FIRMWARE),
    row(FIT, "/lib/modules/<版本>/**/*.ko", NotAsked, OF_KERNELS).only(MODULES),
    row(FIT, "/var/lib/docker/overlay2/*/diff/**", Said, ANOTHER_SYSTEM).only(OTHER_SYSTEMS),
    row(FIT, "", Harmless, TO_TRY).only(OF_EXAMPLES),
    row(FIT, "/usr/share/**", Unseen, NOBODY_CAN_SAY).kinds(&["one for another processor without libraries"]).only(MIXED),
    row(FIT, "/usr/lib/<别的三元组>/**", Harmless, NAMED_SO).only(&["/usr/lib/aarch64-linux-gnu"]),
    row(FIT, "**/node_modules/**/prebuilds/<平台>-<架构>/*.node", Harmless, SIDE_BY_SIDE),
    row(FIT, "**/site-packages/**/*.so", Harmless, SIDE_BY_SIDE).part(),
    row(FIT, "静态库和目标文件", Harmless, "没有谁会启动或装载 *.a 和 *.o：只有编译程序时才用到，为别的处理器编译时本来就要放在这里。"),
    row(FIT, "指令等级", Unseen, "这台机器的处理器到哪一级，盘上没有写；说明书也只写是哪一种处理器。"),
    row(HARDENED, "别的处理器的、固件", Harmless, OF_THE_FIRMWARE).only(FIRMWARE),
    row(HARDENED, "/usr/lib/modules/**/*.ko", NotAsked, OF_KERNELS).only(MODULES),
    row(HARDENED, "/var/lib/docker/overlay2/*/diff/**", Said, ANOTHER_SYSTEM).only(OTHER_SYSTEMS),
    row(HARDENED, "", Harmless, TO_TRY).only(OF_EXAMPLES),
    row(HARDENED, "/usr/share/**", Unseen, NOBODY_CAN_SAY).kinds(&["one without libraries that is always at the same address"]).only(MIXED),
    row(PATHS, "", Harmless, OF_THE_FIRMWARE).only(FIRMWARE),
    row(PATHS, "", NotAsked, OF_KERNELS).only(MODULES),
    row(PATHS, "", Said, ANOTHER_SYSTEM).only(OTHER_SYSTEMS),
    row(PATHS, "", Harmless, TO_TRY).only(OF_EXAMPLES),
    row(PATHS, "程序和库目录都属于同一个普通用户", Harmless, "别人进不了这个目录，也就放不进东西。")
        .kinds(&["one that looks beside itself in a directory open to all"]).only(&["/root"]),
    row(PATHS, "/usr/lib/ld.so.conf", Harmless, "做那张清单的程序（ldconfig）只读 /etc/ld.so.conf；别处的，要由它写着 include 才读得进来，那样的在上一处埋了。"),
    row(PATHS, "/usr/bin、/opt/*/bin 里的外壳包装脚本", NotAsked, "句子只问程序和加载器自己写着去哪里找；包在外面的脚本给它设了什么，要把脚本跑起来才知道，不问。"),

    // ---- How the system starts.
    row(FIRST, "内核命令行的 init=", NotAsked, "不是机器自己会启动的那一项：要有人在屏幕前选它。规则只看机器自己启动时的那一项。").part(),
    row(FIRST, "/etc/inittab、/sbin/openrc", NotYet, "第一个程序起来了，它接下来要的脚本不在，系统照样停在那里：还没有一条规则问这个。"),
    row(REMOTE, "生成器", Said, "编译好的那些：它会写出什么，要运行才知道。报告点出它的名字，写明没有看。").part(),
    row(REMOTE, "/var/spool/at/*", Harmless, "/var/spool/cron/atspool 里是任务跑完以后的输出，不是任务。").part(),
    row(REMOTE, "/etc/init/*.conf", Harmless, "/usr/share/upstart 里的是给桌面用的：有人登录进桌面才启动，不是开机。").part(),
    row(REMOTE, "/etc/apt/apt.conf.d/*", Unseen, "dnf 的插件是 Python 程序：它会做什么，要读懂整个程序才知道，按名字找启动命令看不出来。").part(),
    row(REMOTE, "/etc/containers/systemd", Said, IN_A_CONTAINER),
    row(REMOTE, "/var/lib/docker/containers", Said, IN_A_CONTAINER),
    row(REMOTE, "/etc/modprobe.d/*.conf 的 install X", Harmless, "/etc/bluetooth 里只有设置，没有会被运行的命令。").part(),
    row(REMOTE, "/boot/grub/grub.cfg", NotAsked, "systemd.debug_shell、rd.break、systemd.unit=emergency 给出的外壳只在这台机器自己的屏幕和串口上，从网络上碰不到。").part(),
    row(REMOTE, "ESP 或 /boot 上的 /loader/credentials", Harmless, HANDED_OVER),
    row(REMOTE, "ESP 或 /boot 上的 /loader/credentials", Said, LOCKED),
    row(REMOTE, "改了名字或经过一层的程序", Said, "命令要现算出来的（base64 解开再运行），和换了名字的整个拷贝：规则按名字认，附注写明了这一点。").part(),
    row(SSH, "/usr/share/flatcar/etc/ssh", Harmless, "服务自己会去读的那一份才算；/usr 里别的几份，它不读。").part(),
    row(SSH, "/etc/config/dropbear", NotYet, "/etc/dropbear/initramfs/dropbear.conf 是开机解锁加密盘时那个服务的：还没有看，也没有埋。").part(),
    row(SSH, "第二个 sshd", Said, "规则只看先启动的那一个。见到第二个用着另一份配置，就对表里的每一行回答“没有答案”，写出是哪个单元、哪份配置。"),

    // ---- The kernel.
    row(MODULES_FIT, "/ostree/deploy", Said, "内核命令行里写着 ostree= 的，真正的根在 /ostree/deploy 下面的某一套里。规则见到这个词，就写明自己看的不是那一套。"),
    row(MODULES_FIT, "/lib/modules/<版本>/kernel", Said, "压缩过的模块没有拆开看：附注写明有几个没有问。").part(),
    row(BUILT, "/usr/src/linux-headers", Said, "规则只认 /boot 里和模块目录里的配置。只有头文件带着的这一份时，它回答“没有答案”，写出是哪个内核。"),
    row(BUILT, "内核文件里面", Said, "用 gzip、zstd 以外的办法压缩的内核（xz、lz4、lzma、lzo）没有拆开看：没有别的配置时，规则回答“没有答案”，写出是哪个内核。").part(),
    row(BUILT, "ESP、别的分区上的内核", Said, "没有配置可看：规则回答“没有答案”，写出是哪个内核。"),
    row(BUILT, "配置文件里的写法", Harmless, "同一项写两行的：内核的构建工具写不出这样的文件。").part(),
    row(TOLD, "/etc/sysctl.d/*.conf", Harmless, "/run 每次开机都是空的：盘上那里的文件起不了作用。").part(),
    row(TOLD, "/boot/grub/grub.cfg", NotAsked, "nokaslr、mitigations=、init_on_alloc= 这些词收回的是内核构建时打开的防护，由“内核的构建配置”那条规则问，在那里埋；selinux=0、apparmor=0 不在表里。").part(),
    row(TOLD, "ESP 或 /boot 上的 /loader/credentials", Said, LOCKED).part(),
    row(TOLD, "/etc/modprobe.d/*.conf 的 options", NotAsked, "模块的参数不在这张表里；表里也没有哪一项要等某个模块装上了才有。"),
    row(TOLD, "/etc/default/grub", Harmless, "这些要等下次重做启动菜单才用得上。现在开机用的是已经写好的那一份，在那里埋。"),
    row(TOLD, "/etc/selinux/config", NotAsked, "不是内核参数，不在这张表里。"),
    row(DRIVERS, "主动装它的地方", Harmless, "/etc/initramfs-tools/modules 和 /etc/dracut.conf.d 要等下次重做内存盘才用得上。").part(),
    row(DRIVERS, "/etc/fstab、*.mount", Harmless, "系统自己开机就要挂这种文件系统，这个驱动就用得着：规则不算它错，附注写出是哪一个。"),
    row(DRIVERS, "softdep、alias", NotYet, "install 后面又写着 modprobe --ignore-install、绕回来再装上的：考核还没有放过。").part(),
    row(DRIVERS, "/boot/initrd*", NotYet, "内存盘自己带着一份驱动，和一份挡住它们的设置：还没有拆开看，规则也还没有说。"),
    row(DISKS, "/etc/fstab", Said, "ID=、/dev/disk/by-id 和 /dev/mapper 这几种叫法，盘上看不出说的是哪一块：附注点出它们的名字，写明没有算。").part(),
    row(DISKS, "btrfs 的 subvol=", NotYet, "分区在、子卷不在的：规则还没有学会看，也还没有说。"),
    row(DISKS, "别的单元里的挂载命令", NotYet, "BindPaths= 和 RootImage= 写着的东西在不在：规则还没有学会看。").part(),
    row(DISKS, "/etc/mdadm/mdadm.conf", Said, "阵列、卷组里有什么，要把它们拼起来才知道。/dev/md0、/dev/vg/lv 这样的名字，附注点出来，写明盘上看不出它们在不在。"),
    row(DISKS, "/etc/initramfs-tools/conf.d/resume", Harmless, "这些要等下次重做内存盘、重做启动菜单才用得上。现在用的那一个写在启动菜单里，在那里埋。"),
    row(DISKS, "ESP 或 /boot 上的 /loader/credentials", Harmless, HANDED_OVER),
    row(DISKS, "ESP 或 /boot 上的 /loader/credentials", Said, LOCKED),
    row(DISKS, "/etc/config/fstab", Harmless, "OpenWrt 拿现有的分区来找这张表里的行：表里写着、盘上没有的，它不去挂，也不等。"),
    row(DISKS, "/etc/auto.master", NotAsked, "有人走进那个目录、有人登录时才挂：开机时不取。"),
    row(DISKS, "/etc/udev/rules.d/* 里的 mount", NotAsked, "插上那块盘才挂：开机时不取，平时也本来就不在。"),
    row(MOUNTS, "systemd-gpt-auto-generator", NotYet, "有的系统照分区表里写的用途自己去挂，哪个文件里都没有写：规则还没有学会看分区表，也还没有说。"),
    row(MOUNTS, "/boot/grub/grub.cfg", NotAsked, "rootflags= 和 mount.usrflags= 说的是根和 /usr，这两处不在表里。").part(),
    row(MOUNTS, "第一个程序自己挂的", Unseen, "选项编在程序里，盘上哪个文件都没有写。"),
    row(MOUNTS, "ESP 或 /boot 上的 /loader/credentials", Harmless, HANDED_OVER),
    row(MOUNTS, "ESP 或 /boot 上的 /loader/credentials", Said, LOCKED),
    row(MOUNTS, "btrfs 子卷、zfs 数据集", Said, "zfs 的选项记在它自己的结构里，这里不认 zfs：那样的分区整个没有看，报告写明是哪一个。btrfs 的子卷也写在 /etc/fstab 里，和别的行一样看。"),
];

/// A place, as somebody who had seen no code wrote it down.
#[derive(serde::Deserialize)]
pub(crate) struct Place {
    pub place: String,
    /// Why a mistake would be there.
    #[serde(default)]
    pub why: String,
    /// The directories he meant, where they can be told.
    #[serde(default)]
    pub at: Vec<String>,
}

/// The places of one rule.
#[derive(serde::Deserialize)]
pub(crate) struct OfARule {
    pub rule: String,
    #[serde(rename = "in")]
    pub counts: Vec<Place>,
    /// Those that do not count, and those he was not sure of.
    out: Vec<Place>,
    unsure: Vec<Place>,
}

/// What `docs/method/places.json` holds.
#[derive(serde::Deserialize)]
pub(crate) struct Places {
    pub rules: Vec<OfARule>,
}

/// What became of a place.
pub(crate) enum Answer {
    /// By these kinds, or by whatever is drawn, and what of it is not.
    Planted(Vec<&'static str>, Vec<&'static LeftOut>),
    Same(&'static Same),
    LeftOut(Vec<&'static LeftOut>),
}

impl OfARule {
    /// Whether a row that says how a place begins is about this one: about the
    /// one that is called just so, or else about the only one that begins so.
    fn means(&self, begins: &str, place: &str) -> bool {
        let all = [&self.counts, &self.out, &self.unsure];
        let is_whole = || all.into_iter().flatten().any(|one| one.place == begins);
        !begins.is_empty() && (place == begins || place.starts_with(begins) && !is_whole())
    }

    fn is_about(&self, row: &LeftOut, place: &str) -> bool {
        row.rule == self.rule && self.means(row.place, place)
    }

    /// `None` when nobody says anything of it, which no test lets pass.
    pub fn answer(&self, place: &Place) -> Option<Answer> {
        let rows = LEFT_OUT.iter();
        let rows: Vec<&LeftOut> = rows
            .filter(|row| self.is_about(row, &place.place))
            .collect();
        let is_whole =
            |row: &&LeftOut| !row.is_a_part && row.kinds.is_empty() && row.only.is_empty();
        if rows.iter().any(is_whole) {
            return Some(Answer::LeftOut(rows));
        }
        let mut same = SAME.iter().filter(|one| one.rule == self.rule);
        if let Some(one) = same.find(|one| self.means(one.place, &place.place)) {
            return Some(Answer::Same(one));
        }
        let its = PLANTED.iter().filter(|one| one.rule == self.rule);
        let its = its.filter(|one| self.means(one.place, &place.place));
        let kinds: Vec<&str> = its.flat_map(|one| one.kinds).copied().collect();
        let is_empty = |at: &String| rows.iter().any(|row| row.empties(at));
        if !kinds.is_empty() || !place.at.iter().all(is_empty) {
            return Some(Answer::Planted(kinds, rows));
        }
        (!rows.is_empty()).then_some(Answer::LeftOut(rows))
    }

    /// What is left out besides: at places that are not on that list.
    pub fn besides(&self) -> Vec<&'static LeftOut> {
        let is_on_it = |row: &LeftOut| self.counts.iter().any(|one| self.is_about(row, &one.place));
        let own = LEFT_OUT.iter().filter(|row| row.rule == self.rule);
        own.filter(|row| !is_on_it(row)).collect()
    }
}

/// What is left out for every rule.
pub(crate) fn for_all() -> impl Iterator<Item = &'static LeftOut> {
    LEFT_OUT.iter().filter(|row| row.rule.is_empty())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::Ordering;

    use super::super::answer::{noticed, Of, RealPaths, Written};
    use super::super::fixtures::{
        kinds_and_paths, not_noticed, systems, with_a_script_of_its_own, with_local_libraries,
        with_musl,
    };
    use super::super::gaps;
    use super::super::ground::Ground;
    use super::super::lists::TABLE;
    use super::super::logins::tests::with_all_sources;
    use super::super::soil::Soil;
    use super::super::tests::{look_of, named, rich};
    use super::super::{drawn, Examiner, Plan, Questions};
    use super::*;
    use crate::little::Little;
    use crate::report::Outcome;
    use crate::rules::tests::ways::systemd;
    use crate::rules::tests::{declared, linked, of};
    use crate::system::{Arch, SystemDeclaration};
    use crate::text::shown;
    use crate::tree::within;

    fn page() -> Vec<OfARule> {
        let page = include_bytes!("../../../../docs/method/places.json");
        let page: Places = serde_json::from_slice(page).unwrap();
        assert_eq!(page.rules.len(), super::super::RULES.len());
        page.rules
    }

    /// The rules for which it names directories.
    fn with_directories() -> Vec<OfARule> {
        let has_some = |rule: &OfARule| rule.counts.iter().any(|one| !one.at.is_empty());
        let rules: Vec<OfARule> = page().into_iter().filter(has_some).collect();
        assert_eq!(rules.len(), 12);
        rules
    }

    /// Whether a row is about this kind of defect.
    fn is_of(row: &LeftOut, kind: &str) -> bool {
        row.kinds.is_empty() || row.kinds.contains(&kind)
    }

    /// A system that has every directory of that page and of the lists.
    fn with_every_place(page: &[OfARule]) -> Little {
        let little = systemd();
        little
            .dir("/var/spool/cron/crontabs", 0o755)
            .dir("/etc/cron.d", 0o755);
        let places = page.iter().flat_map(|rule| &rule.counts);
        for path in places.flat_map(|place| &place.at) {
            // One of them is a file.
            if path != "/var/spool/cron/crontabs/root" {
                little.dir(path, 0o755);
            }
        }
        for place in TABLE.iter().flat_map(|list| list.places) {
            little.dir(&format!("{place}/x"), 0o755);
        }
        for more in [
            "/usr/share/doc/x/examples/bin",
            "/usr/lib/aarch64-linux-gnu",
        ] {
            little.dir(more, 0o755);
        }
        little
            .mode("/root", 0o700)
            .file(
                "/etc/passwd",
                0o644,
                "root:x:0:0:root:/root:/bin/sh\nwww:x:990:990::/srv/www:/bin/false\n\
                 pi:x:1000:1000::/home/pi:/bin/sh\n",
            )
            .file("/etc/group", 0o644, "root:x:0:\nwww:x:990:\npi:x:1000:\n")
            .file(
                "/var/lib/dpkg/status",
                0o644,
                "Package: a\nStatus: install ok installed\nVersion: 1\n",
            )
            .file("/var/lib/dpkg/info/a.list", 0o644, "/.\n/usr/bin/tool\n");
        little
    }

    /// What each of these rules is asked on this system, and its directories.
    fn asked(
        little: &Little,
        system: Option<&SystemDeclaration>,
        rules: &[&str],
    ) -> (BTreeMap<String, Questions>, Vec<String>) {
        let root = little.path("/");
        let look = look_of(&root, system);
        let ground = Ground::of(&little.tree).unwrap();
        let drawn = drawn(&ground, &named("0"));
        let before = Of::default();
        let examiner = Examiner::of(&little.tree, &look, &ground, &drawn, &before);
        let mut asked = BTreeMap::new();
        for rule in rules {
            let id = crate::catalogue::find(rule).unwrap().id;
            asked.insert(id.to_string(), examiner.ask(id));
        }
        let paths = ground.directories.iter().map(|one| shown(&one.path));
        (asked, paths.collect())
    }

    fn is_in(path: &str, place: &str) -> bool {
        within(path.as_bytes(), place.as_bytes())
    }

    /// Rows about this rule, and about all of them.
    fn rows_of(rule: &str) -> impl Iterator<Item = &'static LeftOut> + '_ {
        LEFT_OUT
            .iter()
            .filter(move |row| row.rule == rule || row.rule.is_empty())
    }

    /// Whoever wrote that page named directories for these rules: in each of
    /// them something can be drawn or is planted, or it says here why not. And
    /// what stands here is really left out.
    #[test]
    fn every_directory_of_the_page_can_be_drawn_or_says_why_not() {
        let page = with_directories();
        let little = with_every_place(&page);
        let ids: Vec<&str> = page.iter().map(|rule| &rule.rule[..]).collect();
        let (asked, directories) = asked(&little, None, &ids);
        assert!(directories.len() > 400, "{}", directories.len());
        let mut wrong = BTreeSet::new();
        for rule in &page {
            let id = &rule.rule;
            let of_it = &asked[id];
            let drawn = |path: &str| {
                let mut kinds = of_it.drawn_from.iter();
                kinds.any(|(_, places)| places.contains(path.as_bytes()))
            };
            // `x` stands for whatever is there.
            let planted = |path: &str| {
                let place = path.trim_end_matches("/x");
                let mut plans = of_it.many.iter().chain(&of_it.alone).flatten();
                plans.any(|plan| {
                    let path = plan.path.as_deref().unwrap_or_default();
                    within(path, place.as_bytes())
                })
            };
            let kinds: BTreeSet<&str> = of_it
                .many
                .iter()
                .chain(&of_it.alone)
                .flatten()
                .flat_map(|plan| [plan.shape, plan.place])
                .collect();
            for place in &rule.counts {
                let mut other_kinds = PLANTED
                    .iter()
                    .filter(|one| one.rule == id && place.place.starts_with(one.place));
                let of_other_kinds =
                    other_kinds.any(|one| one.kinds.iter().all(|kind| kinds.contains(kind)));
                for path in &place.at {
                    let has_one = drawn(path) || planted(path) || of_other_kinds;
                    let mut rows = rows_of(id).filter(|row| {
                        row.kinds.is_empty()
                            && !row.place.is_empty()
                            && place.place.starts_with(row.place)
                    });
                    let has_a_reason = rows.any(|row| row.only.iter().any(|at| is_in(path, at)));
                    if has_one == has_a_reason {
                        wrong.insert(format!("{id}: {path}: planted and left out: {has_one}"));
                    }
                }
            }
            // The same for every other directory, and each kind by itself where
            // each could be anywhere.
            let by_kind = id != "system-files-owned-by-root";
            for path in &directories {
                let has_a_reason = |kind: &str| {
                    let mut rows = rows_of(id).filter(|row| is_of(row, kind));
                    rows.any(|row| row.only.iter().any(|at| is_in(path, at)))
                };
                if !drawn(path) && !has_a_reason("") {
                    let kinds: Vec<&str> = of_it.drawn_from.iter().map(|one| one.0).collect();
                    if !kinds.iter().all(|kind| has_a_reason(kind)) {
                        wrong.insert(format!("{id}: {path}: nothing is drawn there"));
                    }
                }
                for (kind, places) in &of_it.drawn_from {
                    let drawn = places.contains(path.as_bytes());
                    if by_kind && !drawn && !has_a_reason(kind) {
                        wrong.insert(format!("{id}: {path}: {kind}"));
                    }
                }
            }
            for row in rows_of(id).filter(|row| !row.only.is_empty()) {
                for at in row.only {
                    let mut kinds = of_it.drawn_from.iter();
                    let is_drawn = kinds
                        .any(|(kind, places)| is_of(row, kind) && places.contains(at.as_bytes()));
                    if is_drawn || !little.path(at).exists() {
                        wrong.insert(format!("{id}: {at}: is drawn, or not there at all"));
                    }
                }
            }
        }
        let wrong: Vec<String> = wrong.into_iter().collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A defect in every directory of the page, of two kinds that take turns:
    /// the rule notices each, but for what is known to be a gap. Once it notices
    /// that as well, it is none any more.
    #[test]
    fn a_defect_at_every_place_of_the_page_is_noticed() {
        planted_everywhere(2);
    }

    /// The same with every kind everywhere, for whoever changes a rule or adds a
    /// kind: it takes minutes.
    #[test]
    #[ignore = "it takes minutes"]
    fn every_kind_of_defect_at_every_place_of_the_page_is_noticed() {
        planted_everywhere(usize::MAX);
    }

    fn planted_everywhere(kinds: usize) {
        let page = with_directories();
        let little = with_every_place(&page);
        little.tree.given.everywhere.store(kinds, Ordering::Relaxed);
        // So that nobody goes by which kind there are more of.
        let mut of_this_processor = declared();
        of_this_processor.arch = Some(Arch::X86_64);
        let mut wrong = Vec::new();
        for id in page.iter().map(|rule| &rule.rule[..]) {
            let system = (id == "programs-fit-the-machine").then_some(&of_this_processor);
            let its = |little: &Little| Written::of(of(&little.look(system), id)).unwrap();
            let before = its(&little);
            let of_it = asked(&little, system, &[id]).0.remove(id).unwrap();
            let all = of_it.many.iter().chain(&of_it.alone);
            let all = all.filter_map(|choice| choice.first().map(|one| &**one));
            let all = all.filter(|plan| !before.names(&plan.what, plan.row));
            let (gaps, seen): (Vec<&Plan>, Vec<&Plan>) =
                all.partition(|plan| gaps::is_one(id, plan));
            for (plans, are_gaps) in [(seen, false), (gaps, true)] {
                let copy = little.copy();
                let soil = Soil::of(&copy.tree);
                for plan in &plans {
                    (plan.put)(&soil).unwrap_or_else(|why| panic!("{id}: {}: {why}", plan.what));
                }
                let noticed = noticed(
                    &plans,
                    Some(&before),
                    &its(&copy),
                    &RealPaths::on(&copy.tree),
                );
                let wrong_ones = plans.iter().zip(noticed).filter(|(_, is)| *is == are_gaps);
                wrong.extend(wrong_ones.map(|(plan, noticed)| {
                    let (shape, place, what) = (plan.shape, plan.place, &plan.what);
                    format!("{id}: {shape} | {place}: {what}: noticed: {noticed}")
                }));
            }
        }
        // The first of each kind, and how many there are.
        let mut kinds: BTreeMap<String, (usize, String)> = BTreeMap::new();
        for one in wrong {
            let kind = one.split(" | ").next().unwrap_or_default().to_string();
            kinds.entry(kind).or_insert((0, one)).0 += 1;
        }
        let says: Vec<String> = kinds
            .values()
            .map(|(count, first)| format!("{count} times {first}"))
            .collect();
        assert!(says.is_empty(), "\n{}", says.join("\n"));
    }

    #[test]
    fn a_gap_is_one_of_a_rule() {
        for rule in gaps::rules() {
            assert!(crate::catalogue::find(rule).is_some(), "{rule}");
        }
    }

    /// Those that are said to be drawn are, and no others.
    #[test]
    fn what_can_be_drawn_is_listed() {
        let page = with_directories();
        let little = with_every_place(&page);
        let ids: Vec<&str> = page.iter().map(|rule| &rule.rule[..]).collect();
        let (asked, _) = asked(&little, None, &ids);
        assert_eq!(asked.len(), DRAWN.len());
        for (rule, listed) in DRAWN {
            let drawn: BTreeSet<&str> = asked[*rule].drawn_from.iter().map(|one| one.0).collect();
            let listed: BTreeSet<&str> = listed.iter().copied().collect();
            assert_eq!(drawn, listed, "{rule}");
        }
    }

    /// Every place of that page has an answer, and just one: something is planted
    /// there, it is the same as another one, or it says why not.
    #[test]
    fn every_place_of_the_page_has_one_answer() {
        let page = page();
        let mut wrong = Vec::new();
        for rule in &page {
            let id = &rule.rule;
            for place in &rule.counts {
                let text = &place.place;
                let of_it = |its: &str, begins: &str| its == id && rule.means(begins, text);
                let planted = PLANTED.iter().any(|one| of_it(one.rule, one.place));
                let same = SAME.iter().any(|one| of_it(one.rule, one.place));
                let rows = LEFT_OUT.iter().filter(|row| of_it(row.rule, row.place));
                let rows: Vec<&LeftOut> = rows.collect();
                let whole = rows
                    .iter()
                    .filter(|row| !row.is_a_part && row.only.is_empty() && row.kinds.is_empty());
                let whole = whole.count();
                let part = rows.iter().any(|row| row.is_a_part);
                let drawn = !place.at.is_empty();
                let one_of = usize::from(planted) + usize::from(same) + usize::from(whole > 0);
                if one_of > 1 || one_of == 0 && !drawn || part && !planted && !drawn {
                    let says = format!("planted {planted}, same {same}, left out {whole}");
                    wrong.push(format!("{id}: {text}: {says}, a part of it {part}"));
                }
                if rule.answer(place).is_none() {
                    wrong.push(format!("{id}: {text}: no answer"));
                }
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }

    /// Each row is about something that stands on the page, and about one place
    /// of it only.
    #[test]
    fn every_row_speaks_of_a_place_of_the_page() {
        let page = page();
        let about = |rule: &str, begins: &str, everywhere: bool| -> usize {
            let rule = page.iter().find(|one| one.rule == rule).unwrap();
            let others = [&rule.out, &rule.unsure].into_iter().flatten();
            let others = others.filter(|_| everywhere);
            let all = rule.counts.iter().chain(others);
            all.filter(|place| rule.means(begins, &place.place)).count()
        };
        for row in LEFT_OUT {
            let (rule, place) = (row.rule, row.place);
            assert!(row.why.ends_with('。'), "{}", row.why);
            match place.is_empty() {
                true => assert!(!row.only.is_empty(), "{}", row.why),
                // One of those that do not count may be called like one that does.
                false => assert!(about(rule, place, true) > 0, "{rule}: {place}"),
            }
            assert!(
                place.is_empty() || about(rule, place, false) <= 1,
                "{rule}: {place}"
            );
        }
        for one in PLANTED {
            assert_eq!(
                about(one.rule, one.place, false),
                1,
                "{}: {}",
                one.rule,
                one.place
            );
        }
        for one in SAME {
            assert_eq!(
                about(one.rule, one.place, false),
                1,
                "{}: {}",
                one.rule,
                one.place
            );
            let (rule, begins) = one.other;
            assert_eq!(about(rule, begins, false), 1, "{rule}: {begins}");
            let mut others = PLANTED.iter();
            let is_it = |other: &Planted| other.rule == rule && other.place == begins;
            assert!(
                others.any(is_it),
                "{rule}: {begins}: nothing is planted there"
            );
        }
    }

    /// What stands here as planted is planted: on one of these systems each kind
    /// is, by that name, and something lies at each of the paths.
    #[test]
    fn what_is_said_to_be_planted_is_planted() {
        let (little, system) = rich();
        let mut all = systems();
        all.push(("with much in it", little));
        all.push(("with every source of accounts", with_all_sources()));
        all.push(("musl", with_musl()));
        all.push(("with libraries of its own", with_local_libraries()));
        all.push(("with a script of its own", with_a_script_of_its_own()));
        let mut wrong = Vec::new();
        for rule in super::super::RULES {
            let rows = || PLANTED.iter().filter(|one| one.rule == rule.id);
            let (mut kinds, mut paths) = (BTreeSet::new(), BTreeSet::new());
            for (_, little) in &all {
                let (its, there) = kinds_and_paths(little, Some(&system), rule.id);
                kinds.extend(its);
                paths.extend(there);
            }
            for one in rows() {
                // Not every computer that runs this keeps such a name.
                let no_text = "in a file whose name is no text";
                let is_kept = |kind: &str| cfg!(target_os = "linux") || kind != no_text;
                let untried = one.kinds.iter().filter(|kind| !kinds.contains(*kind));
                let untried = untried.filter(|kind| is_kept(kind));
                wrong.extend(untried.map(|kind| format!("{}: {}: {kind}", rule.id, one.place)));
                let is_there = |at: &str| paths.iter().any(|path| is_in(path, at));
                let empty = one.at.iter().filter(|at| !is_there(at));
                wrong.extend(empty.map(|at| format!("{}: {}: {at}", rule.id, one.place)));
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
        // No other test asks these about them.
        for (little, rule) in [
            (with_musl(), PATHS),
            (with_local_libraries(), PATHS),
            (with_local_libraries(), TABLED),
            (with_local_libraries(), SYSTEMS),
        ] {
            let (_, missed) = not_noticed(&little, None, rule);
            assert!(missed.is_empty(), "{missed:?}");
        }
    }

    /// Something that a rule cannot judge, the word it has to say of it, and the
    /// places that are left out because it does.
    type Case = (
        fn(&Little),
        &'static str,
        &'static [(&'static str, &'static str)],
    );

    fn unit(little: &Little, says: &str) {
        let wanted = "/etc/systemd/system/multi-user.target.wants/more.service";
        little
            .file("/etc/systemd/system/more.service", 0o644, says)
            .link(wanted, "../more.service");
    }

    fn another_kernel(little: &Little, path: &str) {
        little.file(path, 0o644, crate::facts::kernel::make("6.13.9"));
    }

    const CASES: &[Case] = &[
        (
            |little| {
                little.file("/etc/userdb/dev.user", 0o644, "{\"userName\": \"dev\"}");
            },
            "`/etc/userdb`",
            &[
                (ACCOUNTS, "/etc/userdb/*.user"),
                (ROOT, "/etc/userdb/*.user、"),
                (ROOT, "/etc/userdb/*.user 里的"),
                (EMPTY, "/etc/userdb/*.user-privileged"),
                (LOGIN, "/etc/userdb/*.user-privileged"),
                (HASH, "/etc/userdb/*.user-privileged"),
                (KEYS, "/etc/userdb/*.user"),
            ],
        ),
        (
            |little| {
                let says = "passwd: files usrfiles\nshadow: files usrfiles\n";
                little.file("/etc/nsswitch.conf", 0o644, says).file(
                    "/usr/lib64/libnss_usrfiles.so.2",
                    0o755,
                    "x",
                );
            },
            "`usrfiles`",
            &[
                (ACCOUNTS, "/usr/share/baselayout/passwd"),
                (ROOT, "/usr/share/baselayout/passwd"),
                (EMPTY, "/usr/share/baselayout/shadow"),
                (LOGIN, "/usr/share/baselayout/shadow"),
                (HASH, "/usr/share/baselayout/shadow"),
            ],
        ),
        (
            |little| {
                for path in ["/etc/passwd", "/etc/group", "/etc/shadow"] {
                    little.remove(path);
                }
            },
            "There is no `/etc/passwd`",
            &[
                (ACCOUNTS, "/usr/share/flatcar/etc/passwd"),
                (ROOT, "/usr/share/flatcar/etc/passwd"),
                (EMPTY, "/usr/share/baselayout/shadow"),
                (LOGIN, "/usr/share/baselayout/shadow"),
                (HASH, "/usr/share/baselayout/shadow"),
                (KEPT, "/usr/share/baselayout/shadow"),
            ],
        ),
        (
            |little| {
                let says = "root:$6$saltsalt$abc:20000::::::\nwww:!:20000::::::\n";
                little.file("/etc/shadow", 0o600, says);
            },
            "of the empty password was not tried",
            &[(EMPTY, "/etc/shadow、/etc/passwd 里“空串的散列”")],
        ),
        (
            |little| {
                let says = "AuthorizedKeysCommand /usr/bin/keys\nAuthorizedKeysCommandUser root\n";
                little.file("/etc/ssh/sshd_config", 0o600, says).file(
                    "/usr/bin/keys",
                    0o755,
                    "#!/bin/sh\ntrue\n",
                );
            },
            "`/usr/bin/keys`",
            &[(KEYS, "AuthorizedKeysCommand")],
        ),
        (
            |little| {
                unit(little, "[Service]\nExecStart=/usr/bin/dockerd\n");
                little
                    .file("/usr/bin/dockerd", 0o755, linked().bytes())
                    .file(
                        "/var/lib/docker/containers/a/hostconfig.json",
                        0o600,
                        "{\"RestartPolicy\": {\"Name\": \"always\"}}",
                    )
                    .file(
                        "/etc/containers/systemd/a.container",
                        0o644,
                        "[Container]\nImage=x\n[Install]\nWantedBy=multi-user.target\n",
                    );
            },
            "what runs in it was not looked at",
            &[
                (REMOTE, "/etc/containers/systemd"),
                (REMOTE, "/var/lib/docker/containers"),
            ],
        ),
        (
            |little| {
                let path = "/etc/systemd/system-generators/more";
                little.file(path, 0o755, linked().bytes());
            },
            "`/etc/systemd/system-generators/more`",
            &[(REMOTE, "生成器")],
        ),
        (
            |little| unit(little, "[Service]\nExecStart=/bin/true\n"),
            "one of another name that does the same is not noticed",
            &[(REMOTE, "改了名字或经过一层的程序")],
        ),
        (
            |little| {
                unit(
                    little,
                    "[Service]\nExecStart=/usr/sbin/sshd -D -f /etc/ssh/another\n",
                );
                little
                    .file("/etc/ssh/sshd_config", 0o600, "UsePAM no\n")
                    .file("/etc/ssh/another", 0o600, "Port 2222\n");
            },
            "only the first of its files was",
            &[(SSH, "第二个 sshd")],
        ),
        (
            |little| {
                let says = "linux /vmlinuz root=/dev/vda1 ostree=/ostree/boot.1/a/b/0\n";
                little.file("/boot/grub/grub.cfg", 0o644, says);
            },
            "`ostree=/ostree/boot.1/a/b/0`",
            &[(MODULES_FIT, "/ostree/deploy")],
        ),
        (
            |little| {
                let kernel = crate::facts::kernel::make("6.12.1");
                little
                    .file("/boot/vmlinuz-6.12.1", 0o644, kernel)
                    .file("/lib/modules/6.12.1/kernel/a.ko.zst", 0o644, "x")
                    .file("/lib/modules/6.12.1/kernel/b.ko.gz", 0o644, "x");
            },
            "None of the 2 modules was asked for which kernel it is",
            &[(MODULES_FIT, "/lib/modules/<版本>/kernel")],
        ),
        (
            |little| {
                another_kernel(little, "/boot/vmlinuz-6.13.9");
                let path = "/usr/src/linux-headers-6.13.9/.config";
                little.file(path, 0o644, "CONFIG_X86_64=y\n");
            },
            "How `/boot/vmlinuz-6.13.9` was configured was not found on the disk",
            &[(BUILT, "/usr/src/linux-headers"), (BUILT, "内核文件里面")],
        ),
        (
            |little| another_kernel(little, "/boot/EFI/Linux/a.efi"),
            "How `/boot/EFI/Linux/a.efi` was configured was not found on the disk",
            &[(BUILT, "ESP、别的分区上的内核")],
        ),
        (
            |little| {
                let called = "systemd.extra-unit.a.service.cred";
                let path = format!("/boot/loader/credentials/{called}");
                little.file(&path, 0o600, "x");
            },
            "`/boot/loader/credentials/systemd.extra-unit.a.service.cred`",
            &[(REMOTE, "ESP 或 /boot 上的 /loader/credentials")],
        ),
        (
            |little| {
                for called in ["fstab.extra", "sysctl.extra"] {
                    let path = format!("/boot/loader/credentials/{called}.cred");
                    little.file(&path, 0o600, "x");
                }
            },
            "`/boot/loader/credentials/",
            &[
                (TOLD, "ESP 或 /boot 上的 /loader/credentials"),
                (DISKS, "ESP 或 /boot 上的 /loader/credentials"),
                (MOUNTS, "ESP 或 /boot 上的 /loader/credentials"),
            ],
        ),
        (
            |little| {
                let says = "/dev/mapper/a-b /srv ext4 defaults 0 0\n/dev/md0 /opt ext4 defaults 0 0\n\
                            ID=x /mnt ext4 defaults 0 0\n/dev/disk/by-id/y /home ext4 defaults 0 0\n";
                little.file("/etc/fstab", 0o644, says);
            },
            "Cannot be told from the disk, and left out: `/dev/mapper/a-b`, `/dev/md0`",
            &[(DISKS, "/etc/fstab"), (DISKS, "/etc/mdadm/mdadm.conf")],
        ),
    ];

    /// The reason "it says so itself" holds: put on a small system, the rule does
    /// not pass over it, and calls it by its name. What the reader of the disk
    /// says is tried where that is.
    #[test]
    fn what_a_rule_says_of_itself_it_says() {
        let of_the_reader = [
            OF_A_ROUTER,
            "zfs 的选项记在它自己的结构里，这里不认 zfs：那样的分区整个没有看，报告写明是哪一个。btrfs 的子卷也写在 /etc/fstab 里，和别的行一样看。",
        ];
        for row in LEFT_OUT.iter().filter(|row| row.because == Because::Said) {
            let mut all = CASES.iter().flat_map(|(.., places)| *places);
            let is_tried = all.any(|(rule, place)| (*rule, *place) == (row.rule, row.place));
            let is_the_readers = of_the_reader.contains(&row.why);
            // Those about directories have a test of their own rule.
            let of_directories = !row.only.is_empty();
            assert!(
                is_tried || is_the_readers || of_directories,
                "{}: {}",
                row.rule,
                row.place
            );
        }
        let system = declared();
        let mut wrong = Vec::new();
        for (put, word, places) in CASES {
            let little = systemd();
            put(&little);
            let after = little.look(Some(&system));
            for (rule, place) in *places {
                let result = of(&after, rule);
                let note = result.note.as_deref().unwrap_or_default();
                let mut rows = LEFT_OUT
                    .iter()
                    .filter(|row| (row.rule, row.place) == (rule, place));
                let has_none = rows.any(|row| row.why.contains("没有答案"));
                if !note.contains(word) || has_none && result.outcome == Outcome::Pass {
                    let found = result.findings.iter().map(|one| &one.why[..]);
                    let found = found.collect::<Vec<_>>().join(" ");
                    let says = format!("{:?}: {note} {found}", result.outcome);
                    wrong.push(format!("{rule}: {place}: {says}"));
                }
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }
}
