//! The software inventory of a running copy (design 0036): what its package
//! managers say is installed, as a CycloneDX file that is the same byte for
//! byte for the same packages, and the difference of two of them.
//!
//! * [`queries`] — the fixed, read-only questions. No check adds to them.
//! * [`parse`] — the answers of each package manager, and os-release.
//! * [`cyclonedx`] — the file.
//! * [`diff`] — two pieces of evidence compared.
//!
//! An answer that is not whole is no answer: nothing here makes an
//! inventory out of a part of one.

pub mod cyclonedx;
pub mod diff;
pub mod fake;
pub mod parse;
pub mod queries;

#[cfg(test)]
mod inventory_tests;

use std::time::Duration;

use sysemble_api::{SbomSource, SbomStep};
use sysemble_verify::sha256_hex;

use crate::check::bench::{Asked, Refusal};
use parse::Package;
use queries::{Place, Presence, MANAGERS, PAGES_MAX, PAGE_BYTES};

/// How long one query may take. The database of a large system read on an
/// emulated processor is slow.
pub const QUERY_LIMIT: Duration = Duration::from_secs(300);

/// Why there is no inventory.
#[derive(Debug)]
pub enum NotTaken {
    /// The way into the target failed.
    Refused(Refusal),
    /// The target was asked, and its answer makes no inventory.
    Unusable(String),
    /// Nobody wants it any more.
    Cancelled,
}

/// What the package managers answered.
#[derive(Debug)]
pub struct Taken {
    /// The CycloneDX file.
    pub document: Vec<u8>,
    /// How many components it has.
    pub components: u32,
    pub packages: Vec<Package>,
    /// The name the system gives itself.
    pub os: Option<String>,
    pub sources: Vec<SbomSource>,
    /// The raw answers, by a file name: for whoever checks the inventory.
    pub raw: Vec<(String, Vec<u8>)>,
}

/// Every command an inventory may need, for a machine that has to have them
/// beforehand (the checker).
pub fn commands() -> Vec<String> {
    let place = Place::default();
    std::iter::once(queries::survey(&place))
        .chain(
            MANAGERS
                .iter()
                .flat_map(|manager| (0..PAGES_MAX).map(move |page| (manager, page)))
                .map(|(manager, page)| queries::page(&place, manager, page)),
        )
        .collect()
}

/// Whether a check takes an inventory.
pub fn wanted_by(check: &sysemble_api::CheckDefinition) -> bool {
    check
        .steps
        .iter()
        .any(|step| matches!(step, sysemble_api::CheckStep::Sbom(_)))
}

fn unusable<T>(why: impl Into<String>) -> Result<T, NotTaken> {
    Err(NotTaken::Unusable(why.into()))
}

/// Ask the target. `ask` runs one command in it; `wanted` says whether
/// anybody still wants the answer.
pub fn take(
    ask: &dyn Fn(&str, Duration) -> Result<Asked, Refusal>,
    wanted: &dyn Fn() -> bool,
) -> Result<Taken, NotTaken> {
    take_at(&Place::default(), ask, wanted)
}

fn take_at(
    place: &Place,
    ask: &dyn Fn(&str, Duration) -> Result<Asked, Refusal>,
    wanted: &dyn Fn() -> bool,
) -> Result<Taken, NotTaken> {
    let answer = |command: String| {
        if !wanted() {
            return Err(NotTaken::Cancelled);
        }
        let asked = ask(&command, QUERY_LIMIT).map_err(NotTaken::Refused)?;
        if asked.stdout_dropped > 0 {
            return unusable("a query printed more than can be taken in one go");
        }
        queries::after_the_mark(&asked.stdout)
            .map(<[u8]>::to_vec)
            .map_err(|why| NotTaken::Unusable(format!("{why} (exit {})", asked.exit_code)))
    };
    let survey =
        queries::read_survey(&answer(queries::survey(place))?).map_err(NotTaken::Unusable)?;
    let os = survey.os_release.as_deref().map(parse::os_release);
    let mut raw = Vec::new();
    if let Some(text) = &survey.os_release {
        raw.push(("os-release".to_string(), text.clone()));
    }
    let mut packages: Vec<Package> = Vec::new();
    let mut sources = Vec::new();
    for manager in MANAGERS {
        let digest = match survey.presence.get(manager.name) {
            Some(Presence::There(digest)) => digest,
            Some(Presence::NoTool) => {
                return unusable(format!(
                    "there is a database of {0} and no {1} to read it with, so an inventory without it would not be whole",
                    manager.name, manager.tool
                ))
            }
            _ => continue,
        };
        let mut output = Vec::new();
        let mut whole = false;
        for page in 0..PAGES_MAX {
            let part = answer(queries::page(place, manager, page))?;
            let last = part.len() < PAGE_BYTES;
            output.extend(part);
            if last {
                whole = true;
                break;
            }
        }
        if !whole {
            return unusable(format!(
                "{} lists more than the {} bytes that are taken of it",
                manager.name,
                PAGES_MAX * PAGE_BYTES
            ));
        }
        if sha256_hex(&output) != *digest {
            return unusable(format!(
                "what {} lists changed while it was being read, or did not come whole",
                manager.name
            ));
        }
        let (listed, exit_code) = queries::before_the_exit(&output).map_err(NotTaken::Unusable)?;
        if exit_code != 0 {
            return unusable(format!("{} ended with exit {exit_code}", manager.query));
        }
        let found = (manager.parse)(listed)
            .map_err(|why| NotTaken::Unusable(format!("the answer of {}: {why}", manager.name)))?;
        sources.push(SbomSource {
            name: manager.name.to_string(),
            packages: found.packages.len() as u32,
            left_out: found.left_out,
            query: manager.query.to_string(),
            output_sha256: sha256_hex(listed),
        });
        raw.push((format!("{}.txt", manager.name), listed.to_vec()));
        packages.extend(found.packages);
    }
    if packages.is_empty() {
        let known: Vec<&str> = MANAGERS.iter().map(|manager| manager.name).collect();
        return unusable(if sources.is_empty() {
            format!(
                "no package manager that is known ({}) keeps a database in this system",
                known.join(", ")
            )
        } else {
            "the package manager lists no installed package".to_string()
        });
    }
    let (document, components) = cyclonedx::document(os.as_ref(), &packages);
    Ok(Taken {
        document,
        components,
        os: os.as_ref().map(parse::OsRelease::shown),
        packages,
        sources,
        raw,
    })
}

/// What of the step's `expect` does not hold, in one sentence each.
pub fn unmet(step: &SbomStep, packages: &[Package]) -> Vec<String> {
    let Some(expect) = &step.expect else {
        return Vec::new();
    };
    let versions = |name: &str| -> Vec<&str> {
        packages
            .iter()
            .filter(|package| package.name == name)
            .map(|package| package.version.as_str())
            .collect()
    };
    let there = expect.absent.iter().filter_map(|name| {
        let found = versions(name);
        (!found.is_empty()).then(|| format!("{name} is installed ({})", found.join(", ")))
    });
    let missing = expect
        .present
        .iter()
        .filter(|name| versions(name).is_empty())
        .map(|name| format!("{name} is not installed"));
    there.chain(missing).collect()
}
