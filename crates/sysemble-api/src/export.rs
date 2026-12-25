//! Deterministic JSON export of the complete interface definition.
//!
//! `cargo run -p sysemble-api --bin export-api` writes `spec/api/v1.json`.
//! The document contains no timestamps and no machine-specific paths, so two
//! consecutive exports are byte-identical; a test compares the file in the
//! repository with a fresh export (contract K1, K4).

use serde_json::{json, Map, Value};

use crate::envelope::{ErrorFrame, EventFrame, Request, ResultFrame};
use crate::error::ErrorCode;
use crate::registry::{schema_of, METHODS};
use crate::{PROTOCOL_VERSION, VERSION};

/// The exported document as a [`serde_json::Value`]. Object keys are sorted
/// because `serde_json::Map` is a `BTreeMap` (the `preserve_order` feature is
/// not enabled).
pub fn document() -> Value {
    let mut methods = Map::new();
    for spec in METHODS {
        let mut method = Map::new();
        method.insert(
            "cli".to_string(),
            spec.cli.map(Value::from).unwrap_or(Value::Null),
        );
        method.insert(
            "cli_args".to_string(),
            serde_json::to_value(spec.cli_args).expect("cli args serialize"),
        );
        method.insert(
            "description".to_string(),
            Value::String(spec.description.to_string()),
        );
        method.insert(
            "errors".to_string(),
            Value::Array(
                spec.possible_errors()
                    .iter()
                    .map(|code| Value::String(code.as_str().to_string()))
                    .collect(),
            ),
        );
        method.insert("long_running".to_string(), Value::Bool(spec.long_running));
        method.insert("params".to_string(), (spec.params_schema)());
        method.insert("read_only".to_string(), Value::Bool(spec.read_only));
        method.insert("requires_user".to_string(), Value::Bool(spec.requires_user));
        method.insert("result".to_string(), (spec.result_schema)());
        method.insert("streaming".to_string(), Value::Bool(spec.streaming));
        method.insert(
            "target_param".to_string(),
            spec.target_param.map(Value::from).unwrap_or(Value::Null),
        );
        method.insert(
            "summary".to_string(),
            Value::String(spec.summary.to_string()),
        );
        methods.insert(spec.name.to_string(), Value::Object(method));
    }

    let mut error_codes = Map::new();
    for code in ErrorCode::ALL {
        error_codes.insert(
            code.as_str().to_string(),
            json!({
                "description": code.description(),
                "exit_code": code.exit_code(),
                "retryable": code.retryable(),
            }),
        );
    }

    json!({
        "api_version": "v1",
        "app_version": VERSION,
        "protocol_version": PROTOCOL_VERSION,
        "envelope": {
            "event": schema_of::<EventFrame>(),
            "error": schema_of::<ErrorFrame>(),
            "request": schema_of::<Request>(),
            "result": schema_of::<ResultFrame>(),
        },
        "error_codes": error_codes,
        "methods": methods,
    })
}

/// The exported document as pretty JSON with a trailing newline.
pub fn render() -> String {
    let mut text = serde_json::to_string_pretty(&document()).expect("export serializes");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_is_deterministic() {
        assert_eq!(render(), render());
    }

    #[test]
    fn export_contains_every_method_and_error_code() {
        let document = document();
        let methods = document["methods"].as_object().unwrap();
        assert_eq!(methods.len(), METHODS.len());
        for spec in METHODS {
            let method = &methods[spec.name];
            assert!(!method.is_null(), "{} missing from export", spec.name);
            assert_eq!(method["params"]["type"], "object");
            assert_eq!(method["result"]["type"], "object");
            assert!(method["read_only"].is_boolean());
            assert!(method["cli_args"].is_array());
        }
        let errors = document["error_codes"].as_object().unwrap();
        assert_eq!(errors.len(), ErrorCode::ALL.len());
        for code in ErrorCode::ALL {
            assert!(errors.contains_key(code.as_str()));
        }
        assert_eq!(document["protocol_version"], PROTOCOL_VERSION);
        assert_eq!(document["protocol_version"], 11);
        assert_eq!(document["app_version"], VERSION);
    }
}
