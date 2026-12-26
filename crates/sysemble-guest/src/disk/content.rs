//! Which rules of others are for this system: the file by its os-release,
//! the profile in it by what was asked for.
//!
//! The files are those of the SCAP Security Guide, each written for certain
//! systems. For any other system there are none: OpenSCAP then does not run,
//! and the report says so.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use super::fstab::inside;

/// Used when none is asked for, the first a file has: the first level of the
/// CIS benchmark for servers under its two names, else the basic one.
const USUAL: [&str; 3] = ["cis_level1_server", "cis_server_l1", "standard"];

/// What engine/vm/reader/add-openscap.sh has put into the image.
#[derive(Debug, Deserialize)]
pub struct Index {
    pub version: String,
    pub files: Vec<Content>,
}

#[derive(Debug, Deserialize)]
pub struct Content {
    pub name: String,
    pub sha256: String,
    #[serde(rename = "for")]
    pub systems: Vec<System>,
    /// The end of each profile's identifier, and its title.
    pub profiles: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct System {
    pub id: String,
    /// `VERSION_ID`, or what is before its first dot; `null` for any.
    pub version_id: Option<String>,
}

/// What a system says it is.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Release {
    pub id: String,
    pub version_id: String,
}

impl Release {
    pub fn of(root: &Path) -> Release {
        ["/etc/os-release", "/usr/lib/os-release"]
            .iter()
            .filter_map(|path| inside(root, path))
            .find_map(|path| std::fs::read(path).ok())
            .map(|bytes| Release::parse(&String::from_utf8_lossy(&bytes)))
            .unwrap_or_default()
    }

    fn parse(text: &str) -> Release {
        let field = |name: &str| {
            text.lines()
                .filter_map(|line| line.trim().split_once('='))
                .filter(|(key, _)| *key == name)
                .map(|(_, value)| value.trim_matches(['"', '\'']).to_string())
                .next_back()
                .unwrap_or_default()
        };
        Release {
            id: field("ID"),
            version_id: field("VERSION_ID"),
        }
    }

    fn name(&self) -> String {
        match (self.id.as_str(), self.version_id.as_str()) {
            ("", _) => "a system without an os-release".to_string(),
            (id, "") => id.to_string(),
            (id, version) => format!("{id} {version}"),
        }
    }
}

impl System {
    fn is(&self, release: &Release) -> bool {
        let version = &release.version_id;
        self.id == release.id
            && self
                .version_id
                .as_ref()
                .is_none_or(|own| own == version || version.split('.').next() == Some(own.as_str()))
    }
}

impl Index {
    /// The file for `release` and the profile in it, or why there is none.
    pub fn choose(
        &self,
        release: &Release,
        asked: Option<&str>,
    ) -> Result<(&Content, &str), String> {
        let content = self
            .files
            .iter()
            .find(|content| content.systems.iter().any(|system| system.is(release)))
            .ok_or_else(|| {
                format!(
                    "its rules are not written for {}; this image has them for {}",
                    release.name(),
                    self.systems()
                )
            })?;
        let mut names = content.profiles.keys().map(String::as_str);
        let found = match asked {
            Some(asked) => names.find(|name| *name == asked),
            None => USUAL
                .iter()
                .copied()
                .find(|usual| content.profiles.contains_key(*usual)),
        };
        let have = || {
            let names: Vec<&str> = content.profiles.keys().map(String::as_str).collect();
            names.join(", ")
        };
        match (found, asked) {
            (Some(profile), _) => Ok((content, profile)),
            (None, Some(asked)) => Err(format!(
                "{} has no profile `{asked}`; it has {}",
                content.name,
                have()
            )),
            (None, None) => Err(format!(
                "{} has none of the usual profiles; name one of {}",
                content.name,
                have()
            )),
        }
    }

    fn systems(&self) -> String {
        let names: Vec<String> = self
            .files
            .iter()
            .flat_map(|content| &content.systems)
            .map(|system| match &system.version_id {
                Some(version) => format!("{} {version}", system.id),
                None => system.id.clone(),
            })
            .collect();
        names.join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> Index {
        serde_json::from_str(
            r#"{"name": "scap-security-guide", "version": "0.1.83", "files": [
              {"name": "ssg-ubuntu2404-ds.xml", "sha256": "aa",
               "for": [{"id": "ubuntu", "version_id": "24.04"}],
               "profiles": {"cis_level1_server": "CIS 1", "stig": "STIG"}},
              {"name": "ssg-rhel9-ds.xml", "sha256": "bb",
               "for": [{"id": "rhel", "version_id": "9"}],
               "profiles": {"cis": "CIS 2", "cis_server_l1": "CIS 1", "ospp": "OSPP"}},
              {"name": "ssg-fedora-ds.xml", "sha256": "cc",
               "for": [{"id": "fedora", "version_id": null}],
               "profiles": {"standard": "Standard", "ospp": "OSPP"}},
              {"name": "ssg-opensuse16-ds.xml", "sha256": "dd",
               "for": [{"id": "opensuse-leap", "version_id": "16"}],
               "profiles": {"stig": "STIG"}}
            ]}"#,
        )
        .unwrap()
    }

    fn choose(release: &str, asked: Option<&str>) -> Result<(String, String), String> {
        index()
            .choose(&Release::parse(release), asked)
            .map(|(content, profile)| (content.name.clone(), profile.to_string()))
    }

    #[test]
    fn the_file_is_the_one_for_the_system_and_the_profile_the_usual_one() {
        for (release, name, profile) in [
            (
                "ID=ubuntu\nVERSION_ID=\"24.04\"",
                "ssg-ubuntu2404-ds.xml",
                "cis_level1_server",
            ),
            (
                "VERSION_ID='9.6'\nID=\"rhel\"",
                "ssg-rhel9-ds.xml",
                "cis_server_l1",
            ),
            ("ID=fedora\nVERSION_ID=43", "ssg-fedora-ds.xml", "standard"),
        ] {
            let chosen = choose(release, None).unwrap();
            assert_eq!(chosen, (name.to_string(), profile.to_string()));
        }
        let asked = choose("ID=rhel\nVERSION_ID=9", Some("ospp")).unwrap();
        assert_eq!(asked.1, "ospp");
    }

    #[test]
    fn where_there_is_none_the_reason_names_what_there_is() {
        for (release, asked, said) in [
            ("ID=fieldbox\nVERSION_ID=0.3", None, "not written for fieldbox 0.3; this image has them for ubuntu 24.04, rhel 9, fedora, opensuse-leap 16"),
            ("ID=ubuntu\nVERSION_ID=24.10", None, "not written for ubuntu 24.10"),
            // Another system's derivative is not that system.
            ("ID=mint\nID_LIKE=ubuntu\nVERSION_ID=24.04", None, "not written for mint 24.04"),
            ("", None, "not written for a system without an os-release"),
            ("ID=ubuntu\nVERSION_ID=24.04", Some("cis"), "no profile `cis`; it has cis_level1_server, stig"),
            ("ID=opensuse-leap\nVERSION_ID=16.0", None, "none of the usual profiles; name one of stig"),
        ] {
            let why = choose(release, asked).unwrap_err();
            assert!(why.contains(said), "{release}: {why}");
        }
    }
}
