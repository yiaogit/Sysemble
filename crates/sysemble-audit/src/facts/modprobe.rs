//! Whether a driver is loaded when somebody asks for what it can do, by a name
//! like `net-pf-29`. Where such a name leads the lists of the modules say; what
//! is left alone all the same, the program that loads them is told by its files
//! and by the kernel's line. There are several such programs, and not all read
//! the same: kmod is the only one that knows `install`.

use std::collections::{BTreeMap, BTreeSet};

use super::kernel::{module_name, plain, release, Modules};
use super::kernel_line::{is_no, KernelLines};
use super::loader::command;
use super::search::Word;
use super::start_accounts::{own_word, All, Work, WORK_MAX};
use super::start_lists::each;
use super::startup::shell::MARK;
use super::startup::{Started, Startup};
use super::Facts;
use crate::text::{fits, shown};
use crate::tree::{join, name, split, tell, Found, Tree};

const PLACES: &[&[u8]] = &[
    b"/etc/modprobe.d",
    b"/usr/local/lib/modprobe.d",
    b"/usr/lib/modprobe.d",
    b"/lib/modprobe.d",
];
/// Lists of drivers that are loaded at every start.
const LISTS: &[&[u8]] = &[
    b"/etc/modules-load.d",
    b"/usr/local/lib/modules-load.d",
    b"/usr/lib/modules-load.d",
    b"/lib/modules-load.d",
];
const FILE_MAX: u64 = 16 * 1024 * 1024;
/// More lines about names nobody writes, and none that is longer.
const LINES: usize = 10_000;
const LINE: usize = 64 * 1024;
/// So many names of devices are asked for a driver.
const DEVICES: usize = 1000;

/// What a program that loads drivers is told.
#[derive(Debug, Default, Clone)]
struct Told {
    program: String,
    left_alone: BTreeSet<String>,
    /// Drivers that have a command in their place: a pattern for the name, the
    /// first word of the command, and the file.
    commands: Vec<(Vec<u8>, Vec<u8>, String)>,
    /// The same where the program does not know such lines.
    passed_over: Vec<(Vec<u8>, String)>,
    /// Patterns for names, and where they lead: before any list says so.
    aliases: Vec<(Vec<u8>, String)>,
    together: Vec<Together>,
    /// It is a program that knows such lines.
    knows_together: bool,
    /// `options x y=1`: a driver, and one of the settings it is given.
    options: Vec<(String, String)>,
}

/// `softdep a pre: b post: c`: whoever loads `a` loads the others too, when they
/// are there. `weakdep` is none of these: it only says what may be needed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Together {
    /// The name of the file it stands in. The files are read in their order.
    file: Vec<u8>,
    /// A pattern for the first one.
    driver: Vec<u8>,
    others: Vec<String>,
}

impl Together {
    pub fn of(file: &[u8], words: &[&[u8]]) -> Option<Together> {
        let [b"softdep", driver, others @ ..] = words else {
            return None;
        };
        let is_a_sign = |word: &&&[u8]| [&b"pre:"[..], b"post:"].contains(*word);
        let others = others.iter().skip_while(|word| !is_a_sign(word));
        let others = others.filter(|word| !is_a_sign(word));
        Some(Together {
            file: file.to_vec(),
            driver: spelled(driver),
            others: others.map(|other| plain(other)).collect(),
        })
    }
}

#[derive(Debug, Default)]
pub(crate) struct Modprobe {
    /// There is a program that the kernel can start when it wants a driver.
    there: bool,
    by_the_kernel: Told,
    /// Another one may see to what is plugged in.
    for_devices: Told,
    /// What the kernel itself takes from nobody.
    refused: BTreeSet<String>,
    /// It takes no driver at all, from its first moment on.
    takes_none: bool,
    /// Settings for drivers, by their names: `options x y=1` in a file.
    options: Vec<(String, String)>,
    /// What every start loads, whoever asks for it.
    at_start: Vec<AtStart>,
    /// What rules about devices load.
    by_rules: Vec<AtStart>,
    pub unseen: Vec<String>,
}

/// A driver that every start loads by its name.
#[derive(Debug)]
struct AtStart {
    driver: String,
    by: String,
    how: How,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    /// In a list, or with `modprobe -b`: what is to be left alone is.
    Listed,
    /// With `modprobe`: a command in the place of loading it still counts.
    Named,
    /// With `insmod`, which goes by no settings.
    Put,
}

/// A driver, and who may ask for it.
pub(crate) struct Driver<'a> {
    /// With `_`, as the lists have it.
    pub name: &'a str,
    /// The names by which a program makes the kernel ask for it.
    pub by: &'a [&'a str],
    /// It is also loaded for what is plugged in.
    pub plugged: bool,
}

/// What comes of asking for a driver.
pub(crate) enum Asked {
    Loaded(Way),
    Refused,
    /// Nobody can say, and why.
    Unknown(String),
}

/// The modules of a kernel, as far as one driver goes.
struct There<'a> {
    names: &'a BTreeMap<String, Vec<u8>>,
    /// It comes in when it is loaded itself, or one that brings it along.
    bring_it: BTreeSet<String>,
    /// Those that do not work without it.
    need_it: BTreeSet<&'a str>,
    /// The names that lead to one of those that bring it in.
    list: Vec<&'a (String, String)>,
}

/// Who brings a driver in.
pub(crate) enum By {
    /// Somebody who asks for this name.
    Name(String),
    /// Every start, for this file says so.
    Start(String),
    /// A device, for a rule in this file says so.
    Rule(String),
}

/// How a driver comes in.
pub(crate) struct Way {
    pub by: By,
    /// The driver itself, or another one that brings it along.
    pub leads_to: String,
    /// That one does not work without it.
    pub is_needed: bool,
    /// Why something that was meant to keep it out does not.
    pub but: Option<String>,
}

/// A device tells what it is after a sign for the way it is connected:
/// `usb:v0411p001C`.
pub(crate) fn is_a_device(name: &str) -> bool {
    let kind = name.split_once(':').map(|(kind, _)| kind);
    kind.is_some_and(|kind| kind != "devname")
}

/// `-` and `_` are one letter in these names, but not between brackets.
fn spelled(name: &[u8]) -> Vec<u8> {
    let mut in_a_set = false;
    let letters = name.iter().map(|letter| {
        match letter {
            b'[' => in_a_set = true,
            b']' => in_a_set = false,
            _ => {}
        }
        match letter {
            b'-' if !in_a_set => b'_',
            other => *other,
        }
    });
    letters.collect()
}

impl Told {
    fn read(tree: &Tree, line: &KernelLines, program: &[u8], unseen: &mut Vec<String>) -> Told {
        let small = [&b"busybox"[..], b"toybox"];
        let small = small.iter().any(|one| program.starts_with(one));
        let (places, single) = match program {
            b"kmodloader" => (&[][..], Some(&b"/etc/modules.conf"[..])),
            _ if small => (&PLACES[..1], Some(&b"/etc/modprobe.conf"[..])),
            b"kmod" => (PLACES, None),
            _ => (PLACES, Some(&b"/etc/modprobe.conf"[..])),
        };
        let mut told = Told {
            program: shown(program),
            knows_together: !small && program != b"kmodloader",
            ..Told::default()
        };
        let knows_commands = !small && program != b"kmodloader";
        let mut files = tree.first_of_each_name(places, b".conf");
        files.extend(single.map(<[u8]>::to_vec));
        for file in files {
            let bytes = tree.says(&file, FILE_MAX, unseen).unwrap_or_default();
            // A `\` at the end goes on in the next line.
            let whole = String::from_utf8_lossy(&bytes).replace("\\\n", " ");
            for line in whole.lines() {
                let line = line.split('#').next().unwrap_or_default();
                let words: Vec<&[u8]> = line.split_whitespace().map(str::as_bytes).collect();
                let lines = told.aliases.len()
                    + told.commands.len()
                    + told.together.len()
                    + told.options.len();
                if lines > LINES || line.len() > LINE {
                    tell(
                        unseen,
                        format!("`{}` has more in it than is read", shown(&file)),
                    );
                    break;
                }
                match words[..] {
                    [b"blacklist", driver, ..] => _ = told.left_alone.insert(plain(driver)),
                    [b"install", driver, command, ..] if knows_commands => {
                        let command = (spelled(driver), command.to_vec(), shown(&file));
                        told.commands.push(command);
                    }
                    [b"install", driver, _, ..] => {
                        told.passed_over.push((spelled(driver), shown(&file)));
                    }
                    [b"alias", what, leads_to, ..] => {
                        told.aliases.push((spelled(what), plain(leads_to)));
                    }
                    [b"softdep", ..] => {
                        told.together.extend(Together::of(name(&file), &words));
                    }
                    [b"options", driver, ..] => {
                        let settings = words[2..].iter().map(|one| (plain(driver), shown(one)));
                        told.options.extend(settings);
                    }
                    _ => {}
                }
            }
        }
        // Every entry that may be the one that starts has to say so.
        for word in line.words().iter().filter(|word| word.sure) {
            let drivers = word.text.strip_prefix("modprobe.blacklist=");
            let drivers = drivers.into_iter().flat_map(|all| all.split(','));
            let drivers = drivers.map(|driver| plain(driver.as_bytes()));
            told.left_alone.extend(drivers);
        }
        told
    }

    /// Whether a command stands in the place of loading this, and nothing comes
    /// of it. Of several the first counts.
    fn refuses(&self, driver: &str) -> Result<bool, String> {
        let driver = spelled(driver.as_bytes());
        let mut commands = self.commands.iter();
        match commands.find(|(pattern, ..)| fits(pattern, &driver)) {
            None => Ok(false),
            Some((_, command, _)) if matches!(name(command), b"false" | b"true") => Ok(true),
            Some((_, command, file)) => Err(format!(
                "`{file}` starts `{}` in the place of loading `{}`, and what that does is not \
                 known",
                shown(command),
                shown(&driver)
            )),
        }
    }

    /// The drivers a name leads to, and whether it is just the driver's own.
    /// A command can stand in the place of the name, too.
    fn leads(&self, name: &str, there: &There) -> Result<Vec<(String, bool)>, String> {
        let spelled_name = spelled(name.as_bytes());
        let own = self.aliases.iter();
        let own = own.filter(|(pattern, _)| fits(pattern, &spelled_name));
        let own: Vec<(String, bool)> = own.map(|(_, driver)| (driver.clone(), false)).collect();
        if !own.is_empty() {
            return Ok(own);
        }
        let driver = plain(name.as_bytes());
        if there.names.contains_key(&driver) {
            return Ok(vec![(driver, true)]);
        }
        if self.refuses(name)? {
            return Ok(Vec::new());
        }
        let listed = there.list.iter();
        let listed = listed.filter(|(one, _)| spelled(one.as_bytes()) == spelled_name);
        Ok(listed.map(|(_, driver)| (driver.clone(), false)).collect())
    }

    /// The drivers that bring this one in: itself, those that need it, and those
    /// it is loaded together with. Of several lines about one of these the first
    /// counts, in the order of the names of the files.
    fn bring_in(
        &self,
        driver: &str,
        modules: &Modules,
        needs: &BTreeSet<(String, String)>,
    ) -> BTreeSet<String> {
        let need_it = needs.iter().filter(|(_, other)| other == driver);
        let need_it = need_it.map(|(one, _)| one.clone());
        let mut found: BTreeSet<String> = need_it.chain([driver.to_string()]).collect();
        let lines = self.together.iter().chain(&modules.together);
        let mut lines: Vec<&Together> = lines.filter(|_| self.knows_together).collect();
        lines.sort_by(|a, b| a.file.cmp(&b.file));
        // Which drivers bring each one along.
        let mut along: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut known: BTreeSet<&str> = BTreeSet::new();
        for line in lines {
            let is_a_pattern = line.driver.iter().any(|b| b"*?[".contains(b));
            let one = std::str::from_utf8(&line.driver).unwrap_or_default();
            let one = modules.names.get_key_value(one).map(|(name, _)| name);
            let all = modules.names.keys().filter(|_| is_a_pattern);
            let fit = all.filter(|name| fits(&line.driver, name.as_bytes()));
            for one in one.into_iter().chain(fit) {
                if known.insert(one) {
                    for other in &line.others {
                        along.entry(other).or_default().push(one);
                    }
                }
            }
        }
        if !found.iter().any(|one| along.contains_key(&one[..])) {
            return found;
        }
        for (one, other) in needs {
            along.entry(other).or_default().push(one);
        }
        let mut ahead: Vec<String> = found.iter().cloned().collect();
        while let Some(one) = ahead.pop() {
            for other in along.get(&one[..]).into_iter().flatten() {
                if found.insert(other.to_string()) {
                    ahead.push(other.to_string());
                }
            }
        }
        found
    }

    /// How `driver` comes in when somebody asks by this name, if it does.
    fn brings(&self, driver: &str, name: &str, there: &There) -> Result<Option<Way>, String> {
        let mut unknown = None;
        for (leads_to, by_its_own_name) in self.leads(name, there)? {
            if !there.bring_it.contains(&leads_to[..]) || !there.names.contains_key(&leads_to) {
                continue;
            }
            match self.loads(&leads_to, by_its_own_name, driver) {
                Ok(false) => {}
                Ok(true) => {
                    return Ok(Some(Way {
                        by: By::Name(name.to_string()),
                        but: self.in_vain(driver, &leads_to),
                        is_needed: there.need_it.contains(&leads_to[..]),
                        leads_to,
                    }))
                }
                Err(why) => unknown = Some(why),
            }
        }
        unknown.map_or(Ok(None), Err)
    }

    /// Whether `driver` comes in when a name leads to `leads_to`, which needs
    /// it or is the driver itself.
    fn loads(&self, leads_to: &str, by_its_own_name: bool, driver: &str) -> Result<bool, String> {
        let left_alone = !by_its_own_name && self.left_alone.contains(leads_to);
        Ok(!left_alone && !self.refuses(leads_to)? && !self.refuses(driver)?)
    }

    /// Why something that was meant to keep the driver out does not.
    fn in_vain(&self, driver: &str, leads_to: &str) -> Option<String> {
        if self.left_alone.contains(driver) {
            return Some(match leads_to == driver {
                true => format!(
                    "`blacklist {driver}` does not count for a driver that is asked for by its own \
                     name"
                ),
                false => format!(
                    "`blacklist {driver}` does not keep out what another driver brings along"
                ),
            });
        }
        let name = spelled(driver.as_bytes());
        let mut lines = self.passed_over.iter();
        let (_, file) = lines.find(|(pattern, _)| fits(pattern, &name))?;
        Some(format!(
            "the `install` in `{file}` does nothing here, for `{}` loads the drivers and does not \
             know it",
            self.program
        ))
    }
}

/// The names that `modprobe` is called with, and whether it leaves alone what is
/// to be left alone. Nothing for one that loads nothing.
fn named<'a>(mut words: impl Iterator<Item = &'a [u8]>) -> (Vec<&'a [u8]>, How) {
    let (mut names, mut all, mut how) = (Vec::new(), false, How::Named);
    while let Some(word) = words.next() {
        let long: Option<&[u8]> = match word {
            b"--all" => Some(b"a"),
            b"--use-blacklist" => Some(b"b"),
            b"--remove" | b"--dry-run" | b"--show" | b"--show-depends" | b"--showconfig" => {
                Some(b"r")
            }
            word => word.strip_prefix(b"--").map(|_| &b""[..]),
        };
        let Some(letters) = long.or_else(|| word.strip_prefix(b"-")) else {
            names.push(word);
            if all {
                continue;
            }
            break;
        };
        if letters.iter().any(|letter| b"rnDcR".contains(letter)) {
            return (Vec::new(), how);
        }
        if matches!(word, b"--set-version" | b"--dirname" | b"--config") {
            words.next();
        }
        all |= letters.contains(&b'a');
        if letters.contains(&b'b') {
            how = How::Listed;
        }
        // The next word belongs to one of these.
        if matches!(letters.last(), Some(b'C' | b'd' | b'S')) {
            words.next();
        }
    }
    (names, how)
}

/// What the start loads without anybody asking for it.
fn at_every_start(tree: &Tree, startup: &Startup, unseen: &mut Vec<String>) -> Vec<AtStart> {
    let mut files = tree.first_of_each_name(LISTS, b".conf");
    files.push(b"/etc/modules".to_vec());
    for place in [&b"/etc/modules.d"[..], b"/etc/modules-boot.d"] {
        files.extend(tree.list(place).iter().map(|name| join(place, name)));
    }
    let mut found = Vec::new();
    let mut add = |driver: &[u8], by: &[u8], how: How| {
        if found.len() < LINES {
            let (driver, by) = (plain(driver), shown(by));
            found.push(AtStart { driver, by, how });
        }
    };
    for file in files {
        let bytes = tree.says(&file, FILE_MAX, unseen).unwrap_or_default();
        for line in bytes.split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
            let name = line.split(u8::is_ascii_whitespace).next();
            let name = name.filter(|name| !name.is_empty() && !name.starts_with(b"#"));
            if let Some(name) = name.filter(|name| !name.starts_with(b";")) {
                add(name, &file, How::Listed);
            }
        }
    }
    // The first is systemd's word, and the other one what the initial memory disk
    // of Alpine goes by.
    let alpines = command(tree, b"mkinitfs").is_some();
    for word in startup.kernel_line.words() {
        let of_systemd = ["modules_load=", "modules-load="].map(|begins| (begins, How::Listed));
        let of_alpine = alpines.then_some(("modules=", How::Named));
        for (begins, how) in of_systemd.into_iter().chain(of_alpine) {
            let names = word.text.strip_prefix(begins).into_iter();
            for name in names.flat_map(|all| all.split(',')) {
                add(name.as_bytes(), word.by.as_bytes(), how);
            }
        }
    }
    for (driver, by, how) in by_commands(tree, &startup.started, unseen) {
        add(&driver, &by, how);
    }
    found
}

/// What commands load that are run at every start, and by which file.
fn by_commands(
    tree: &Tree,
    started: &[Started],
    unseen: &mut Vec<String>,
) -> Vec<(Vec<u8>, Vec<u8>, How)> {
    let loads = |word: &[u8]| matches!(name(word), b"modprobe" | b"insmod");
    let runs = |one: &Started| {
        one.when.on_the_way_up() && !one.uncalled && one.words.iter().any(|word| loads(word))
    };
    let texts = started.iter().filter(|one| runs(one)).map(|one| one.text);
    let texts: BTreeSet<usize> = texts.collect();
    let started = started.iter().filter(|one| texts.contains(&one.text));
    let started: Vec<Started> = started.cloned().collect();
    let (all, mut work) = (All::of(&started), Work::of(WORK_MAX, tree));
    let mut found = Vec::new();
    for (index, one) in started.iter().enumerate() {
        // What is in a file by then that it reads.
        let _ = work.command(one, &all, index);
        let words = one.with_marks();
        let own = own_word(words, loads).filter(|at| loads(&words[*at]) && runs(one));
        let Some(own) = own else {
            continue;
        };
        let mut told = words[own + 1..].to_vec();
        let mut is_known = true;
        if words[..own].iter().any(|word| name(word) == b"xargs") {
            // `cat list | xargs modprobe -a`
            let more = work.input(&all, index, 0);
            is_known &= more.is_some();
            let more = more.unwrap_or_default();
            let more = more.split(u8::is_ascii_whitespace);
            told.extend(more.filter(|word| !word.is_empty()).map(<[u8]>::to_vec));
        }
        let is_modprobe = name(&words[own]) == b"modprobe";
        let (names, how) = match is_modprobe {
            true => named(told.iter().map(Vec::as_slice)),
            false => {
                let mut files = told.iter().filter(|word| !word.starts_with(b"-"));
                (
                    files.next().map(Vec::as_slice).into_iter().collect(),
                    How::Put,
                )
            }
        };
        for word in names {
            // `insmod /lib/modules/$(uname -r)/kernel/x.ko`
            let end = word.rsplit(|b| *b == MARK).next().unwrap_or_default();
            let word = if end.contains(&b'/') { name(end) } else { word };
            let names = match word.contains(&MARK) {
                true => each(word, &started, &all, index, &work),
                false => Some(vec![word.to_vec()]),
            };
            is_known &= names.is_some();
            for mut word in names.into_iter().flatten() {
                // `modprobe $line`, with more in the line.
                let end = word.iter().position(u8::is_ascii_whitespace);
                word.truncate(end.unwrap_or(word.len()));
                let driver = match is_modprobe {
                    true => word,
                    false => match module_name(name(&word)) {
                        Some(driver) => driver.into_bytes(),
                        None => continue,
                    },
                };
                found.push((driver, one.by.clone(), how));
            }
        }
        // The lists that everybody has are read here already, and what a device
        // calls itself is known to it alone.
        let goes_through = |list: &&str| {
            let mut own = started.iter().filter(|other| other.text == one.text);
            own.any(|other| {
                let words = other.with_marks().iter().chain(&other.of_file);
                let mut words = words.map(|word| String::from_utf8_lossy(word));
                words.any(|word| word.contains(*list))
            })
        };
        let lists = ["/etc/modules", "/modules-load.d", "modalias"];
        if !is_known && !lists.iter().any(goes_through) {
            let says = format!(
                "`{}` loads a driver whose name is not known here: `{}`",
                shown(&one.by),
                shown(&one.line())
            );
            tell(unseen, says);
        }
    }
    found
}

/// What the rules of udev load when a device comes, whatever it calls itself:
/// `RUN{builtin}+="kmod load x"`, and `modprobe` in one of their commands.
fn by_rules(tree: &Tree, startup: &Startup, unseen: &mut Vec<String>) -> Vec<AtStart> {
    let mut found = Vec::new();
    let mut add = |driver: &str, by: &[u8], how: How| {
        if found.len() < LINES {
            let (driver, by) = (plain(driver.as_bytes()), shown(by));
            found.push(AtStart { driver, by, how });
        }
    };
    let rules = match command(tree, b"udevadm") {
        Some(_) => super::startup::udev::rules(tree, unseen),
        None => Vec::new(),
    };
    for (path, bytes) in &rules {
        let text = String::from_utf8_lossy(bytes).replace("\\\n", " ");
        let lines = text.lines().map(str::trim_start);
        for line in lines.filter(|line| !line.starts_with('#')) {
            for (at, key) in line.match_indices("RUN{builtin}") {
                let value = line[at + key.len()..].trim_start_matches([' ', '\t', '+', ':', '=']);
                let value = value
                    .strip_prefix('"')
                    .and_then(|value| value.split('"').next());
                let names = value.and_then(|value| value.trim().strip_prefix("kmod load"));
                let names = names.unwrap_or_default().split_whitespace();
                // `$env{MODALIAS}` is what the device calls itself.
                for name in names.filter(|name| !name.contains(['$', '%'])) {
                    add(name, path, How::Listed);
                }
            }
        }
    }
    let of_a_rule = |one: &&Started| name(split(&one.by).0) == b"rules.d";
    for one in startup.started.iter().filter(of_a_rule) {
        let mut words = one.words.iter().map(|word| &word[..]);
        if words.next().map(name) == Some(b"modprobe") {
            let (names, how) = named(words);
            for name in names {
                add(&shown(name), &one.by, how);
            }
        }
    }
    found
}

impl Modprobe {
    pub fn read(tree: &Tree, startup: &Startup) -> Modprobe {
        let line = &startup.kernel_line;
        let mut found = Modprobe::default();
        let program = command(tree, b"modprobe");
        let called = program.as_deref().map_or(&b"kmod"[..], name);
        found.there = program.is_some();
        found.by_the_kernel = Told::read(tree, line, called, &mut found.unseen);
        // udev has kmod built in.
        found.for_devices = match command(tree, b"udevadm").is_some() && called != b"kmod" {
            true => Told::read(tree, line, b"kmod", &mut found.unseen),
            false => found.by_the_kernel.clone(),
        };
        // The kernel goes by the last of these, and takes `-` for another sign.
        if let Some(word) = line.last("module_blacklist").filter(|word| word.sure) {
            found.refused = word.text.split(',').map(str::to_string).collect();
        }
        found.takes_none = takes_none(line);
        found.options = told_on_the_line(line);
        for told in [&found.by_the_kernel, &found.for_devices] {
            found.options.extend(told.options.iter().cloned());
        }
        found.at_start = at_every_start(tree, startup, &mut found.unseen);
        found.by_rules = by_rules(tree, startup, &mut found.unseen);
        found
    }

    /// Whether a driver is given this setting, by a file or on the kernel's
    /// line: `y=1`, where the last word can be any that says yes.
    pub fn is_given(&self, driver: &str, setting: &str) -> bool {
        let own = self.options.iter().filter(|(one, _)| one == driver);
        let mut values = own.filter_map(|(_, says)| match says.split_once('=') {
            Some((key, value)) => (key == setting).then_some(value),
            None => (says == setting).then_some("1"),
        });
        values.any(|value| !is_no(value))
    }

    /// How what is loaded by its name brings this driver in, if it does: at
    /// every start, or by a rule about devices.
    fn by_its_name(
        &self,
        all: &[AtStart],
        by: fn(String) -> By,
        driver: &str,
        modules: &Modules,
    ) -> Result<Option<Way>, String> {
        // Lists are read by the program that knows most.
        let told = |how: How| match how {
            How::Listed => &self.for_devices,
            _ => &self.by_the_kernel,
        };
        let brings = |told: &Told| told.bring_in(driver, modules, &modules.needs);
        let both = [&self.for_devices, &self.by_the_kernel].map(brings);
        let mut unknown = None;
        for one in all {
            let bring_it = &both[usize::from(one.how != How::Listed)];
            let brings_it = one.how != How::Put && bring_it.contains(&one.driver);
            if !modules.names.contains_key(&one.driver) || one.driver != driver && !brings_it {
                continue;
            }
            let told = told(one.how);
            let loads = match one.how {
                How::Put => Ok(true),
                how => told.loads(&one.driver, how == How::Named, driver),
            };
            match loads {
                Ok(false) => {}
                Ok(true) => {
                    let pair = (one.driver.clone(), driver.to_string());
                    return Ok(Some(Way {
                        by: by(one.by.clone()),
                        is_needed: modules.needs.contains(&pair),
                        leads_to: one.driver.clone(),
                        but: told.in_vain(driver, &one.driver),
                    }));
                }
                Err(why) => unknown = Some(why),
            }
        }
        unknown.map_or(Ok(None), Err)
    }

    /// Whether the kernel can ask anybody for a driver.
    pub fn kernel_can_ask(&self, facts: &Facts) -> Result<bool, String> {
        let Some((path, by)) = facts.sysctl.value("kernel/modprobe") else {
            return Ok(self.there);
        };
        let path = path.as_bytes();
        let there = facts.tree.stat(path).is_some_and(|(_, meta)| meta.starts());
        match name(path) {
            b"modprobe" => Ok(there),
            b"false" | b"true" => Ok(false),
            _ if !there => Ok(false),
            _ => Err(format!(
                "`{by}` has the kernel start `{}` when it wants a driver, and what that does is \
                 not known",
                shown(path)
            )),
        }
    }
}

/// Whether the kernel takes no driver from anybody before the first program
/// runs: `nomodule`, or the setting for the same on its line.
fn takes_none(line: &KernelLines) -> bool {
    let words = line.words().into_iter().filter(|word| !word.handed_on);
    let mut own = words.filter_map(|word| {
        let value = word.text.strip_prefix("nomodule")?;
        let value = if value.is_empty() {
            "1"
        } else {
            value.strip_prefix('=')?
        };
        Some(word.sure && !is_no(value))
    });
    let settings = line.sysctl().into_iter();
    let mut settings = settings.filter(|one| one.name == "kernel.modules_disabled");
    own.next_back().unwrap_or_default() || settings.any(|one| one.sure && one.value == "1")
}

/// `firewire_ohci.remote_dma=1`: a setting for a driver, wherever that is.
fn told_on_the_line(line: &KernelLines) -> Vec<(String, String)> {
    let words = line.words().into_iter().filter(|word| !word.handed_on);
    let own = words.filter_map(|word| {
        let (driver, setting) = word.text.split_once('.')?;
        Some((plain(driver.as_bytes()), setting.to_string()))
    });
    own.collect()
}

/// What comes of asking for a driver that is among these modules.
pub(crate) fn asked(facts: &Facts, wanted: &Driver, modules: &Modules) -> Asked {
    let (modprobe, driver) = (&facts.modprobe, wanted.name);
    if modprobe.takes_none || modprobe.refused.contains(driver) {
        return Asked::Refused;
    }
    // What the start loads comes before all settings of the running kernel.
    let mut unknown = match modprobe.by_its_name(&modprobe.at_start, By::Start, driver, modules) {
        Ok(None) => None,
        Ok(Some(way)) => return Asked::Loaded(way),
        Err(why) => Some(why),
    };
    // Once it is told so the kernel takes no driver from anybody any more. But
    // what is plugged in as the system starts gets its driver about then.
    let closed = facts.sysctl.value("kernel/modules_disabled");
    let closed = closed.filter(|(value, _)| *value == "1");
    let loaded = |way: Way| match closed {
        None => Asked::Loaded(way),
        Some((_, by)) => Asked::Unknown(format!(
            "after `{by}` has set `kernel.modules_disabled` the kernel takes no driver any more, \
             and whether `{driver}` was loaded before that, for something plugged in as the \
             system starts, is not known"
        )),
    };
    match modprobe.by_its_name(&modprobe.by_rules, By::Rule, driver, modules) {
        Ok(None) => {}
        Ok(Some(way)) => return loaded(way),
        Err(why) => unknown = Some(why),
    }
    let (kernel_asks, doubt) = match modprobe.kernel_can_ask(facts) {
        Ok(it_does) => (it_does, None),
        Err(why) => (true, Some(why)),
    };
    let by_programs = kernel_asks && !wanted.by.is_empty() && closed.is_none();
    let ways = [
        (by_programs, &modprobe.by_the_kernel, false),
        (wanted.plugged, &modprobe.for_devices, true),
    ];
    let refused = |told: &Told| told.refuses(driver) == Ok(true);
    let ways = ways
        .iter()
        .filter(|(open, told, _)| *open && !refused(told));
    let ways: Vec<&(bool, &Told, bool)> = ways.collect();
    if ways.is_empty() {
        return unknown.map_or(Asked::Refused, Asked::Unknown);
    }
    let own_words;
    let (list, needs) = match &modules.asked_by {
        Some(list) => (list, &modules.needs),
        None => match own_words_of(facts, driver, modules) {
            Ok(both) => {
                own_words = both;
                (&own_words.0, &own_words.1)
            }
            Err(why) => return Asked::Unknown(why),
        },
    };
    let need_it = needs.iter().filter(|(_, other)| other == driver);
    let need_it: BTreeSet<&str> = need_it.map(|(one, _)| &one[..]).collect();
    for (_, told, devices) in ways {
        let bring_it = told.bring_in(driver, modules, needs);
        let list = list.iter();
        let list = list.filter(|(_, leads_to)| bring_it.contains(&leads_to[..]));
        let mut list: Vec<&(String, String)> = list.collect();
        list.sort_by_key(|(_, leads_to)| leads_to != driver);
        let there = There {
            names: &modules.names,
            bring_it,
            need_it: need_it.clone(),
            list,
        };
        for name in names(wanted, &there, *devices, &modules.version) {
            let doubt = doubt.as_ref().filter(|_| !devices);
            match (told.brings(driver, name, &there), doubt) {
                (Ok(None), _) => {}
                (Ok(Some(way)), None) => return loaded(way),
                (Ok(Some(_)), Some(why)) => unknown = Some(why.clone()),
                (Err(why), _) => unknown = Some(why),
            }
        }
    }
    unknown.map_or(Asked::Refused, Asked::Unknown)
}

/// The names a driver is asked for by.
fn names<'a>(wanted: &Driver<'a>, there: &There<'a>, devices: bool, version: &str) -> Vec<&'a str> {
    if devices {
        let names = there.list.iter().map(|(name, _)| &name[..]);
        return names
            .filter(|name| is_a_device(name))
            .take(DEVICES)
            .collect();
    }
    // Before 3.9 the kernel asked for a file system by its bare name.
    let bare = release(version).is_some_and(|version| version < (3, 9));
    let names = wanted.by.iter().map(|name| match name.strip_prefix("fs-") {
        Some(rest) if bare => rest,
        _ => name,
    });
    names.collect()
}

type Lists = (Vec<(String, String)>, BTreeSet<(String, String)>);

/// Without lists whoever loads a driver reads it out of the drivers. Here they
/// are the one in question and those that are called after it.
fn own_words_of(facts: &Facts, driver: &str, modules: &Modules) -> Result<Lists, String> {
    let (mut names, mut needs) = (Vec::new(), BTreeSet::new());
    let mut read = false;
    let from = modules.names.range(driver.to_string()..);
    for (module, path) in from.take_while(|(module, _)| module.starts_with(driver)) {
        if !matches!(module.as_bytes().get(driver.len()), None | Some(b'_')) {
            continue;
        }
        let bytes = match facts.tree.read(path, FILE_MAX) {
            Found::There(bytes) if path.ends_with(b".ko") => bytes,
            _ => {
                read = false;
                break;
            }
        };
        read = true;
        for name in told_by(&bytes, &Word::new(b"alias=")) {
            names.push((name, module.clone()));
        }
        for others in told_by(&bytes, &Word::new(b"depends=")) {
            let others = others.split(',').map(|one| plain(one.as_bytes()));
            needs.extend(others.map(|other| (module.clone(), other)));
        }
    }
    match read {
        true => Ok((names, needs)),
        false => Err(format!(
            "by which names somebody asks for `{driver}` is not known: `{}` has no \
             `modules.alias`, and what the driver says of itself cannot be read here",
            shown(&modules.directory)
        )),
    }
}

/// What stands behind a word like `alias=` in a module, wherever it does.
fn told_by(module: &[u8], word: &Word) -> Vec<String> {
    const MOST: usize = 4096;
    let (mut found, mut from) = (Vec::new(), 0);
    while let Some(at) = word.find(module, from).filter(|_| found.len() < MOST) {
        from = at + word.len();
        // `modalias=` is another one.
        if at > 0 && (module[at - 1].is_ascii_alphanumeric() || module[at - 1] == b'_') {
            continue;
        }
        let rest = &module[from..];
        let end = rest.iter().take(1024).position(|b| *b == 0);
        found.extend(end.map(|end| shown(&rest[..end])));
    }
    found
}
