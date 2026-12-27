//! `ssh-server-settings`: how the SSH server lets people in.
//!
//! The rows follow the SCAP Security Guide's rules for `sshd_config`. What
//! OpenSSH does when a line is missing counts as if the line were there: a
//! server is not blamed for leaving out what is the default anyway. Dropbear
//! has no such file; for it only the rows are held that its command line can
//! answer.
//!
//! Left out: a banner (a matter of taste), `UsePAM` (right or wrong only
//! together with one distribution's login stack), and the rules that want a
//! value written out although it is the default.

use super::table::{row, verdict, Answer, Row};
use super::Verdict;
use crate::catalogue::Severity;
use crate::facts::accounts::Account;
use crate::facts::crypt::Kept;
use crate::facts::loader::command;
use crate::facts::ssh::{Directive, Dropbear, OpenSsh};
use crate::facts::startup::by_a_list::ByAList;
use crate::facts::startup::first_start::Makes;
use crate::facts::Facts;
use crate::report::Outcome;
use crate::system::Login;
use crate::text::{fits, listed, sentence, shown};
use crate::tree::{within, Found};

enum Wanted {
    /// One of these values; the last word is what holds without a line.
    Is(&'static [&'static str], &'static str),
    /// A number of seconds or of tries within these, and the default.
    Within(u64, u64, u64),
    /// A list of methods without any of these.
    Without(&'static [&'static str], BuiltIn),
    /// Something of its own.
    By(fn(&Facts, &OpenSsh) -> Answer),
}

/// The weak ones of the methods that a server takes by itself, and the release
/// that has none of them any more.
struct BuiltIn(&'static [&'static str], Option<(u32, u32)>);

pub(crate) struct Setting {
    pub row: Row,
    /// As the server reads it, with its older names.
    keys: &'static [&'static str],
    wanted: Wanted,
    dropbear: Option<fn(&Facts, &Dropbear) -> Answer>,
}

const fn set(row: Row, keys: &'static [&'static str], wanted: Wanted) -> Setting {
    Setting {
        row,
        keys,
        wanted,
        dropbear: None,
    }
}

impl Setting {
    const fn or(mut self, dropbear: fn(&Facts, &Dropbear) -> Answer) -> Setting {
        self.dropbear = Some(dropbear);
        self
    }
}

use Wanted::{By, Is, Within, Without};

const PASSWORD_KEYS: &[&str] = &["passwordauthentication"];
/// Two names for one thing.
const KEYBOARD_KEYS: &[&str] = &[
    "kbdinteractiveauthentication",
    "challengeresponseauthentication",
];

#[rustfmt::skip]
pub(crate) const TABLE: &[Setting] = &[
    set(row!("PermitEmptyPasswords", High,
        "The server takes no empty passwords",
        "As soon as an account that may log in has an empty password, it is open to everybody on the network.",
        [etsi "MI-AUTH-1", etsi "MI-CRED", nist "AC-17", nist "IA-5(1)"], ["sshd_disable_empty_passwords"]),
        &["permitemptypasswords"], By(empty_passwords)).or(blank_passwords),
    set(row!("PasswordAuthentication", High,
        "The server takes passwords only when an account is declared to log in with one",
        "As soon as one of the accounts it lets in this way has a password, whoever reaches the server can guess at it.",
        [etsi "MI-AUTH-1", etsi "MI-ADEF", nist "AC-17", nist "IA-2"], []),
        PASSWORD_KEYS, By(passwords)).or(any_passwords),
    set(row!("KbdInteractiveAuthentication", High,
        "The server asks for passwords by way of PAM only when an account is declared to log in with one",
        "As soon as one of the accounts it lets in this way has a password, whoever reaches the server can guess at it.",
        [etsi "MI-AUTH-1", etsi "MI-ADEF", nist "AC-17", nist "IA-2"], []),
        KEYBOARD_KEYS, By(asked_passwords)),
    set(row!("PermitRootLogin", Medium,
        "The server lets root log in only when that is declared",
        "Whoever gets in as root has everything at once.",
        [etsi "MI-AUTH-2", etsi "MI-PRIV", nist "AC-6(2)", anssi "R33"], ["sshd_disable_root_login"]),
        &["permitrootlogin"], By(root)).or(root_by_dropbear),
    set(row!("HostbasedAuthentication", Medium,
        "Being on a known machine is not enough to log in",
        "Whoever takes over a machine that this one trusts is in here, too.",
        [etsi "MI-AUTH-1", nist "AC-17"], ["disable_host_auth"]),
        &["hostbasedauthentication"], Is(&["no"], "no")),
    set(row!("IgnoreRhosts", Medium,
        "People cannot say themselves which machines are trusted",
        "A file in somebody's home lets others in without a password.",
        [etsi "MI-AUTH-1", nist "AC-17"], ["sshd_disable_rhosts"]),
        &["ignorerhosts"], By(lists_in_homes)),
    set(row!("StrictModes", Medium,
        "Keys that others could have changed are not taken",
        "Whoever can write where somebody's keys lie can add one and log in as them.",
        [etsi "MI-CRED", nist "AC-6"], ["sshd_enable_strictmodes"]),
        &["strictmodes"], By(changed_keys)),
    set(row!("PermitUserEnvironment", Medium,
        "Whoever logs in cannot bring variables that change how programs run",
        "Whoever may start only one program here, but can write in his home, can make it run other code with such a variable.",
        [etsi "MI-PRIV", nist "AC-17"], ["sshd_do_not_permit_user_env"]),
        &["permituserenvironment"], By(variables)),
    set(row!("GSSAPIAuthentication", Low,
        "Logging in by way of Kerberos is off",
        "Where the server was built for Kerberos, everybody on the network reaches code that is only of use together with a Kerberos server.",
        [etsi "MI-PDDI-3", nist "CM-7"], ["sshd_disable_gssapi_auth"]),
        &["gssapiauthentication"], By(kerberos)),
    set(row!("Protocol", High,
        "Only the second version of the protocol is spoken",
        "What is sent with the first version of the protocol can be read and changed on the way.",
        [etsi "MI-CRYP", nist "AC-17(2)"], ["sshd_allow_only_protocol2"]),
        &["protocol"], By(protocol)),
    set(row!("Ciphers", Medium,
        "The server takes no cipher that is known to be weak",
        "Parts of what is sent with a weak cipher can be worked out by whoever listens long enough, or changes it on the way.",
        [etsi "MI-CRYP", nist "AC-17(2)", nist "SC-13"], ["sshd_use_strong_ciphers"]),
        &["ciphers"], Without(&["3des", "des", "arcfour", "blowfish", "cast128", "cbc", "none"],
            BuiltIn(&["arcfour", "aes128-cbc", "3des-cbc"], Some((6, 7))))),
    set(row!("MACs", Low,
        "The server takes no checksum (MAC) that is known to be weak",
        "With a cipher that needs such a check, what keeps others from changing what is sent is one that is no longer advised: SHA-1 and MD5 are broken for other uses, and 64 bits are few.",
        [etsi "MI-CRYP", nist "AC-17(2)", nist "SC-13"], ["sshd_use_strong_macs"]),
        &["macs"], By(checksums)),
    set(row!("KexAlgorithms", Medium,
        "The server takes no key exchange that is known to be weak",
        "Whoever records a connection now can read it once the way in which its key was agreed on is broken.",
        [etsi "MI-CRYP", nist "AC-17(2)", nist "SC-13"], ["sshd_use_strong_kex"]),
        &["kexalgorithms"], Without(&["group1-", "sha1"],
            BuiltIn(&["diffie-hellman-group14-sha1"], Some((8, 2))))),
    set(row!("MaxAuthTries", Low,
        "A connection ends after four wrong tries at most",
        "As soon as one of the accounts it lets in has a password, each connection gives more guesses at it.",
        [etsi "MI-LCKT", nist "AC-7"], ["sshd_set_max_auth_tries"]),
        &["maxauthtries"], By(tries)),
    set(row!("LoginGraceTime", Low,
        "Whoever has not logged in after a minute at most is cut off",
        "Whoever never logs in keeps one of the few places for such connections for all this time.",
        [etsi "MI-LCKT", etsi "MI-AVNT", nist "AC-17"], ["sshd_set_login_grace_time"]),
        &["logingracetime"], By(time_to_log_in)),
    set(row!("MaxStartups", Low,
        "No more than sixty connections at once wait for somebody to log in",
        "Each connection on which nobody has logged in yet takes memory and a process, and nobody needs an account for that.",
        [etsi "MI-AVNT", etsi "MI-RLIM", nist "SC-5"], ["sshd_set_maxstartups"]),
        &["maxstartups"], By(startups)),
    set(row!("MaxSessions", Low,
        "One connection opens ten sessions at most",
        "One login can open many of them, and each takes memory and a process.",
        [etsi "MI-RLIM", nist "SC-5"], ["sshd_set_max_sessions"]),
        &["maxsessions"], Within(0, 10, 10)),
    set(row!("ClientAliveInterval", Low,
        "The server asks at least every five minutes whether somebody is still there",
        "A connection whose other end is gone can stay open for hours.",
        [nist "AC-12", nist "SC-10"], ["sshd_set_idle_timeout"]),
        &["clientaliveinterval"], By(questions)),
    set(row!("ClientAliveCountMax", Low,
        "After three questions without an answer at most the connection ends",
        "The more questions may go without an answer, the longer a connection stays open whose other end is gone.",
        [nist "AC-12", nist "SC-10"], ["sshd_set_keepalive"]),
        &["clientalivecountmax"], By(questions_without_an_answer)),
    set(row!("X11Forwarding", Low,
        "Programs with windows are not passed on",
        "Whoever has the server can see and type on the screen of those who have windows passed on.",
        [etsi "MI-PDDI-3", nist "CM-7"], ["sshd_disable_x11_forwarding"]),
        &["x11forwarding"], By(windows)),
    set(row!("DisableForwarding", Low,
        "Connections to other machines are not passed on",
        "Whoever can log in, even if he may not use a shell, reaches everything the server can reach.",
        [etsi "MI-PDDI-3", nist "CM-7"], ["sshd_disable_forwarding"]),
        &["disableforwarding"], By(forwarding)),
    set(row!("AllowUsers", Low,
        "The settings say who may log in",
        "Every account that nothing else turns away can log in from the network once it has what the server asks for.",
        [etsi "MI-AUTH-2", nist "AC-3"], ["sshd_limit_user_access"]),
        &["allowusers", "allowgroups"], By(who_may)),
    set(row!("LogLevel", Low,
        "The server writes down who logs in, and nothing that is only for finding mistakes",
        "The SSH server itself does not write down who was there, or how often somebody tried.",
        [etsi "MI-LOGG", nist "AC-17"], ["sshd_set_loglevel_info"]),
        &["loglevel"], By(log)),
];

/// `90`, `1m30s`, `2h`
fn number(text: &str) -> Option<u64> {
    let mut sum: u64 = 0;
    let mut digits = String::new();
    for letter in text.chars() {
        if letter.is_ascii_digit() {
            digits.push(letter);
            continue;
        }
        let unit = match letter.to_ascii_lowercase() {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86400,
            'w' => 604_800,
            _ => return None,
        };
        sum = sum.checked_add(digits.parse::<u64>().ok()?.checked_mul(unit)?)?;
        digits.clear();
    }
    if digits.is_empty() {
        return (!text.is_empty()).then_some(sum);
    }
    sum.checked_add(digits.parse().ok()?)
}

/// The number of a line, or the time that it says.
fn seconds(line: &Directive) -> Option<u64> {
    number(&shown(line.values.first()?))
}

/// Methods that no server knows any more since that release.
const GONE: &[&str] = &["arcfour", "blowfish", "cast128", "ripemd160"];
const GONE_SINCE: (u32, u32) = (7, 6);

/// ` for “User dev”`, when a line holds only for some.
fn condition(line: &Directive) -> String {
    match &line.only_for {
        Some(condition) => format!(" for `Match {condition}`"),
        None => String::new(),
    }
}

impl Setting {
    /// The lines that decide about it.
    fn decided_by(&self) -> impl Iterator<Item = &'static str> {
        let more: &[&str] = match self.row.id {
            "DisableForwarding" => &["allowtcpforwarding", "permitopen", "permittunnel"],
            _ => &[],
        };
        self.keys.iter().chain(more).copied()
    }

    fn fails(&self, says: &str) -> Answer {
        let why = self.row.why.trim_end_matches('.');
        Answer::fails(self.row.id, format!("{why} ({says})."))
    }

    /// The same with a sentence of its own.
    fn fails_so(&self, why: &str, says: &str) -> Answer {
        let why = why.trim_end_matches('.');
        Answer::fails(self.row.id, format!("{why} ({says})."))
    }

    fn within(&self, ssh: &OpenSsh, least: u64, most: u64, usual: u64) -> Answer {
        if ssh.first_of(self.keys).is_none() && !(least..=most).contains(&usual) {
            let says = format!("`{}` is not set, which means {usual}", self.row.id);
            return self.fails(&says);
        }
        let bad =
            |line: &&Directive| seconds(line).is_none_or(|value| !(least..=most).contains(&value));
        let bad = ssh.counting(self.keys).find(bad);
        bad.map_or(Answer::Holds, |line| self.fails(&self.says(line)))
    }

    /// `MaxAuthTries 100`, and for whom.
    fn says(&self, line: &Directive) -> String {
        format!("`{} {}`{}", self.row.id, line.shown(), condition(line))
    }

    fn without(&self, ssh: &OpenSsh, weak: &[&str], built_in: &BuiltIn) -> Answer {
        let line = ssh.first_of(self.keys);
        let text = line.map(|line| line.shown().to_ascii_lowercase());
        let text = text.as_deref().unwrap_or_default();
        // `-3des-cbc` takes some away from the built-in ones, and the others
        // add some to them.
        let changes = text.is_empty() || text.starts_with(['-', '+', '^']);
        let named = text.trim_start_matches(['-', '+', '^']).split([',', ' ']);
        let named: Vec<&str> = named.filter(|method| !method.is_empty()).collect();
        let taken_away = |method: &&&str| {
            let mut patterns = named.iter();
            text.starts_with('-') && patterns.any(|one| fits(one.as_bytes(), method.as_bytes()))
        };
        let mut bad: Vec<&str> = match text.starts_with('-') {
            true => Vec::new(),
            false => named
                .iter()
                .filter(|method| weak.iter().any(|weak| method.contains(weak)))
                .copied()
                .collect(),
        };
        let is_gone = |method: &&&str| GONE.iter().any(|one| method.contains(one));
        let gone = named.iter().find(is_gone);
        if let Some(gone) = gone.filter(|_| {
            !text.starts_with('-') && ssh.release.is_some_and(|release| release >= GONE_SINCE)
        }) {
            let why = format!(
                "This release does not know `{gone}`: the server does not start with this line"
            );
            return self.fails_so(&why, &format!("`{} {text}`", self.row.id));
        }
        if changes {
            let BuiltIn(own, until) = built_in;
            match (until, ssh.release) {
                (Some(until), Some(release)) if release >= *until => {}
                (Some(_), None) if bad.is_empty() => return Answer::CannotTell,
                _ => bad.extend(own.iter().filter(|one| !taken_away(one))),
            }
        }
        match (bad.len(), line) {
            (0, _) => Answer::Holds,
            (_, None) => self.fails(&format!(
                "`{}` is not set, and by itself the server takes {}",
                self.row.id,
                listed(&bad, 4)
            )),
            _ => self.fails(&listed(&bad, 4)),
        }
    }

    fn answer(&self, facts: &Facts, ssh: &OpenSsh) -> Answer {
        match &self.wanted {
            By(judge) => judge(facts, ssh),
            Is(good, usual) => {
                let line = ssh.first_of(self.keys);
                if line.is_none() && !good.contains(usual) {
                    return self.fails(&format!("`{}` is not set", self.row.id));
                }
                // What holds for some connections is asked for as well.
                let bad = |line: &&Directive| !good.iter().any(|good| line.is(good));
                let bad = ssh.counting(self.keys).find(bad);
                bad.map_or(Answer::Holds, |line| self.fails(&self.says(line)))
            }
            Within(least, most, usual) => self.within(ssh, *least, *most, *usual),
            Without(weak, built_in) => self.without(ssh, weak, built_in),
        }
    }
}

fn row_called(id: &str) -> &'static Setting {
    TABLE
        .iter()
        .find(|one| one.row.id == id)
        .expect("a row of the table")
}

/// Whether the declaration lets anybody log in with a password; `None`
/// without one.
fn passwords_declared(facts: &Facts) -> Option<bool> {
    let accounts = &facts.look.system?.accounts;
    Some(
        accounts
            .values()
            .any(|account| account.login == Login::Password),
    )
}

/// Whether the server takes passwords one way.
enum Takes {
    /// By this line, or without one.
    Yes(String),
    No,
    /// cloud-init switches them off at the first start, where its settings say
    /// so and it finds data for this machine.
    Perhaps,
}

/// Whether the first start writes a line that switches passwords off, and
/// whether that is sure: it comes before all that the server would do without a
/// line.
fn closed_at_first(facts: &Facts) -> Takes {
    let closes = |makes: &Makes| matches!(makes, Makes::SshPasswords(false));
    let all = facts.startup.first_start.iter();
    let closing = all.filter(|one| closes(&one.makes));
    // One that is sure comes before one that is not.
    match closing.map(|one| one.perhaps).min() {
        None => Takes::Yes("no line switches them off, and the server takes them by itself".into()),
        Some(false) => Takes::No,
        Some(true) => Takes::Perhaps,
    }
}

/// The line that makes the server take passwords one way.
fn takes(facts: &Facts, ssh: &OpenSsh, keys: &'static [&'static str]) -> Takes {
    let says = |line: &Directive| format!("`{} {}`{}", line.key, line.shown(), condition(line));
    let of_all = match ssh.first_of(keys) {
        None if keys == PASSWORD_KEYS => closed_at_first(facts),
        None => Takes::Yes("no line switches them off, and the server takes them by itself".into()),
        Some(line) if !line.is("no") => Takes::Yes(says(line)),
        Some(_) => Takes::No,
    };
    if matches!(of_all, Takes::Yes(_)) {
        return of_all;
    }
    let mut some = ssh.for_some(keys).filter(|line| line.is("yes"));
    some.next().map_or(of_all, |line| Takes::Yes(says(line)))
}

/// The lists of methods in a line, each of which is enough by itself.
fn lists_of_methods(line: &Directive) -> Vec<String> {
    let lists = line.values.iter();
    lists.map(|list| shown(list).to_ascii_lowercase()).collect()
}

const METHODS: &[&str] = &["authenticationmethods"];

/// Whether one of these methods alone is enough, where the server takes any: it
/// can want more than one, or nothing but others.
fn is_enough(ssh: &OpenSsh, methods: &[&str]) -> bool {
    let is_one = |method: &str| {
        let method = method.split(':').next().unwrap_or_default();
        method == "any" || methods.contains(&method)
    };
    let alone = |line: &Directive| {
        let mut lists = lists_of_methods(line).into_iter();
        lists.any(|list| list.split(',').all(is_one))
    };
    ssh.first_of(METHODS).is_none_or(alone) || ssh.for_some(METHODS).any(alone)
}

/// Whether a password alone is enough.
fn a_password_is_enough(ssh: &OpenSsh) -> bool {
    is_enough(ssh, &["password", "keyboard-interactive"])
}

/// A setting that is on for somebody.
fn is_on(ssh: &OpenSsh, keys: &[&str]) -> bool {
    ssh.counting(keys).any(|line| line.is("yes"))
}

/// A setting that is on by itself, and off for everybody.
fn is_off(ssh: &OpenSsh, keys: &[&str]) -> bool {
    ssh.first_of(keys).is_some_and(|line| line.is("no")) && !is_on(ssh, keys)
}

fn asks_pam(ssh: &OpenSsh) -> bool {
    ssh.value("usepam").is_some_and(|line| line.is("yes"))
}

/// Whether somebody can guess at passwords: the server asks for them itself, or
/// has PAM ask. `None` when only the first start says it.
fn takes_passwords(facts: &Facts, ssh: &OpenSsh) -> Option<bool> {
    if !a_password_is_enough(ssh) {
        return Some(false);
    }
    let pam = asks_pam(ssh).then(|| takes(facts, ssh, KEYBOARD_KEYS));
    match (takes(facts, ssh, PASSWORD_KEYS), pam) {
        (Takes::Yes(_), _) | (_, Some(Takes::Yes(_))) => Some(true),
        (Takes::Perhaps, _) => None,
        _ => Some(false),
    }
}

fn empty_passwords(facts: &Facts, ssh: &OpenSsh) -> Answer {
    let row = row_called("PermitEmptyPasswords");
    let Some(line) = ssh.counting(row.keys).find(|line| !line.is("no")) else {
        return Answer::Holds;
    };
    match takes_passwords(facts, ssh) {
        Some(true) if asks_pam(ssh) => row.fails(&format!(
            "{}; PAM is asked as well, and can still turn it away",
            row.says(line)
        )),
        Some(true) => row.fails(&row.says(line)),
        Some(false) => Answer::Holds,
        // The line stands there, and what keeps it from counting may not come.
        None => row.fails(&format!(
            "{}; the first start switches passwords off only where it finds data for this machine",
            row.says(line)
        )),
    }
}

/// Where no password helps there is nothing to try.
fn tries(facts: &Facts, ssh: &OpenSsh) -> Answer {
    let answer = row_called("MaxAuthTries").within(ssh, 1, 4, 6);
    match (takes_passwords(facts, ssh), &answer) {
        (Some(false), _) => Answer::NotHere,
        (None, Answer::Fails(_)) => Answer::CannotTell,
        _ => answer,
    }
}

/// The lists in the homes are read only where machines are trusted at all.
fn lists_in_homes(_: &Facts, ssh: &OpenSsh) -> Answer {
    const TRUSTS: &[&str] = &["hostbasedauthentication"];
    let row = row_called("IgnoreRhosts");
    match ssh.counting(row.keys).find(|line| !line.is("yes")) {
        Some(line) if is_on(ssh, TRUSTS) => row.fails(&row.says(line)),
        _ => Answer::Holds,
    }
}

/// Whether the server lets nobody in with a key.
fn takes_no_keys(ssh: &OpenSsh) -> bool {
    is_off(ssh, &["pubkeyauthentication"])
}

/// Where neither keys nor lists of machines count, nobody looks at whose they
/// are.
fn changed_keys(_: &Facts, ssh: &OpenSsh) -> Answer {
    let row = row_called("StrictModes");
    match ssh.counting(row.keys).find(|line| !line.is("yes")) {
        Some(line) if !takes_no_keys(ssh) || is_on(ssh, &["hostbasedauthentication"]) => {
            row.fails(&row.says(line))
        }
        _ => Answer::Holds,
    }
}

/// A list of names can be one that changes no program: which language is spoken,
/// and what the window can show.
fn variables(_: &Facts, ssh: &OpenSsh) -> Answer {
    let row = row_called("PermitUserEnvironment");
    let does_no_harm = |name: &str| {
        name.starts_with("LC_") || ["LANG", "LANGUAGE", "TERM", "COLORTERM", "TZ"].contains(&name)
    };
    let is_good = |line: &&Directive| {
        let text = line.shown();
        line.is("no") || !line.is("yes") && !text.is_empty() && text.split(',').all(does_no_harm)
    };
    let bad = ssh.counting(row.keys).find(|line| !is_good(line));
    bad.map_or(Answer::Holds, |line| row.fails(&row.says(line)))
}

/// The server looks at which methods it may take before it goes into the code of
/// one.
fn kerberos(_: &Facts, ssh: &OpenSsh) -> Answer {
    let row = row_called("GSSAPIAuthentication");
    let is_it = |list: String| {
        let mut methods = list.split(',');
        methods.any(|method| method == "any" || method.starts_with("gssapi"))
    };
    let has_it = |line: &Directive| lists_of_methods(line).into_iter().any(is_it);
    let may = ssh.first_of(METHODS).is_none_or(has_it) || ssh.for_some(METHODS).any(has_it);
    match ssh.counting(row.keys).find(|line| !line.is("no")) {
        Some(line) if may => row.fails(&row.says(line)),
        _ => Answer::Holds,
    }
}

/// A cipher that sees to it by itself that nothing is changed uses none of them.
fn checksums(_: &Facts, ssh: &OpenSsh) -> Answer {
    const WEAK: &[&str] = &["md5", "sha1", "umac-64", "ripemd", "none"];
    const BY_ITSELF: BuiltIn = BuiltIn(
        &[
            "umac-64-etm@openssh.com",
            "umac-64@openssh.com",
            "hmac-sha1-etm@openssh.com",
            "hmac-sha1",
        ],
        None,
    );
    let checks_itself = |cipher: &str| cipher.contains("poly1305") || cipher.contains("-gcm");
    let needs_none = |line: &Directive| {
        let text = line.shown().to_ascii_lowercase();
        !text.starts_with(['-', '+', '^']) && text.split(',').all(checks_itself)
    };
    if ssh.first_of(&["ciphers"]).is_some_and(needs_none) {
        return Answer::Holds;
    }
    row_called("MACs").without(ssh, WEAK, &BY_ITSELF)
}

fn time_to_log_in(_: &Facts, ssh: &OpenSsh) -> Answer {
    let row = row_called("LoginGraceTime");
    match ssh.counting(row.keys).find(|line| seconds(line) == Some(0)) {
        Some(line) => row.fails_so(
            "Nobody is ever cut off: whoever never logs in keeps one of the few places for such \
             connections for good",
            &row.says(line),
        ),
        None => row.within(ssh, 1, 60, 120),
    }
}

/// After how many seconds the kernel asks whether the other end is still there,
/// and after how many more it gives up. Every connection of the server has it
/// ask, unless a line says otherwise.
fn the_kernel_asks(facts: &Facts, ssh: &OpenSsh) -> Option<(u64, u64)> {
    let value = |key: &str, usual: u64| {
        let value = facts.sysctl.value(key).map(|(value, _)| value.trim());
        value.map_or(Some(usual), |value| value.parse::<u64>().ok())
    };
    let off = ssh
        .counting(&["tcpkeepalive", "keepalive"])
        .any(|line| line.is("no"));
    let first = value("net/ipv4/tcp_keepalive_time", 7200).filter(|_| !off)?;
    let every = value("net/ipv4/tcp_keepalive_intvl", 75)?;
    let often = value("net/ipv4/tcp_keepalive_probes", 9)?;
    Some((first, every.checked_mul(often)?))
}

/// Whether the server ends a connection by itself that nothing is done with:
/// first what is open in it, and then all of it.
fn ends_what_is_idle(ssh: &OpenSsh) -> bool {
    ["channeltimeout", "unusedconnectiontimeout"]
        .iter()
        .all(|key| {
            let line = ssh.value(key);
            line.is_some_and(|line| !line.is("none") && !line.is("0"))
        })
}

/// How long a connection stays open whose other end is gone goes by how often
/// the server asks, and how many times. The kernel does so as well.
fn questions(facts: &Facts, ssh: &OpenSsh) -> Answer {
    const MOST: u64 = 300;
    const HOURS: u64 = 7200;
    let row = row_called("ClientAliveInterval");
    let too_long =
        |line: &&Directive| seconds(line).is_none_or(|seconds| !(1..=MOST).contains(&seconds));
    let line = ssh.counting(row.keys).find(too_long);
    if line.is_none() && ssh.first_of(row.keys).is_some() || ends_what_is_idle(ssh) {
        return Answer::Holds;
    }
    let kernel = the_kernel_asks(facts, ssh);
    if kernel.is_some_and(|(first, _)| first <= MOST) {
        return Answer::Holds;
    }
    let says = match line {
        Some(line) => row.says(line),
        None => "`ClientAliveInterval` is not set, which means 0".to_string(),
    };
    let often = ssh.first_of(&["clientalivecountmax"]);
    let often = often.map_or(Some(3), seconds).filter(|often| *often > 0);
    let by_the_server = line
        .and_then(seconds)
        .filter(|seconds| *seconds > 0)
        .zip(often)
        .and_then(|(seconds, often)| seconds.checked_mul(often));
    let by_the_kernel = kernel.and_then(|(first, more)| first.checked_add(more));
    let ends = by_the_server.into_iter().chain(by_the_kernel).min();
    match ends.filter(|ends| *ends < HOURS) {
        Some(ends) => row.fails_so(
            &format!(
                "A connection whose other end is gone stays open for about {} minutes",
                ends.div_ceil(60)
            ),
            &says,
        ),
        None => row.fails(&says),
    }
}

/// Where the server never asks, how many of its questions may go without an
/// answer says nothing. With 0 the older ones ended a connection at the first
/// one, and the later ones never do; some distributions changed theirs earlier.
fn questions_without_an_answer(_: &Facts, ssh: &OpenSsh) -> Answer {
    let row = row_called("ClientAliveCountMax");
    let mut asks = ssh.counting(&["clientaliveinterval"]);
    if asks.all(|line| seconds(line) == Some(0)) {
        return Answer::NotHere;
    }
    let none = ssh.counting(row.keys).find(|line| line.is("0"));
    match (none, ssh.release) {
        (None, _) => row.within(ssh, 1, 3, 3),
        (Some(_), Some(release)) if release < (8, 0) => Answer::Holds,
        (Some(line), Some(release)) if release >= (8, 2) => row.fails_so(
            "With 0 the server never ends a connection whose other end is gone",
            &row.says(line),
        ),
        _ => Answer::CannotTell,
    }
}

/// Since 7.4 a server speaks only the second version, whatever it is told, and
/// since 7.0 only one that was built to do so speaks the first.
fn protocol(_: &Facts, ssh: &OpenSsh) -> Answer {
    let row = row_called("Protocol");
    match (
        ssh.first_of(row.keys).filter(|line| !line.is("2")),
        ssh.release,
    ) {
        (None, _) => Answer::Holds,
        (_, Some(release)) if release >= (7, 4) => Answer::Holds,
        (Some(line), Some(release)) if release < (7, 0) => row.fails(&row.says(line)),
        _ => Answer::CannotTell,
    }
}

fn log(_: &Facts, ssh: &OpenSsh) -> Answer {
    let row = row_called("LogLevel");
    let good = |line: &&Directive| line.is("info") || line.is("verbose");
    let Some(line) = ssh.counting(row.keys).find(|line| !good(line)) else {
        return Answer::Holds;
    };
    match line.shown().to_ascii_lowercase().starts_with("debug") {
        true => row.fails_so(
            "What people do in their connections is in the log for everybody who reads it",
            &row.says(line),
        ),
        false => row.fails(&row.says(line)),
    }
}

fn passwords(facts: &Facts, ssh: &OpenSsh) -> Answer {
    match passwords_declared(facts) {
        None => Answer::NotHere,
        Some(true) => Answer::Holds,
        Some(false) if !a_password_is_enough(ssh) => Answer::Holds,
        Some(false) => match takes(facts, ssh, PASSWORD_KEYS) {
            Takes::Yes(says) => row_called("PasswordAuthentication").fails(&format!(
                "{says}, and no account is declared to log in with one"
            )),
            Takes::No => Answer::Holds,
            Takes::Perhaps => Answer::CannotTell,
        },
    }
}

fn asked_passwords(facts: &Facts, ssh: &OpenSsh) -> Answer {
    // Without PAM nobody answers the question.
    match passwords_declared(facts) {
        None => Answer::NotHere,
        Some(false) if asks_pam(ssh) && a_password_is_enough(ssh) => {
            match takes(facts, ssh, KEYBOARD_KEYS) {
                Takes::Yes(says) => row_called("KbdInteractiveAuthentication").fails(&format!(
                    "{says}, and no account is declared to log in with one"
                )),
                _ => Answer::Holds,
            }
        }
        Some(_) => Answer::Holds,
    }
}

/// How the declaration lets root log in.
fn root_declared(facts: &Facts) -> Login {
    let system = facts.look.system;
    system
        .and_then(|system| system.accounts.get("root"))
        .map_or(Login::None, |root| root.login)
}

const EVERYTHING: &str = "has everything at once, without an account of his own in between";

/// What follows when root may log in: that goes by whether somebody can guess
/// at a password of his. `by_key` is what somebody with a key of his has.
fn root_gets_in(facts: &Facts, asks: bool, by_key: Option<String>, says: &str) -> Answer {
    let row = row_called("PermitRootLogin");
    let mut all = facts.accounts.all().iter().filter(|one| one.name == "root");
    let has_one =
        facts.accounts.passwords_unread().is_some() || all.any(|one| facts.accounts.opens(one));
    let mut all = facts.accounts.all().iter().filter(|one| one.name == "root");
    let is_empty = |one: &Account| {
        let mut passwords = facts.accounts.passwords(one);
        passwords.any(|(_, kept)| kept == Kept::Empty)
    };
    let why = match (asks && has_one, by_key) {
        (true, _) if all.any(is_empty) => {
            "Root has no password: where the server takes an empty one, whoever reaches it has \
             everything"
        }
        (true, _) => {
            "Whoever guesses root's password has everything, and nobody can tell who it was"
        }
        (false, Some(by_key)) => return row.fails_so(&by_key, says),
        (false, None) if asks => {
            "As soon as root has a password, whoever guesses it has everything, and nobody can \
             tell who it was"
        }
        (false, None) => return Answer::Holds,
    };
    row.fails_so(why, says)
}

/// What somebody with a key of root's has, where the server takes keys at all.
fn by_key(ssh: &OpenSsh, line: Option<&Directive>) -> Option<String> {
    let others = ["hostbasedauthentication", "gssapiauthentication"];
    if takes_no_keys(ssh) {
        let another = others.iter().any(|key| is_on(ssh, &[key]));
        return another.then(|| format!("Whoever the server takes for root {EVERYTHING}"));
    }
    Some(match line {
        Some(line) if line.is("forced-commands-only") => {
            "Whoever has one of root's keys can have the command that stands beside it run as root"
                .to_string()
        }
        _ if !is_enough(ssh, &["publickey"]) => {
            format!("Whoever has a key of root's, and what else the server asks for, {EVERYTHING}")
        }
        _ => with_a_key(),
    })
}

fn with_a_key() -> String {
    format!("Whoever has a key of root's that is not tied to one command {EVERYTHING}")
}

/// Whether the lists of names keep root out, wherever he comes from. What is
/// written for some connections takes the place of what is for all.
fn turns_root_away(facts: &Facts, ssh: &OpenSsh) -> bool {
    let root = facts.accounts.all().iter().find(|one| one.name == "root");
    let own = root.map_or(0, |root| root.gid);
    let is_in = |gid: u32| gid == own || facts.accounts.members(gid).contains(&"root");
    let groups = facts.accounts.all_groups().iter();
    let groups = groups.filter(|group| is_in(group.gid));
    let mut groups: Vec<&str> = groups.map(|group| group.name.as_str()).collect();
    if groups.is_empty() {
        groups.push("root");
    }
    let of = |key: &'static str, only_for: bool| {
        let lines = ssh.all(key);
        let lines = lines.filter(move |line| line.only_for.is_some() == only_for);
        lines
            .flat_map(|line| line.values.iter().map(Vec::as_slice))
            .collect::<Vec<&[u8]>>()
    };
    let is_root = |pattern: &&[u8]| {
        let name = pattern.split(|b| *b == b'@').next().unwrap_or_default();
        fits(name, b"root")
    };
    let is_root_from_everywhere = |pattern: &&[u8]| !pattern.contains(&b'@') && is_root(pattern);
    let is_his = |pattern: &&[u8]| groups.iter().any(|group| fits(pattern, group.as_bytes()));
    let is_not_on = |key: &'static str, on: &dyn Fn(&&[u8]) -> bool| {
        let (all, some) = (of(key, false), of(key, true));
        !all.is_empty() && !all.iter().chain(&some).any(on)
    };
    let is_on_it = |key: &'static str, on: &dyn Fn(&&[u8]) -> bool| {
        of(key, false).iter().any(on) && of(key, true).is_empty()
    };
    is_not_on("allowusers", &is_root)
        || is_not_on("allowgroups", &is_his)
        || is_on_it("denyusers", &is_root_from_everywhere)
        || is_on_it("denygroups", &is_his)
}

fn root(facts: &Facts, ssh: &OpenSsh) -> Answer {
    let row = row_called("PermitRootLogin");
    // A server that does not ask PAM looks at this itself, and lets nobody in
    // who is locked, with a key either.
    let mut accounts = facts.accounts.all().iter();
    let root = accounts.find(|one| one.name == "root");
    let is_locked = root.is_some_and(|root| facts.accounts.is_locked(root));
    if !asks_pam(ssh) && is_locked || turns_root_away(facts, ssh) {
        return Answer::Holds;
    }
    let login = root_declared(facts);
    let allowed = |line: &Directive| {
        line.is("no") || login == Login::Password || (login == Login::Key && !line.is("yes"))
    };
    let asks = takes_passwords(facts, ssh) == Some(true);
    // Before 7.0 a server without a line took everything.
    let took_all = ssh.release.is_some_and(|release| release < (7, 0));
    let is_not_set = ssh.first_of(row.keys).is_none();
    if is_not_set && (login == Login::None || took_all && login == Login::Key) {
        let lets_in = if took_all { "" } else { " with a key" };
        let says = format!("`PermitRootLogin` is not set, which lets root in{lets_in}");
        return root_gets_in(facts, took_all && asks, by_key(ssh, None), &says);
    }
    match ssh.counting(row.keys).find(|line| !allowed(line)) {
        None => Answer::Holds,
        Some(line) => {
            let asks = asks && line.is("yes");
            root_gets_in(facts, asks, by_key(ssh, Some(line)), &row.says(line))
        }
    }
}

/// `10:30:60`: from ten on some are turned away, from sixty on all. Only the
/// last one is asked for.
fn startups(_: &Facts, ssh: &OpenSsh) -> Answer {
    let row = row_called("MaxStartups");
    let Some(line) = ssh.first_of(row.keys) else {
        return row.fails("`MaxStartups` is not set, which means 10:30:100");
    };
    let text = line.shown();
    let all = text.rsplit(':').next().and_then(|all| all.parse().ok());
    match all.is_some_and(|all: u64| all <= 60) {
        true => Answer::Holds,
        false => row.fails(&format!("`MaxStartups {}`", line.shown())),
    }
}

/// Whether a list that holds for every connection keeps anybody out who gets a
/// password or a key later. One of those who may not (`DenyUsers`) does not:
/// he is not on it.
fn who_may(_: &Facts, ssh: &OpenSsh) -> Answer {
    let mut says =
        "neither `AllowUsers` nor `AllowGroups` is there for all connections".to_string();
    for (key, called) in [("allowusers", "AllowUsers"), ("allowgroups", "AllowGroups")] {
        let lines = ssh.all(key).filter(|line| line.only_for.is_none());
        let patterns: Vec<&Vec<u8>> = lines.flat_map(|line| &line.values).collect();
        // `*`, or `*@10.0.0.*`: any name will do.
        let any = |pattern: &&&Vec<u8>| {
            let name = pattern.split(|b| *b == b'@').next().unwrap_or_default();
            name.iter().all(|b| matches!(b, b'*' | b'?'))
        };
        match (patterns.is_empty(), patterns.iter().find(any)) {
            (true, _) => {}
            (false, None) => return Answer::Holds,
            (false, Some(any)) => says = format!("`{called} {}` is every account", shown(any)),
        }
    }
    row_called("AllowUsers").fails(&says)
}

fn all_forwarding_off(ssh: &OpenSsh) -> bool {
    ssh.first_of(&["disableforwarding"])
        .is_some_and(|line| line.is("yes"))
}

/// The server passes no windows on without this program.
fn has_xauth(facts: &Facts, ssh: &OpenSsh) -> bool {
    let told = ssh.first_of(&["xauthlocation"]);
    match told.map(|line| line.values.first()) {
        Some(path) => path.is_some_and(|path| facts.tree.stat(path).is_some()),
        None => command(facts.tree, b"xauth").is_some(),
    }
}

fn windows(facts: &Facts, ssh: &OpenSsh) -> Answer {
    let row = row_called("X11Forwarding");
    let on = ssh.counting(row.keys).find(|line| line.is("yes"));
    let Some(line) = on.filter(|_| has_xauth(facts, ssh)) else {
        return Answer::Holds;
    };
    // Up to 9.9 the one line for all of them left out the windows. Which of
    // these were mended by a distribution cannot be seen.
    match (all_forwarding_off(ssh), ssh.release) {
        (false, _) => row.fails(&format!("`X11Forwarding yes`{}", condition(line))),
        (true, Some(release)) if release >= (10, 0) => Answer::Holds,
        (true, _) => Answer::CannotTell,
    }
}

fn forwarding(_: &Facts, ssh: &OpenSsh) -> Answer {
    let row = row_called("DisableForwarding");
    // Only these two reach other machines: the second passes on whole networks,
    // and by itself it is off.
    const PORTS: &[&str] = &["allowtcpforwarding"];
    const NETWORKS: &[&str] = &["permittunnel"];
    // Where somebody may go to is said by a list of its own. `remote` lets others
    // in this way, and nobody out.
    const PLACES: &[&str] = &["permitopen"];
    let is_no = |line: &Directive| line.is("no");
    let goes_nowhere = |line: &Directive| line.is("no") || line.is("remote");
    let no_place = |line: &Directive| line.is("none");
    let no_ports = ssh.first_of(PORTS).is_some_and(goes_nowhere)
        && ssh.for_some(PORTS).all(goes_nowhere)
        || ssh.first_of(PLACES).is_some_and(no_place) && ssh.for_some(PLACES).all(no_place);
    let no_networks = ssh.first_of(NETWORKS).is_none_or(is_no) && ssh.for_some(NETWORKS).all(is_no);
    if all_forwarding_off(ssh) || no_ports && no_networks {
        return Answer::Holds;
    }
    let is_open = |line: &Directive| line.is("any");
    let places = ssh.first_of(PLACES).filter(|line| !is_open(line));
    match places.filter(|_| no_networks && !ssh.for_some(PLACES).any(is_open)) {
        Some(places) => row.fails_so(
            "Whoever can log in, even if he may not use a shell, reaches the places that \
             `PermitOpen` names",
            &format!("`PermitOpen {}`", places.shown()),
        ),
        None => row.fails("`DisableForwarding` is not set"),
    }
}

/// What is wrong with one of the commands that start Dropbear, by the letters
/// that it is told: the first one that is not good.
fn by_letters(
    dropbear: &Dropbear,
    is_good: impl Fn(&str) -> bool,
    fails: impl Fn(&str, &str) -> Answer,
) -> Answer {
    if dropbear.told.is_empty() {
        return Answer::NotHere;
    }
    let mut told = dropbear.told.iter();
    let bad = told.find(|(letters, _)| !is_good(letters));
    bad.map_or(Answer::Holds, |(letters, by)| fails(letters, &shown(by)))
}

fn blank_passwords(_: &Facts, dropbear: &Dropbear) -> Answer {
    let is_good = |letters: &str| !letters.contains('B') || letters.contains('s');
    by_letters(dropbear, is_good, |_, by| {
        row_called("PermitEmptyPasswords").fails(&format!("`{by}` starts Dropbear with `-B`"))
    })
}

fn any_passwords(facts: &Facts, dropbear: &Dropbear) -> Answer {
    let Some(declared) = passwords_declared(facts) else {
        return Answer::NotHere;
    };
    let is_good = |letters: &str| declared || letters.contains('s');
    by_letters(dropbear, is_good, |_, by| {
        row_called("PasswordAuthentication").fails(&format!(
            "`{by}` starts Dropbear without `-s`, and no account is declared to log in with one"
        ))
    })
}

fn root_by_dropbear(facts: &Facts, dropbear: &Dropbear) -> Answer {
    let login = root_declared(facts);
    let is_good = |letters: &str| match login {
        Login::Password => true,
        Login::Key => letters.contains(['w', 'g', 's']),
        Login::None => letters.contains('w'),
    };
    by_letters(dropbear, is_good, |letters, by| {
        root_gets_in(
            facts,
            !letters.contains(['g', 's']),
            Some(with_a_key()),
            &format!("`{by}` starts Dropbear without `-w`"),
        )
    })
}

/// Both servers may be there: what is wrong with one is wrong.
fn joined(first: Answer, second: Answer) -> Answer {
    match (first, second) {
        (Answer::Fails(mut all), Answer::Fails(more)) => {
            all.extend(more);
            Answer::Fails(all)
        }
        (Answer::NotHere, other) | (other, Answer::NotHere) => other,
        (Answer::Holds, other) | (other, Answer::Holds) => other,
        (first, _) => first,
    }
}

/// What every sentence about this server needs behind it, when it does not run
/// for everybody and each time.
fn when_it_runs(ssh: &OpenSsh) -> String {
    let is_here = |line: &Directive| {
        let is_own = |address: &str| {
            let address = address.trim_start_matches('[');
            address.starts_with("127.") || address.starts_with("::1") || address == "localhost"
        };
        line.values
            .first()
            .is_some_and(|value| is_own(&shown(value)))
    };
    let mut listens = ssh.all("listenaddress").peekable();
    let only_here = listens.peek().is_some() && listens.all(is_here);
    let here = " It listens to nobody but this machine itself.";
    ssh.comes.says() + if only_here { here } else { "" }
}

/// Whether a file of the server is meant.
fn is_the_servers(file: &[u8]) -> bool {
    within(file, b"/etc/ssh")
}

/// Whether nothing on the disk sets this yet, and a list that the start goes by
/// names it: then it is as that makes it.
fn is_for_a_list(one: &Setting, ssh: &OpenSsh, list: Option<&ByAList>) -> bool {
    let is_set = one.decided_by().any(|key| ssh.all(key).next().is_some());
    let is_named = |list: &ByAList| {
        let mut keys = one.decided_by();
        keys.any(|key| list.speaks_of(key, is_the_servers))
    };
    !is_set && list.is_some_and(is_named)
}

/// Without a finding, and why that is no defect:
/// * a server that is not there; settings without a server open nothing;
/// * a row about something this server does not have: it is not listed among
///   those that hold;
/// * a setting that is not written down and by itself is as the row wants it.
///
/// No answer has one that is not written down either, where the start goes by a
/// list that names it.
pub(crate) fn settings(facts: &Facts) -> Verdict {
    let (open_ssh, dropbear) = (&facts.ssh.open_ssh, &facts.ssh.dropbear);
    if open_ssh.is_none() && dropbear.is_none() {
        return Verdict::not_applicable(if facts.ssh.only_settings {
            "There is an `/etc/ssh/sshd_config`, and no program is called `sshd` or `dropbear`. A \
             server of another name was not looked for."
        } else {
            "No program is called `sshd` or `dropbear`, neither in `/usr/sbin` nor anywhere else \
             on the disk. A server of another name was not looked for."
        });
    }
    if let Some(Found::Unread(why)) = open_ssh.as_ref().map(|ssh| &ssh.config) {
        return Verdict::not_answered(why);
    }
    let mut more = open_ssh.as_ref().map(when_it_runs).unwrap_or_default();
    let mut by_lists = facts.startup.by_lists.iter();
    let list = by_lists.find(|one| one.files.iter().any(|file| is_the_servers(file)));
    if let Some(list) = list {
        more.push_str(&list.says_of_a_file());
    }
    let mut by_the_list = Vec::new();
    let answers = TABLE.iter().map(|one| {
        let of_open_ssh =
            open_ssh
                .as_ref()
                .map_or(Answer::NotHere, |ssh| match one.answer(facts, ssh) {
                    Answer::Fails(_) if is_for_a_list(one, ssh, list) => {
                        by_the_list.push(one.row.id);
                        Answer::CannotTell
                    }
                    Answer::Fails(mut all) => {
                        all.iter_mut().for_each(|(_, why)| why.push_str(&more));
                        Answer::Fails(all)
                    }
                    answer => answer,
                });
        let of_dropbear = match (dropbear, one.dropbear) {
            (Some(dropbear), Some(judge)) => match judge(facts, dropbear) {
                Answer::Fails(mut all) => {
                    let when = dropbear.comes.says();
                    all.iter_mut().for_each(|(_, why)| why.push_str(&when));
                    Answer::Fails(all)
                }
                answer => answer,
            },
            _ => Answer::NotHere,
        };
        (&one.row, joined(of_open_ssh, of_dropbear))
    });
    let mut verdict = verdict(answers, Severity::High, "")
        .without(&facts.ssh.unseen)
        .without(&facts.startup.unseen);
    if let Some(list) = list.filter(|_| !by_the_list.is_empty()) {
        verdict = verdict.noting(list.decides(&by_the_list));
    }
    // It is there, and somebody could start it with anything.
    if verdict.outcome == Outcome::NotApplicable {
        verdict = Verdict::not_answered("nothing on the disk says how the SSH server is started");
    }
    let of_a_release = ["Protocol", "Ciphers", "KexAlgorithms"];
    if verdict
        .unanswered
        .iter()
        .any(|row| of_a_release.contains(row))
        && open_ssh.as_ref().is_some_and(|ssh| ssh.release.is_none())
    {
        verdict = verdict.noting(
            "What the SSH server takes by itself goes by its release, and the program does not say \
             which release it is.",
        );
    }
    if !facts.ssh.others.is_empty() {
        let others: Vec<String> = facts.ssh.others.iter().map(|path| shown(path)).collect();
        let starts = |path: &Vec<u8>| {
            let mut started = facts.startup.started.iter();
            started.any(|one| one.program.as_ref() == Some(path))
        };
        let says = format!(
            "there is more than one SSH server; not asked for its settings: {}",
            listed(&others, 5)
        );
        verdict = match facts.ssh.others.iter().any(starts) {
            true => verdict.in_part(&says),
            false => verdict.noting(sentence(&says)),
        };
    }
    let by_the_first_start = open_ssh.as_ref().is_some_and(|ssh| {
        a_password_is_enough(ssh) && matches!(takes(facts, ssh, PASSWORD_KEYS), Takes::Perhaps)
    });
    if by_the_first_start {
        verdict = verdict.noting(
            "Whether the SSH server takes passwords goes by where this system starts for the \
             first time: `cloud-init` switches them off where it finds its data.",
        );
    }
    let has_none = |ssh: &&OpenSsh| {
        let mut on = ssh.counting(&["x11forwarding"]);
        on.any(|line| line.is("yes")) && !has_xauth(facts, ssh)
    };
    if open_ssh.as_ref().filter(has_none).is_some() {
        verdict = verdict.noting(
            "`X11Forwarding yes` passes nothing on: `xauth`, which the server starts for that, is \
             not on the disk.",
        );
    }
    if passwords_declared(facts).is_none() {
        verdict = verdict.noting(
            "Whether the server may take passwords is for a declaration to say, and there is none.",
        );
    }
    verdict
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_read_as_the_server_reads_them() {
        assert_eq!(number("90"), Some(90));
        assert_eq!(number("1m30"), Some(90));
        assert_eq!(number("1h2M3s"), Some(3723));
        assert_eq!(number(""), None);
        assert_eq!(number("soon"), None);
        assert_eq!(number("99999999999999999999h"), None);
    }
}
