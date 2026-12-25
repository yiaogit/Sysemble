//! What each package manager lists, line by line. A line that is not as it
//! should be ends the reading: a package is never left out silently.

/// One installed package.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Package {
    /// The type of the package URL: `deb`, `rpm`, `alpm`, `apk`.
    pub kind: &'static str,
    pub name: String,
    /// As the package manager compares it, the epoch included.
    pub version: String,
    /// Of an rpm, where the package URL has it apart from the version.
    pub epoch: Option<String>,
    pub arch: Option<String>,
}

/// The packages of one manager.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub packages: Vec<Package>,
    /// Entries that are not installed software.
    pub left_out: u32,
}

fn text(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8".to_string())
}

fn odd(number: usize, line: &str) -> String {
    let shown: String = line.chars().take(120).collect();
    format!("line {} is not understood: {shown:?}", number + 1)
}

/// Whether every one of `fields` is something: no blank, no control
/// character inside.
fn plain(fields: &[&str]) -> bool {
    fields.iter().all(|field| {
        !field.is_empty() && !field.chars().any(|c| c.is_whitespace() || c.is_control())
    })
}

/// `name TAB version TAB architecture TAB want ok state`.
pub fn dpkg(bytes: &[u8]) -> Result<Found, String> {
    let mut found = Found::default();
    for (number, line) in text(bytes)?.lines().enumerate() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [name, version, arch, status] = fields[..] else {
            return Err(odd(number, line));
        };
        let state = match status.split(' ').collect::<Vec<_>>()[..] {
            [_want, _error, state] => state,
            _ => return Err(odd(number, line)),
        };
        // Removed, with its configuration files left; or only known by name.
        // Everything else has files here, set up or not.
        if matches!(state, "config-files" | "not-installed") {
            found.left_out += 1;
            continue;
        }
        if !plain(&[name, version, arch, state]) {
            return Err(odd(number, line));
        }
        found.packages.push(Package {
            kind: "deb",
            name: name.to_string(),
            version: version.to_string(),
            epoch: None,
            arch: Some(arch.to_string()),
        });
    }
    Ok(found)
}

/// `name TAB epoch TAB version-release TAB architecture`; what is not there
/// is `(none)`.
pub fn rpm(bytes: &[u8]) -> Result<Found, String> {
    let mut found = Found::default();
    for (number, line) in text(bytes)?.lines().enumerate() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [name, epoch, version, arch] = fields[..] else {
            return Err(odd(number, line));
        };
        if !plain(&[name, epoch, version, arch]) {
            return Err(odd(number, line));
        }
        // A key that signatures are checked with, kept in the same database.
        if name == "gpg-pubkey" {
            found.left_out += 1;
            continue;
        }
        let there = |field: &str| (field != "(none)").then(|| field.to_string());
        let epoch = there(epoch).filter(|epoch| epoch != "0");
        if epoch
            .as_ref()
            .is_some_and(|epoch| !epoch.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return Err(odd(number, line));
        }
        found.packages.push(Package {
            kind: "rpm",
            name: name.to_string(),
            version: match &epoch {
                Some(epoch) => format!("{epoch}:{version}"),
                None => version.to_string(),
            },
            epoch,
            arch: there(arch),
        });
    }
    Ok(found)
}

/// `name version`. The architecture is not told.
pub fn pacman(bytes: &[u8]) -> Result<Found, String> {
    let mut found = Found::default();
    for (number, line) in text(bytes)?.lines().enumerate() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [name, version] = fields[..] else {
            return Err(odd(number, line));
        };
        if !plain(&[name, version]) {
            return Err(odd(number, line));
        }
        found.packages.push(Package {
            kind: "alpm",
            name: name.to_string(),
            version: version.to_string(),
            epoch: None,
            arch: None,
        });
    }
    Ok(found)
}

/// The `P:`, `V:` and `A:` lines of the installed database, a blank line
/// between two packages.
pub fn apk(bytes: &[u8]) -> Result<Found, String> {
    let mut found = Found::default();
    let mut entry: [Option<&str>; 3] = [None; 3];
    let text = text(bytes)?;
    // One blank line more than there is: the last package ends too.
    for (number, line) in text.lines().chain([""]).enumerate() {
        if line.is_empty() {
            match entry {
                [None, None, None] => {}
                [Some(name), Some(version), arch] if plain(&[name, version]) => {
                    found.packages.push(Package {
                        kind: "apk",
                        name: name.to_string(),
                        version: version.to_string(),
                        epoch: None,
                        arch: arch.filter(|arch| !arch.is_empty()).map(str::to_string),
                    });
                }
                _ => {
                    return Err(format!(
                        "the package before line {} has no name or no version",
                        number + 1
                    ))
                }
            }
            entry = [None; 3];
            continue;
        }
        let (at, value) = match line.split_once(':') {
            Some(("P", value)) => (0, value),
            Some(("V", value)) => (1, value),
            Some(("A", value)) => (2, value),
            _ => return Err(odd(number, line)),
        };
        if entry[at].replace(value).is_some() {
            return Err(odd(number, line));
        }
    }
    Ok(found)
}

/// What a system says of itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OsRelease {
    pub id: Option<String>,
    pub version_id: Option<String>,
    pub pretty_name: Option<String>,
}

impl OsRelease {
    /// One name for a person.
    pub fn shown(&self) -> String {
        match (&self.pretty_name, &self.id, &self.version_id) {
            (Some(name), _, _) => name.clone(),
            (None, Some(id), Some(version)) => format!("{id} {version}"),
            (None, Some(id), None) => id.clone(),
            // What the format says it is without an `ID`.
            _ => "linux".to_string(),
        }
    }
}

/// os-release(5): shell assignments with, at most, one pair of quotes and
/// escapes. Lines that are not are passed over, as the format asks.
pub fn os_release(bytes: &[u8]) -> OsRelease {
    let text = String::from_utf8_lossy(bytes);
    let mut read = OsRelease::default();
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        let field = match key {
            "ID" => &mut read.id,
            "VERSION_ID" => &mut read.version_id,
            "PRETTY_NAME" => &mut read.pretty_name,
            _ => continue,
        };
        let value = unquoted(value);
        if !value.is_empty() {
            *field = Some(value);
        }
    }
    read
}

fn unquoted(value: &str) -> String {
    for quote in ["\"", "'"] {
        if let Some(inside) = value
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            if quote == "'" {
                return inside.to_string();
            }
            let mut out = String::new();
            let mut chars = inside.chars();
            while let Some(c) = chars.next() {
                out.push(match c {
                    '\\' => chars.next().unwrap_or('\\'),
                    c => c,
                });
            }
            return out;
        }
    }
    value.to_string()
}
