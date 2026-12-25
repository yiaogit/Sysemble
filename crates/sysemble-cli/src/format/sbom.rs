//! `evidence sbom-diff`: two software inventories compared.

use serde_json::Value;

use super::{check_clean, fallback, number, table, text};

fn rows<'a>(data: &'a Value, field: &str) -> Vec<&'a Value> {
    data.get(field)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect()
}

pub(super) fn difference(data: &Value) -> Vec<String> {
    let (Some(base), Some(head)) = (data.get("base"), data.get("head")) else {
        return fallback(data);
    };
    let clean = |value: &Value, field: &str| check_clean(&text(value, field));
    let mut lines: Vec<String> = [("base", base), ("head", head)]
        .iter()
        .map(|(name, side)| {
            format!(
                "{name}: {} {} ({} packages)",
                clean(side, "evidence"),
                clean(side, "os"),
                number(side, "components")
            )
        })
        .collect();
    let (added, removed, changed) = (
        rows(data, "added"),
        rows(data, "removed"),
        rows(data, "changed"),
    );
    lines.push(format!(
        "{} added, {} removed, {} changed, {} the same",
        added.len(),
        removed.len(),
        changed.len(),
        number(data, "same")
    ));
    let mut cells: Vec<Vec<String>> = Vec::new();
    let row =
        |mark: &str, name: String, from: String, to: String| vec![mark.to_string(), name, from, to];
    for one in changed {
        let name = match one.get("arch").and_then(Value::as_str) {
            Some(arch) => check_clean(&format!("{} ({arch})", text(one, "name"))),
            None => clean(one, "name"),
        };
        cells.push(row("changed", name, clean(one, "from"), clean(one, "to")));
    }
    for one in removed {
        cells.push(row(
            "removed",
            clean(one, "name"),
            clean(one, "version"),
            "-".to_string(),
        ));
    }
    for one in added {
        cells.push(row(
            "added",
            clean(one, "name"),
            "-".to_string(),
            clean(one, "version"),
        ));
    }
    if !cells.is_empty() {
        lines.extend(table(&["", "PACKAGE", "BASE", "HEAD"], cells));
    }
    lines.push(clean(data, "statement"));
    lines
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn what_is_apart_is_shown_and_what_an_inventory_is() {
        let side = |id: &str, count: u32| {
            json!({"evidence": id, "file": "sbom.cdx.json", "sha256": "0",
                "components": count, "os": "Debian GNU/Linux 12 (bookworm)"})
        };
        let mut data = json!({
            "base": side("e1", 3), "head": side("e2", 3),
            "added": [{"name": "nftables", "version": "1.0.6-2", "purl": "p"}],
            "removed": [{"name": "telnetd\u{1b}[31m", "version": "0.17", "purl": "p"}],
            "changed": [{"name": "openssl", "from": "3.0.11-1", "to": "3.0.15-1", "arch": "arm64"}],
            "same": 1, "statement": "What this is.",
        });
        let lines = super::super::method_lines("evidence.sbom_diff", &data);
        assert_eq!(
            lines[0],
            "base: e1 Debian GNU/Linux 12 (bookworm) (3 packages)"
        );
        assert_eq!(lines[2], "1 added, 1 removed, 1 changed, 1 the same");
        let text = lines.join("\n");
        assert!(text.contains("openssl (arm64)") && text.contains("3.0.15-1"));
        assert!(!text.contains('\u{1b}'), "{text:?}");
        assert_eq!(lines.last().unwrap(), "What this is.");
        assert_eq!(lines.len(), 8);

        for field in ["added", "removed", "changed"] {
            data[field] = json!([]);
        }
        assert_eq!(
            super::super::method_lines("evidence.sbom_diff", &data).len(),
            4
        );
    }
}
