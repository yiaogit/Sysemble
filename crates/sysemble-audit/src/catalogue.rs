//! The rules: what each looks for, why, and which published requirements it
//! has to do with.
//!
//! The references say what a rule is related to. None of them says that a
//! system fulfils a requirement: that takes more than a look at its disk.

/// How much is at stake. A check says from which one on a finding fails it.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Low,
    Medium,
    High,
    Critical,
}

/// What a rule needs besides the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    Nothing,
    /// The maker's declaration; without one the rule does not apply.
    Declaration,
    /// The declaration's components, or a package database.
    Origins,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Text {
    pub en: &'static str,
    pub zh: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub id: &'static str,
    pub group: &'static str,
    pub severity: Severity,
    pub needs: Needs,
    /// What holds when the rule passes.
    pub title: Text,
    /// What happens otherwise.
    pub why: Text,
    pub references: &'static [&'static str],
}

macro_rules! rule {
    ($id:literal, $group:literal, $severity:ident, $needs:ident,
     $en:literal / $zh:literal, $why_en:literal / $why_zh:literal, [$($reference:literal),* $(,)?]) => {
        Rule {
            id: $id,
            group: $group,
            severity: Severity::$severity,
            needs: Needs::$needs,
            title: Text { en: $en, zh: $zh },
            why: Text { en: $why_en, zh: $why_zh },
            references: &[$($reference),*],
        }
    };
}

/// All of them, in the order a report lists them.
pub const RULES: &[Rule] = &[
    // ---- Accounts.
    rule!("accounts-as-declared", "accounts", High, Declaration,
        "Every account in the account files is in the declaration, with the same number"
            / "账户文件里的每个账户都写在说明书里，编号也一致",
        "An account nobody knows about can be a way in that nobody watches."
            / "没人知道的账户，可能就是没人看着的入口。",
        ["NIST SP 800-53: AC-2", "CIS Controls v8: 5.1", "CRA Annex I, Part I (2)(d)", "ETSI EN 304 626 V1.0.1 (draft): MI-ACCS"]),
    rule!("one-root-account", "accounts", High, Nothing,
        "No account in the account files but root has the number 0, or may use a range with 0 in it"
            / "账户文件里，除了 root，没有账户的编号是 0，也没有账户用得上带着 0 的一段编号",
        "An account with the number 0, or that may use it, is root under another name."
            / "编号是 0、或者用得上 0 的账户，就是换了名字的 root。",
        ["NIST SP 800-53: AC-6(5)", "CIS Controls v8: 5.4", "CRA Annex I, Part I (2)(d)", "ETSI EN 304 626 V1.0.1 (draft): MI-PRIV", "ETSI EN 304 626 V1.0.1 (draft): MI-ACCS"]),
    rule!("no-empty-password", "accounts", Critical, Nothing,
        "No account in the account files has an empty password"
            / "账户文件里没有口令为空的账户",
        "Anyone who reaches a login that takes empty passwords is in."
            / "登录界面只要收空口令，碰得到它的人就进得去。",
        ["NIST SP 800-53: IA-5(1)", "CIS Controls v8: 5.2", "CRA Annex I, Part I (2)(d)", "ETSI EN 304 626 V1.0.1 (draft): MI-AUTH-1", "ETSI EN 304 626 V1.0.1 (draft): MI-CRED"]),
    rule!("password-login-as-declared", "accounts", High, Declaration,
        "Of the accounts in the account files, only those declared to log in with a password have one that works"
            / "账户文件里，只有说明书写了用口令登录的账户，才有能用的口令",
        "A password in an image is the same on every copy of it."
            / "写进镜像的口令，每一份镜像都一样。",
        ["NIST SP 800-53: IA-5", "CIS Controls v8: 4.7", "CRA Annex I, Part I (2)(b)", "ETSI EN 304 626 V1.0.1 (draft): MI-ACCS"]),
    rule!("password-hash-strong", "accounts", Medium, Nothing,
        "Every password in the account files is kept with a slow hash"
            / "账户文件里的每个口令都用慢散列保存",
        "A copied password file can be tried out quickly."
            / "口令文件被拷走后，很快就能试出来。",
        ["NIST SP 800-53: IA-5(1)", "CRA Annex I, Part I (2)(e)", "ETSI EN 304 626 V1.0.1 (draft): MI-CRED", "ETSI EN 304 626 V1.0.1 (draft): MI-CRYP"]),
    rule!("account-files-protected", "accounts", High, Nothing,
        "No account but root can change or replace the account files, or read the password hashes in them"
            / "除了 root，没有账户能改动或换掉账户文件，也没有账户读得到里面的口令散列",
        "Whoever can write them can become root; whoever can read the hashes can try them out."
            / "写得了的人能变成 root，读得到散列的人能拿去试。",
        ["NIST SP 800-53: AC-6(1)", "CIS Controls v8: 3.3", "CRA Annex I, Part I (2)(e)", "ETSI EN 304 626 V1.0.1 (draft): MI-CRED", "ETSI EN 304 626 V1.0.1 (draft): MI-ACSD"]),
    rule!("login-keys-as-declared", "accounts", High, Declaration,
        "Only accounts that are declared to log in have keys where an SSH server looks, or get some at the first start"
            / "只有说明书写了可以登录的账户，才在 SSH 服务会去找的地方有钥匙，或者第一次启动时得到钥匙",
        "A key left in an image opens every copy of it."
            / "留在镜像里的一把钥匙，能打开它的每一份拷贝。",
        ["NIST SP 800-53: IA-5", "CIS Controls v8: 5.1", "CRA Annex I, Part I (2)(d)", "ETSI EN 304 626 V1.0.1 (draft): MI-ACCS"]),
    // ---- Files.
    rule!("privileged-programs-accounted-for", "files", High, Origins,
        "Every program marked to give whoever starts it more rights is declared, or its package brought it so marked"
            / "每个标着“谁启动它就多给权限”的程序，都写进了说明书，或是它的软件包带来时就这样标着",
        "A hidden one can be a back door to root."
            / "藏着的一个，可能就是通向 root 的后门。",
        ["NIST SP 800-53: AC-6(1)", "CIS Controls v8: 4.8", "CRA Annex I, Part I (2)(j)", "ETSI EN 304 626 V1.0.1 (draft): MI-PRIV"]),
    rule!("no-file-anyone-can-change", "files", High, Nothing,
        "No file that everybody gets to can be changed by everybody"
            / "人人都够得着的文件里，没有一个是人人都能改的",
        "What starts or configures the system must not be open to every program on it."
            / "启动或配置系统的东西，不能让系统里的每个程序都改得了。",
        ["NIST SP 800-53: AC-6(1)", "CIS Controls v8: 3.3", "CRA Annex I, Part I (2)(f)", "ETSI EN 304 626 V1.0.1 (draft): MI-ACSD", "ETSI EN 304 626 V1.0.1 (draft): MI-ISO-4"]),
    rule!("shared-directories-safe", "files", Medium, Nothing,
        "Every directory everybody can write to has the sticky bit, and is declared where there is a declaration"
            / "人人可写的目录都带粘滞位；有说明书时，还都写在里面",
        "Otherwise one program can put its own file in the place of another's."
            / "不然一个程序可以拿自己的文件换掉别人的。",
        ["NIST SP 800-53: AC-6(1)", "CIS Controls v8: 3.3", "CRA Annex I, Part I (2)(f)", "ETSI EN 304 626 V1.0.1 (draft): MI-ISO-4"]),
    rule!("system-files-owned-by-root", "files", High, Nothing,
        "What is in the directories of the system belongs to root, and nobody else can change what root is found to start at boot"
            / "系统目录里的东西都属于 root；查得出 root 开机时会运行的东西，别人改不了",
        "Their owner can replace them, and with them the system."
            / "所有者可以把它们换掉，也就换掉了系统。",
        ["NIST SP 800-53: CM-5(6)", "CIS Controls v8: 3.3", "CRA Annex I, Part I (2)(f)", "ETSI EN 304 626 V1.0.1 (draft): MI-PRIV"]),
    rule!("every-owner-exists", "files", Low, Nothing,
        "Every owner and every group of a file is one the account files have or the system gives out itself"
            / "每个文件的所有者和组，账户文件里都有，或者是系统自己发放的",
        "The next account that gets that number gets the file."
            / "下一个拿到这个编号的账户，会连文件一起拿到。",
        ["NIST SP 800-53: AC-6(1)", "CIS Controls v8: 5.1", "ETSI EN 304 626 V1.0.1 (draft): MI-ISO-4"]),
    rule!("sensitive-files-protected", "files", High, Nothing,
        "Of the files in its table, nobody but root can change what the system goes by, and not everybody can read what is secret"
            / "这张表里的文件：系统照着办的，除了 root 谁也改不了；秘密的，不是谁都读得到",
        "Whoever can change what root goes by is root, and a secret that everybody reads is none."
            / "改得了 root 照着办的东西，就等于是 root；谁都读得到的秘密，就不是秘密了。",
        ["NIST SP 800-53: AC-6(1)", "CIS Controls v8: 3.3", "CRA Annex I, Part I (2)(f)",
         "ETSI EN 304 626 V1.0.1 (draft): MI-PRIV", "ETSI EN 304 626 V1.0.1 (draft): MI-CRED"]),
    rule!("no-stray-device-files", "files", Medium, Nothing,
        "There are no device files outside /dev"
            / "/dev 以外没有设备文件",
        "One that anybody may open can reach the disk or the memory past every permission."
            / "谁都打得开的设备文件，可以绕过一切权限去碰硬盘或内存。",
        ["NIST SP 800-53: CM-6(a)", "CRA Annex I, Part I (2)(j)", "ETSI EN 304 626 V1.0.1 (draft): MI-ISO-2"]),
    rule!("no-secrets-on-disk", "files", High, Nothing,
        "The files that were looked through hold no private key in a usual form, no machine identity and no command history"
            / "看过的文件里，没有常见形式的私钥，没有机器身份，也没有命令历史",
        "Every copy of the image carries them, and one bought copy gives them away."
            / "每一份镜像都带着它们，拿到一份就全泄露了。",
        ["NIST SP 800-53: IA-5(7)", "CRA Annex I, Part I (2)(b)", "ETSI EN 304 626 V1.0.1 (draft): MI-CRED"]),
    rule!("every-file-has-an-origin", "files", Medium, Origins,
        "Each file in the system's directories and program in /etc and /var is declared, of a package, or made of such files"
            / "系统目录里的每个文件、/etc 和 /var 里的每个程序，都写进了说明书，或由软件包登记过，或是工具从这些文件做出来的",
        "What nobody claims, nobody updates."
            / "没有人认领的东西，也就没有人更新。",
        ["NIST SP 800-53: CM-8", "CIS Controls v8: 2.1", "CRA Annex I, Part II (1)"]),
    // ---- Programs.
    rule!("programs-can-start", "programs", High, Nothing,
        "Each program for this machine finds its interpreter and its libraries, in the versions it asks for"
            / "给这台机器用的每个程序，都找得到自己的解释器和库，版本也是它要的",
        "It fails the moment somebody needs it."
            / "等到要用的时候才发现起不来。",
        ["CRA Annex I, Part I (2)(h)"]),
    rule!("programs-fit-the-machine", "programs", High, Nothing,
        "The system's processor can run every program and library that is not set apart for another one"
            / "除了摆明是留给别的处理器的，每个程序和库，这台机器的处理器都能运行",
        "It cannot run there."
            / "在这台机器上跑不了。",
        ["NIST SP 800-53: CM-6(a)", "CRA Annex I, Part I (2)(h)"]),
    rule!("programs-hardened", "programs", Medium, Nothing,
        "Each program for this machine is built as PIE and with RELRO, and neither it nor a library makes a stack for code"
            / "给这台机器用的每个程序，都按 PIE 编译并带 RELRO；没有程序或库会带来能执行代码的栈",
        "Without them a small mistake is easier to turn into somebody else's code."
            / "没有这些防护，一个小错误更容易变成别人的代码。",
        ["NIST SP 800-53: SI-16", "CIS Controls v8: 10.5", "CRA Annex I, Part I (2)(k)", "ETSI EN 304 626 V1.0.1 (draft): MI-ISO-7"]),
    rule!("library-paths-safe", "programs", High, Nothing,
        "Programs for this machine and the loaders look for libraries only where nobody but root or their owner can put any"
            / "给这台机器用的程序和加载器，只在除了 root 和程序自己的所有者、谁都放不进东西的地方找库",
        "A library put there first runs with the program's rights."
            / "先放进去的库，会带着这个程序的权限运行。",
        ["NIST SP 800-53: CM-5(6)", "CIS Controls v8: 2.6", "CRA Annex I, Part I (2)(f)", "ETSI EN 304 626 V1.0.1 (draft): MI-PRIV"]),
    // ---- Startup.
    rule!("init-can-start", "startup", Critical, Nothing,
        "The first program on the root is there and can start"
            / "根上的第一个程序在，也起得来",
        "Without it the system does not start."
            / "没有它，系统起不来。",
        ["CRA Annex I, Part I (2)(h)"]),
    rule!("no-remote-shell-at-boot", "startup", Critical, Nothing,
        "Of the ways to start something that are known here, none starts a program known to give a shell or a plain-text login"
            / "我们认得的几种启动写法里，没有出现已知会给出外壳或明文登录的程序",
        "Whoever reaches it over the network can use it, or listen to it."
            / "从网络上碰得到它的人，都能用它，或在旁边听。",
        ["NIST SP 800-53: CM-7", "CIS Controls v8: 4.8", "CRA Annex I, Part I (2)(j)", "ETSI EN 304 626 V1.0.1 (draft): MI-AUTH-1", "ETSI EN 304 626 V1.0.1 (draft): MI-PDDI-3"]),
    rule!("ssh-server-settings", "startup", High, Nothing,
        "The SSH server is set up as every row of its table says"
            / "SSH 服务的设置符合它那张表的每一行",
        "It is the door to the system from the network."
            / "它是从网络进入系统的门。",
        ["NIST SP 800-53: AC-17", "CIS Controls v8: 4.1", "CRA Annex I, Part I (2)(d)"]),
    // ---- Kernel and disk.
    rule!("kernel-has-its-modules", "kernel", High, Nothing,
        "Where there are modules, each kernel has those of its version, and each module is for the version of its directory"
            / "只要盘上有模块，每个内核都有同版本的模块，每个模块也都是给所在目录那个版本的",
        "Drivers that do not fit are not loaded, and without them there can be no network or no disk."
            / "对不上的驱动不会加载，可能就没有网络，或者没有硬盘。",
        ["CRA Annex I, Part I (2)(h)"]),
    rule!("kernel-settings", "kernel", Medium, Nothing,
        "The kernel is configured as every row of its table says"
            / "内核的构建配置符合它那张表的每一行",
        "With them whole classes of attacks on the kernel fail, or get much harder."
            / "有了它们，一整类一整类针对内核的攻击会失败，或者难得多。",
        ["NIST SP 800-53: SI-16", "CRA Annex I, Part I (2)(k)"]),
    rule!("kernel-runtime-settings", "kernel", Medium, Nothing,
        "What files and the boot loader tell the kernel at every start, or it does by itself, is as each row of its table says"
            / "每次启动时由文件和启动加载器告诉内核的、或它自己默认做的，都符合这张表的每一行",
        "One line in a file takes back a protection the kernel was built with, or never switches it on."
            / "文件里的一行就能收回内核自带的防护，或者从来没把它打开。",
        ["NIST SP 800-53: CM-6(a)", "CIS Controls v8: 4.8", "CRA Annex I, Part I (2)(j)"]),
    rule!("unneeded-drivers-kept-out", "kernel", Medium, Nothing,
        "Each driver in its table is not there, or is not loaded when somebody asks for it"
            / "这张表里的每个驱动要么不在，要么有人要用时也不会加载",
        "The kernel loads a driver as soon as any program asks for it, and with it the mistakes in it."
            / "只要有程序要用，内核就会加载驱动，连同里面的毛病一起。",
        ["NIST SP 800-53: CM-7", "CIS Controls v8: 4.8", "CRA Annex I, Part I (2)(j)"]),
    rule!("fstab-points-at-this-disk", "kernel", Medium, Nothing,
        "What the boot loader, the tables of mounts, the units and the start scripts need from a disk at boot is on this one"
            / "启动菜单、挂载表、单元和开机脚本里说开机时要从盘上取的东西，这块盘上都有",
        "The boot waits for a disk that never comes, or goes on without what should be there."
            / "启动会等一块永远不会出现的盘，或者缺着该有的东西继续下去。",
        ["CRA Annex I, Part I (2)(h)"]),
    rule!("mounts-restricted", "kernel", Medium, Nothing,
        "Where the system mounts something of its own at a place in its table, it forbids what nobody needs there"
            / "系统在这张表里的地方另外挂了东西的，都禁止了那里用不着的东西",
        "Programs with more rights and device files are what somebody hides where data belongs."
            / "提权的程序和设备文件，正是有人会藏在数据该放的地方的东西。",
        ["NIST SP 800-53: CM-7(2)", "CIS Controls v8: 3.3", "CRA Annex I, Part I (2)(j)"]),
];

/// The rule called `id`.
pub fn find(id: &str) -> Option<&'static Rule> {
    RULES.iter().find(|rule| rule.id == id)
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Low => "low",
            Severity::Medium => "medium",
            Severity::High => "high",
            Severity::Critical => "critical",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_rule_is_told_apart_and_says_what_it_is() {
        let mut seen = BTreeSet::new();
        for rule in RULES {
            assert!(seen.insert(rule.id), "{} is there twice", rule.id);
            assert!(
                rule.id.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'),
                "{}",
                rule.id
            );
            for text in [rule.title, rule.why] {
                assert!(!text.en.is_empty() && !text.zh.is_empty(), "{}", rule.id);
                assert!(text.en.is_ascii(), "{}: {}", rule.id, text.en);
                assert!(!text.zh.is_ascii(), "{}: {}", rule.id, text.zh);
            }
            assert!(!rule.references.is_empty(), "{}", rule.id);
            assert_eq!(find(rule.id), Some(rule));
        }
        assert_eq!(find("no-such-rule"), None);
    }

    #[test]
    fn groups_stay_together() {
        let mut groups: Vec<&str> = RULES.iter().map(|rule| rule.group).collect();
        groups.dedup();
        let once: BTreeSet<&str> = groups.iter().copied().collect();
        assert_eq!(groups.len(), once.len(), "{groups:?}");
    }
}
