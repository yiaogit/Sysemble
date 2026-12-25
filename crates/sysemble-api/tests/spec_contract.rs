//! Contract-file acceptance tests (items 15, 16 and 18).

use std::path::PathBuf;

use sysemble_api::{guide, ErrorCode, METHODS};

fn spec_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../spec/api/v1.json")
}

/// Acceptance 15: two exports are byte-identical, and the file checked into
/// the repository is exactly what the current code exports.
#[test]
fn acceptance_15_export_is_deterministic_and_matches_spec_file() {
    let first = sysemble_api::export::render();
    let second = sysemble_api::export::render();
    assert_eq!(first, second, "two exports must be byte-identical");

    let path = spec_path();
    let checked_in = std::fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "cannot read {}: {error}; run `cargo run -p sysemble-api --bin export-api`",
            path.display()
        )
    });
    assert_eq!(
        checked_in,
        first,
        "{} is stale; run `cargo run -p sysemble-api --bin export-api`",
        path.display()
    );
}

/// Acceptance 16: the guide has the contract's first and last lines and one
/// section for every method that exposes a command-line path.
#[test]
fn acceptance_16_guide_markers_and_cli_methods() {
    let text = guide::render(sysemble_api::Lang::Zh);
    assert_eq!(
        text.lines().next(),
        Some(format!("sysemble skill v{}", sysemble_api::VERSION).as_str())
    );
    assert_eq!(text.lines().last(), Some("<!-- sysemble-skill-end -->"));
    assert!(text.contains("## 使用约定（占位）"));
    for spec in METHODS {
        if spec.cli.is_some() {
            assert!(
                text.contains(&format!("## `{}`", spec.name)),
                "{} is missing from the guide",
                spec.name
            );
        }
    }
}

/// Acceptance 18: the error-code table is checked row by row against design
/// 0005 §4.5 plus the `SYSEMBLE_NOT_READY` row from contract K3.
#[test]
fn acceptance_18_error_code_table() {
    let expected: &[(&str, bool, u8)] = &[
        ("SYSEMBLE_INVALID_ARGUMENT", false, 64),
        ("SYSEMBLE_APP_NOT_RUNNING", true, 65),
        ("SYSEMBLE_USER_IN_CONTROL", false, 66),
        ("SYSEMBLE_APPROVAL_REQUIRED", false, 67),
        ("SYSEMBLE_APPROVAL_DENIED", false, 67),
        ("SYSEMBLE_NOT_FOUND", false, 68),
        ("SYSEMBLE_BUDGET_EXCEEDED", false, 69),
        ("SYSEMBLE_TIMEOUT", true, 70),
        ("SYSEMBLE_HOST_UNSUPPORTED", false, 71),
        ("SYSEMBLE_GUEST_UNREACHABLE", true, 72),
        ("SYSEMBLE_VERSION_MISMATCH", false, 73),
        ("SYSEMBLE_INTEGRITY", false, 74),
        ("SYSEMBLE_BUSY", true, 75),
        ("SYSEMBLE_PROTECTED", false, 76),
        ("SYSEMBLE_INTERNAL", false, 79),
        ("SYSEMBLE_NOT_READY", true, 65),
        ("SYSEMBLE_CANCELLED", false, 77),
        // M2 contract L5: the one code M2 adds. 78 was the free exit code.
        ("SYSEMBLE_TARGET_EXITED", false, 78),
    ];

    assert_eq!(ErrorCode::ALL.len(), expected.len());
    for (code, (name, retryable, exit_code)) in ErrorCode::ALL.iter().zip(expected) {
        assert_eq!(code.as_str(), *name, "code string");
        assert_eq!(code.retryable(), *retryable, "{name} retryable");
        assert_eq!(code.exit_code(), *exit_code, "{name} exit code");
        let serialized = serde_json::to_value(code).expect("serialize code");
        assert_eq!(serialized, serde_json::json!(name), "{name} wire form");
        let parsed: ErrorCode = serde_json::from_value(serialized).expect("parse code");
        assert_eq!(parsed, *code);
    }

    assert_eq!(
        sysemble_api::ErrorCode::SysembleNotReady.exit_code(),
        sysemble_api::ErrorCode::SysembleAppNotRunning.exit_code(),
        "K3 gives NOT_READY exit code 65"
    );
}

/// K14: only `[N]` may be an optional positional; every method has at most one.
#[test]
fn k14_at_most_one_optional_positional() {
    for spec in METHODS {
        let optional = spec
            .cli_args
            .iter()
            .filter(|arg| arg.option.is_none() && !arg.required)
            .count();
        assert!(
            optional <= 1,
            "{} has {optional} optional positionals",
            spec.name
        );
    }
    let diff = sysemble_api::find("env.diff").unwrap();
    assert!(diff.cli_args.iter().any(|arg| arg.option == Some("--from")));
    assert_eq!(
        diff.cli_args
            .iter()
            .filter(|arg| arg.option.is_none() && !arg.required)
            .count(),
        1
    );
}

/// K14: the params schema must not fill missing `env.up` resources with
/// defaults; the runtime owns those defaults.
#[test]
fn k14_env_up_schema_has_no_resource_defaults() {
    let schema = (sysemble_api::find("env.up").unwrap().params_schema)();
    let properties = &schema["properties"];
    for field in ["cpus", "memory_mb", "repo_mode", "network"] {
        assert!(
            properties[field].get("default").is_none(),
            "env.up.{field} must not carry a schema default: {properties}"
        );
    }
}

/// MV contract, acceptance 12: the exported description has the two window
/// methods and the fields the status results gained.
#[test]
fn the_exported_description_has_the_window_methods_and_status_fields() {
    let document: serde_json::Value =
        serde_json::from_str(&sysemble_api::export::render()).expect("the export is JSON");
    for method in ["env.window", "target.window"] {
        let entry = &document["methods"][method];
        assert!(entry.is_object(), "{method} is not in the export");
        assert_eq!(entry["requires_user"], true, "{method}");
        assert_eq!(entry["read_only"], false, "{method}");
    }
    let fields = |method: &str, pointer: &str| -> Vec<String> {
        let schema = (sysemble_api::find(method).expect(method).result_schema)();
        let mut names: Vec<String> = schema
            .pointer(pointer)
            .and_then(serde_json::Value::as_object)
            .unwrap_or_else(|| panic!("{method} has nothing at {pointer}: {schema}"))
            .keys()
            .cloned()
            .collect();
        names.sort();
        names
    };
    assert_eq!(
        fields("env.status", "/properties/display/properties"),
        [
            "current_height",
            "current_width",
            "fullscreen",
            "height",
            "resizes",
            "width",
            "window_as_of",
            "window_known",
            "window_open"
        ]
    );
    assert_eq!(
        fields("target.status", "/properties/window/properties"),
        [
            "as_of",
            "current_height",
            "current_width",
            "fullscreen",
            "known",
            "open",
            "resizes"
        ]
    );
    assert_eq!(
        fields("env.window", "/properties"),
        [
            "fullscreen",
            "height",
            "open",
            "resizes",
            "warnings",
            "width"
        ]
    );
}
