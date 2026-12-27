//! By which name the system goes to what is on the disk.
//!
//! The lists of the rules have names: `/home`, `/opt`, `/etc`. Any directory can
//! be a link, and any file. Where `/usr` is made as a whole, what belongs to one
//! machine lies below `/var`; a root that nobody writes to has its settings on
//! another partition, and a large disk has the data of a service. What is on the
//! disk is known here by where it really is. So all links are asked that are
//! there, and what one of them leads to goes by the name of that link:
//! everything is said of it that is said where there is no link.
//!
//! Unless its own place says what it is for. `/etc/httpd/logs` leads to
//! `/var/log/httpd`, and these are logs all the same; `/bin` is one more name for
//! `/usr/bin`. Which places say so is in the standard for the directories of a
//! system. Of a partition of somebody's own it says nothing.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;

use super::{split, within, Then, Tree};

/// What the name of a directory says of all that is in it. Of what is further
/// down here a rule asks more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Says {
    /// Nothing that anybody knows: `/ssd`, `/persist`.
    Nothing,
    /// That it is somebody's, or on another disk: not what the system has there.
    Kept,
    /// That services write it.
    Written,
    /// That the system is set up by it.
    Settings,
    /// That it is the system's: programs, libraries, what it boots.
    System,
    /// That it is there for a while, and made when the system runs.
    Passing,
}

/// The directories of the standard (Filesystem Hierarchy Standard 3.0), and a
/// few that most systems have beside them. The deepest one counts.
#[rustfmt::skip]
const STANDARD: &[(&str, Says)] = &[
    ("/bin", Says::System), ("/sbin", Says::System), ("/lib", Says::System),
    ("/lib32", Says::System), ("/lib64", Says::System), ("/libx32", Says::System),
    ("/boot", Says::System), ("/boot/efi", Says::System), ("/efi", Says::System),
    ("/opt", Says::System), ("/usr", Says::System), ("/usr/bin", Says::System),
    ("/usr/games", Says::System), ("/usr/include", Says::System), ("/usr/lib", Says::System),
    ("/usr/lib32", Says::System), ("/usr/lib64", Says::System), ("/usr/libexec", Says::System),
    ("/usr/libx32", Says::System), ("/usr/local", Says::System), ("/usr/sbin", Says::System),
    ("/usr/share", Says::System), ("/usr/src", Says::System),
    // Each directory in these is named after what it was built from.
    ("/gnu/store", Says::System), ("/nix/store", Says::System),
    ("/etc", Says::Settings), ("/usr/local/etc", Says::Settings),
    ("/var", Says::Written), ("/var/account", Says::Written), ("/var/backups", Says::Written),
    ("/var/cache", Says::Written), ("/var/crash", Says::Written), ("/var/db", Says::Written),
    ("/var/games", Says::Written), ("/var/lib", Says::Written), ("/var/log", Says::Written),
    ("/var/mail", Says::Written), ("/var/spool", Says::Written), ("/var/www", Says::Written),
    ("/var/yp", Says::Written),
    ("/data", Says::Kept), ("/home", Says::Kept), ("/media", Says::Kept), ("/mnt", Says::Kept),
    ("/root", Says::Kept), ("/srv", Says::Kept),
    ("/dev", Says::Passing), ("/proc", Says::Passing), ("/run", Says::Passing),
    ("/sys", Says::Passing), ("/tmp", Says::Passing), ("/var/lock", Says::Passing),
    ("/var/run", Says::Passing), ("/var/tmp", Says::Passing),
];

/// What the name of a path says, and whether it is one of the standard's
/// directories itself.
fn says(path: &[u8]) -> (Says, bool) {
    let all = STANDARD.iter();
    let all = all.filter(|(place, _)| within(path, place.as_bytes()));
    match all.max_by_key(|(place, _)| place.len()) {
        // `/var/home`: the standard does not say what else can be in there.
        Some(("/var", _)) if path != b"/var" => (Says::Kept, false),
        Some((place, says)) => (*says, place.as_bytes() == path),
        None => (Says::Nothing, false),
    }
}

/// Whether what lies at `real` goes by the name of a link that leads there.
fn goes_by(link: &[u8], real: &[u8]) -> bool {
    // One can lead to a directory that it is in.
    if real == b"/" || within(link, real) {
        return false;
    }
    let ((of_the_link, is_a_place), (its_own, has_a_place)) = (says(link), says(real));
    let is_a_home = |path: &[u8]| matches!(path, b"/home" | b"/root");
    match (is_a_place, has_a_place) {
        // `/lib64` is `/usr/lib`, `/var` is `/tmp` on a router: both are names
        // that say something. `/data` says less than `/opt`, which leads there.
        (true, true) => {
            its_own == Says::Kept
                && !is_a_home(real)
                && (is_a_home(link) || (Says::Written..=Says::System).contains(&of_the_link))
        }
        // All of a directory of the standard is somewhere else.
        (true, false) => its_own != Says::Passing,
        // All of `/home` is not what a link in `/var/www` is called.
        (false, true) => false,
        (false, false) => match of_the_link {
            Says::System | Says::Settings => its_own <= Says::Kept,
            Says::Written => its_own == Says::Nothing,
            // In a home, and where other disks are, somebody made it for himself.
            Says::Kept => {
                let above = split(link).0;
                let is_somebodys = within(link, b"/home") && above != b"/home";
                let of_another_disk = within(link, b"/mnt") || within(link, b"/media");
                its_own == Says::Nothing
                    && !(is_somebodys || of_another_disk || within(link, b"/root"))
            }
            Says::Nothing | Says::Passing => false,
        },
    }
}

/// What links lead to one place.
#[derive(Debug, Default)]
struct Led {
    /// The name that it goes by.
    called: Option<Vec<u8>>,
    /// Links that are one more name for it.
    also: Vec<Vec<u8>>,
}

#[derive(Debug, Default)]
pub(super) struct Names {
    by: HashMap<Vec<u8>, Led>,
    /// How long the paths in it are, the longest first: most have none on their
    /// way.
    lengths: Vec<usize>,
}

pub(super) type Known = Arc<Names>;

impl Names {
    /// The places on the way to this one that links lead to, the deepest first.
    fn on_the_way<'n>(&'n self, real: &'n [u8]) -> impl Iterator<Item = (usize, &'n Led)> {
        let ends = self.lengths.iter().filter(move |end| {
            let next = real.get(**end);
            **end == real.len() || next == Some(&b'/')
        });
        ends.filter_map(move |end| Some((*end, self.by.get(&real[..*end])?)))
    }

    fn called<'p>(&self, real: &'p [u8]) -> Cow<'p, [u8]> {
        let mut all = self.on_the_way(real);
        let found = all.find_map(|(end, led)| Some((end, led.called.as_deref()?)));
        match found {
            Some((end, name)) => Cow::Owned([name, &real[end..]].concat()),
            None => Cow::Borrowed(real),
        }
    }

    fn add(&mut self, real: &[u8], name: Vec<u8>, is_a_directory: bool) {
        let place = self.lengths.binary_search_by(|known| real.len().cmp(known));
        if let Err(place) = place {
            self.lengths.insert(place, real.len());
        }
        let led = self.by.entry(real.to_vec()).or_default();
        if goes_by(&name, real) {
            // Of several the one of which most is asked, and of these the shortest.
            let weight = |name: &[u8]| (says(name).0, Reverse((name.len(), name.to_vec())));
            let known = led.called.as_deref().map(weight);
            if known.is_none_or(|known| weight(&name) > known) {
                led.called = Some(name);
            }
        } else if is_a_directory {
            led.also.push(name);
        }
    }
}

impl Tree {
    /// Whether anybody has to know of this link: what it leads to may go by its
    /// name, or is a directory somewhere else.
    pub(super) fn leads_elsewhere(&self, link: &[u8]) -> bool {
        let is_a_place = says(link).1;
        // What lies beside it is called as much as itself.
        let beside = |to: &[u8]| !to.contains(&b'/') && !is_a_place;
        if self.link(link).is_none_or(|to| beside(&to)) {
            return false;
        }
        let real = self.end_of(link).0;
        is_a_place
            || says(&real).0 <= Says::Kept
            || self.entry(&real).is_ok_and(|meta| meta.is_directory())
    }

    /// Learn from the links that are there by which names the system goes to what
    /// is on the disk. `links` are the paths of all that can say so; those that
    /// are made at the start are known here. `shown` are directories that the
    /// system shows in another place, and that place. Of a system inside of this
    /// one `is_ours` says so: a link there means something else.
    pub fn learn_names(
        &self,
        links: &[Vec<u8>],
        shown: &[(Vec<u8>, Vec<u8>)],
        is_ours: impl Fn(&[u8], &[u8]) -> bool,
    ) {
        let made = self.written_later();
        let made = made.iter().filter_map(|(path, later)| match later.then {
            Some(Then::Link(_)) => Some(path.clone()),
            _ => None,
        });
        let led = links.iter().cloned().chain(made).map(|link| {
            let real = self.end_of(&link).0;
            (link, real)
        });
        let mounted = shown.iter().map(|(real, at)| (at.clone(), real.clone()));
        let mut led: Vec<(Vec<u8>, Vec<u8>)> = led.chain(mounted).collect();
        // A link can lie in a directory that goes by another name itself: that is
        // the one above it, which comes first.
        led.sort_by_key(|(link, _)| (Reverse(says(link).1), link.len()));
        let mut names = Names::default();
        for (link, real) in led {
            let name = names.called(&link).into_owned();
            // The same place, by the name that one of the others gave it.
            if name == names.called(&real)[..] || !is_ours(&link, &name) {
                continue;
            }
            let is_a_directory = self.entry(&real).is_ok_and(|meta| meta.is_directory());
            names.add(&real, name, is_a_directory);
        }
        if let Ok(mut known) = self.links.lock() {
            *known = Some(Arc::new(names));
        }
    }

    fn known_names(&self) -> Option<Known> {
        self.links.lock().ok()?.clone()
    }

    /// The name by which the lists of the rules know something that is on the
    /// disk: `/home/a` for `/var/home/a`, where `/home` leads to `/var/home`.
    pub fn called<'p>(&self, real: &'p [u8]) -> Cow<'p, [u8]> {
        match self.known_names() {
            Some(names) => names.called(real),
            None => Cow::Borrowed(real),
        }
    }

    /// In which of these places something on the disk is. A list means what it
    /// names, also where that is a link to a place with a name of its own.
    pub fn place_of<'l>(&self, real: &[u8], places: &[&'l str]) -> Option<&'l str> {
        let Some(names) = self.known_names() else {
            let mut all = places.iter().copied();
            return all.find(|place| within(real, place.as_bytes()));
        };
        let called = names.called(real);
        let mut all = places.iter().copied();
        let found = all.find(|place| within(&called, place.as_bytes()));
        found.or_else(|| {
            let also = names.on_the_way(real).flat_map(|(_, led)| &led.also);
            let mut also = also.map(|name| {
                let mut all = places.iter().copied();
                all.find(|place| place.as_bytes() == &name[..])
            });
            also.find_map(|place| place)
        })
    }

    /// What lies elsewhere and goes by a name in this directory, by where it is:
    /// whoever goes through all that is in it does not come there.
    pub fn led_to_from(&self, directory: &[u8]) -> Vec<Vec<u8>> {
        let names = self.known_names().unwrap_or_default();
        let all = names.by.iter().filter(|(_, led)| {
            let name = led.called.as_deref();
            name.is_some_and(|name| name != directory && within(name, directory))
        });
        let mut all: Vec<Vec<u8>> = all.map(|(real, _)| real.clone()).collect();
        all.sort_unstable();
        all
    }

    /// Whether something on the disk is in one of the places of a list.
    pub fn is_in(&self, real: &[u8], places: &[&str]) -> bool {
        self.place_of(real, places).is_some()
    }
}
