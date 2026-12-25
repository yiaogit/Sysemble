//! The inventory as CycloneDX 1.5 JSON.
//!
//! The same packages give the same bytes: the fields are written in the
//! order of the structures below, the packages are sorted, no time is in it,
//! and the serial number is made of the content.

use serde::Serialize;
use sysemble_api::SBOM_STATEMENT;
use sysemble_verify::sha256_hex;

use super::parse::{OsRelease, Package};

const OS_REF: &str = "operating-system";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Document<'a> {
    bom_format: &'static str,
    spec_version: &'static str,
    serial_number: String,
    version: u32,
    metadata: Metadata,
    components: &'a [Component],
    compositions: [Composition; 1],
}

#[derive(Serialize)]
struct Metadata {
    tools: Tools,
    component: OperatingSystem,
    properties: [Property; 1],
}

#[derive(Serialize)]
struct Tools {
    components: [Tool; 1],
}

#[derive(Serialize)]
struct Tool {
    #[serde(rename = "type")]
    kind: &'static str,
    name: &'static str,
}

#[derive(Serialize)]
struct Property {
    name: &'static str,
    value: &'static str,
}

#[derive(Serialize)]
struct OperatingSystem {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(rename = "bom-ref")]
    reference: &'static str,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
}

#[derive(Serialize)]
struct Component {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(rename = "bom-ref")]
    reference: String,
    name: String,
    version: String,
    purl: String,
}

/// Says in the format's own words that there may be more than is listed.
#[derive(Serialize)]
struct Composition {
    aggregate: &'static str,
    assemblies: [&'static str; 1],
}

/// Percent-encoding as package URLs have it: the colon stays.
fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' | b'~' | b':' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The package URL. Without an os-release there is no distribution to name.
pub fn purl(distro: Option<&str>, package: &Package) -> String {
    // Of these four only the names of rpms are told apart by their case.
    let name = if package.kind == "rpm" {
        package.name.clone()
    } else {
        package.name.to_lowercase()
    };
    let version = match &package.epoch {
        Some(epoch) => package
            .version
            .strip_prefix(&format!("{epoch}:"))
            .unwrap_or(&package.version),
        None => &package.version,
    };
    let mut url = format!("pkg:{}/", package.kind);
    if let Some(distro) = distro {
        url.push_str(&encoded(&distro.to_lowercase()));
        url.push('/');
    }
    url.push_str(&format!("{}@{}", encoded(&name), encoded(version)));
    let mut mark = '?';
    for (key, value) in [("arch", &package.arch), ("epoch", &package.epoch)] {
        if let Some(value) = value {
            url.push_str(&format!("{mark}{key}={}", encoded(value)));
            mark = '&';
        }
    }
    url
}

/// The inventory of `packages`, in any order, and how many components it
/// has: a package that was listed twice is one.
pub fn document(os: Option<&OsRelease>, packages: &[Package]) -> (Vec<u8>, u32) {
    let distro = os.and_then(|os| os.id.as_deref());
    let mut components: Vec<Component> = packages
        .iter()
        .map(|package| {
            let purl = purl(distro, package);
            Component {
                kind: "library",
                reference: purl.clone(),
                name: package.name.clone(),
                version: package.version.clone(),
                purl,
            }
        })
        .collect();
    components.sort_by(|one, other| one.purl.cmp(&other.purl));
    components.dedup_by(|one, other| one.purl == other.purl);
    let write = |serial_number: String| {
        let document = Document {
            bom_format: "CycloneDX",
            spec_version: "1.5",
            serial_number,
            version: 1,
            metadata: Metadata {
                tools: Tools {
                    components: [Tool {
                        kind: "application",
                        name: "sysemble",
                    }],
                },
                component: OperatingSystem {
                    kind: "operating-system",
                    reference: OS_REF,
                    name: distro.unwrap_or("linux").to_string(),
                    version: os.and_then(|os| os.version_id.clone()),
                    description: os.and_then(|os| os.pretty_name.clone()),
                },
                properties: [Property {
                    name: "sysemble:statement",
                    value: SBOM_STATEMENT,
                }],
            },
            components: &components,
            compositions: [Composition {
                aggregate: "incomplete",
                assemblies: [OS_REF],
            }],
        };
        // Strings and one number: there is nothing that cannot be written.
        let mut text = serde_json::to_vec_pretty(&document).unwrap_or_default();
        text.push(b'\n');
        text
    };
    let content = sha256_hex(&write(String::new()));
    (write(serial(&content)), components.len() as u32)
}

/// A UUID (version 8, made by a rule of one's own) from a digest.
fn serial(digest: &str) -> String {
    format!(
        "urn:uuid:{}-{}-8{}-8{}-{}",
        &digest[..8],
        &digest[8..12],
        &digest[12..15],
        &digest[15..18],
        &digest[18..30]
    )
}
