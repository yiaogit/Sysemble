//! Entry-skill content contract (M1-13 item 6).

use std::path::Path;

#[test]
fn the_entry_skill_has_the_required_header_and_instruction() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../skills/sysemble/SKILL.md");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    assert!(text.starts_with("---\n"), "missing YAML front matter");
    assert!(text.contains("name: sysemble"), "missing name");
    assert!(text.contains("description:"), "missing description");
    assert!(text.contains("metadata:"), "missing metadata");
    let version = format!("version: \"{}\"", env!("CARGO_PKG_VERSION"));
    assert!(text.contains(&version), "not the version of the app");
    assert!(text.contains("sysemble skill"), "missing the command");
    assert!(
        text.contains("<!-- sysemble-skill-end -->"),
        "the fallback must name the end marker"
    );
    assert!(
        text.contains("installed or upgraded")
            || text.contains("install") && text.contains("upgrade"),
        "missing the install/upgrade fallback"
    );
    assert!(
        text.to_lowercase().contains("consent"),
        "the fallback must ask for consent"
    );
}
