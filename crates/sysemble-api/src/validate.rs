//! Lightweight request-parameter validation.
//!
//! The runtime validates a request's `params` before a handler sees it. We do
//! not ship a JSON Schema validator: the schemas in [`crate::registry`] are
//! generated from the same Rust types that deserialize the request, and serde
//! with `deny_unknown_fields` enforces the rest. The checks here exist to give
//! a precise error path (`/params/cpus: …`) and to enforce the two declared
//! string patterns, which serde does not check.
//!
//! Supported keywords: `type`, `properties`, `required`,
//! `additionalProperties`, `propertyNames`, `items`, `enum`, `minimum`,
//! `maximum`, `minItems`, and `pattern` for the three patterns defined in
//! this crate ([`ENV_NAME_PATTERN`], [`ENV_VAR_PATTERN`],
//! [`TARGET_CHECKPOINT_PATTERN`]). Anything else in a generated schema is
//! descriptive and ignored here.

use serde_json::Value;

use crate::error::{ApiError, ErrorBody, ErrorCode};
use crate::registry::MethodSpec;
use crate::{
    is_env_name, is_env_var_name, is_target_checkpoint_id, ENV_NAME_PATTERN, ENV_VAR_PATTERN,
    TARGET_CHECKPOINT_PATTERN,
};

/// Validate `params` against the registered method's parameter schema plus its
/// method-specific semantic checks. Returns human-readable problems with a
/// `/params/...` path, or an empty vector when the request is acceptable.
pub fn check_params(spec: &MethodSpec, params: &Value) -> Vec<String> {
    let schema = (spec.params_schema)();
    let mut problems = Vec::new();
    check_value(&schema, params, "/params", &mut problems);
    problems.extend((spec.params_semantic_check)(params));
    problems.sort();
    problems.dedup();
    problems
}

/// Convenience wrapper for callers that only need to know whether the request
/// is acceptable.
pub fn params_error(spec: &MethodSpec, params: &Value) -> Option<ErrorBody> {
    let problems = check_params(spec, params);
    if problems.is_empty() {
        None
    } else {
        Some(ApiError::new(ErrorCode::SysembleInvalidArgument, problems.join("; ")).into_body())
    }
}

fn check_value(schema: &Value, value: &Value, path: &str, problems: &mut Vec<String>) {
    if schema == &Value::Bool(true) || schema.as_object().is_some_and(|o| o.is_empty()) {
        return;
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array) {
        if !allowed.iter().any(|candidate| candidate == value) {
            problems.push(format!(
                "{path}: expected one of {}, found {}",
                allowed
                    .iter()
                    .map(Value::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
                compact(value)
            ));
            return;
        }
    }

    if value.is_null() {
        // Optional fields may be explicitly null; a required field's null is
        // rejected by the type check below.
        return;
    }

    let types = schema_types(schema);
    if !types.is_empty() && !types.iter().any(|kind| matches_type(kind, value)) {
        problems.push(format!(
            "{path}: expected {}, found {}",
            types.join(" | "),
            json_type(value)
        ));
        return;
    }

    if value.is_object() {
        check_object(schema, value, path, problems);
    } else if value.is_array() {
        check_array(schema, value, path, problems);
    } else if let Some(text) = value.as_str() {
        check_string(schema, text, path, problems);
    } else if let Some(number) = value.as_f64() {
        check_number(schema, number, path, problems);
    }
}

fn check_object(schema: &Value, value: &Value, path: &str, problems: &mut Vec<String>) {
    let Some(object) = value.as_object() else {
        return;
    };
    let properties = schema.get("properties").and_then(Value::as_object);
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    for name in &required {
        if !object.contains_key(*name) {
            problems.push(format!("{path}: missing required field `{name}`"));
        }
    }

    let additional = schema.get("additionalProperties");
    let property_names = schema.get("propertyNames");
    for (name, field_value) in object {
        let field_path = format!("{path}/{name}");
        if let Some(pattern) = property_names
            .and_then(|names| names.get("pattern"))
            .and_then(Value::as_str)
        {
            if let Some(matched) = pattern_matches(pattern, name) {
                if !matched {
                    problems.push(format!(
                        "{field_path}: key does not match pattern `{pattern}`"
                    ));
                }
            }
        }
        match properties.and_then(|properties| properties.get(name)) {
            Some(field_schema) => {
                if field_value.is_null() && !required.contains(&name.as_str()) {
                    continue;
                }
                check_value(field_schema, field_value, &field_path, problems);
            }
            None => match additional {
                Some(Value::Bool(false)) => {
                    problems.push(format!("{field_path}: unknown field"));
                }
                Some(Value::Object(_)) => {
                    check_value(additional.unwrap(), field_value, &field_path, problems);
                }
                _ => {}
            },
        }
    }
}

fn check_array(schema: &Value, value: &Value, path: &str, problems: &mut Vec<String>) {
    let Some(items) = value.as_array() else {
        return;
    };
    if let Some(minimum) = schema.get("minItems").and_then(Value::as_u64) {
        if (items.len() as u64) < minimum {
            problems.push(format!("{path}: expected at least {minimum} item(s)"));
        }
    }
    if let Some(maximum) = schema.get("maxItems").and_then(Value::as_u64) {
        if (items.len() as u64) > maximum {
            problems.push(format!("{path}: expected at most {maximum} item(s)"));
        }
    }
    if let Some(item_schema) = schema.get("items") {
        for (index, item) in items.iter().enumerate() {
            check_value(item_schema, item, &format!("{path}/{index}"), problems);
        }
    }
}

fn check_string(schema: &Value, text: &str, path: &str, problems: &mut Vec<String>) {
    if let Some(minimum) = schema.get("minLength").and_then(Value::as_u64) {
        if (text.chars().count() as u64) < minimum {
            problems.push(format!("{path}: expected at least {minimum} character(s)"));
        }
    }
    if let Some(maximum) = schema.get("maxLength").and_then(Value::as_u64) {
        if (text.chars().count() as u64) > maximum {
            problems.push(format!("{path}: expected at most {maximum} character(s)"));
        }
    }
    if let Some(pattern) = schema.get("pattern").and_then(Value::as_str) {
        if let Some(matched) = pattern_matches(pattern, text) {
            if !matched {
                problems.push(format!("{path}: does not match pattern `{pattern}`"));
            }
        }
    }
}

fn check_number(schema: &Value, number: f64, path: &str, problems: &mut Vec<String>) {
    if let Some(minimum) = schema.get("minimum").and_then(Value::as_f64) {
        if number < minimum {
            problems.push(format!("{path}: expected a value >= {minimum}"));
        }
    }
    if let Some(maximum) = schema.get("maximum").and_then(Value::as_f64) {
        if number > maximum {
            problems.push(format!("{path}: expected a value <= {maximum}"));
        }
    }
}

fn schema_types(schema: &Value) -> Vec<String> {
    match schema.get("type") {
        Some(Value::String(kind)) => vec![kind.clone()],
        Some(Value::Array(kinds)) => kinds
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn matches_type(kind: &str, value: &Value) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => true,
    }
}

fn json_type(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(number) if number.is_i64() || number.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn pattern_matches(pattern: &str, text: &str) -> Option<bool> {
    match pattern {
        ENV_NAME_PATTERN => Some(is_env_name(text)),
        ENV_VAR_PATTERN => Some(is_env_var_name(text)),
        TARGET_CHECKPOINT_PATTERN => Some(is_target_checkpoint_id(text)),
        _ => None,
    }
}

fn compact(value: &Value) -> String {
    let text = value.to_string();
    if text.chars().count() > 60 {
        format!("{}…", text.chars().take(60).collect::<String>())
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_checker_reports_paths_for_common_mistakes() {
        let up = crate::find("env.up").unwrap();
        for (params, expected) in [
            (
                serde_json::json!({"name": "dev", "cpus": "four"}),
                "/params/cpus",
            ),
            (serde_json::json!({"name": "Dev"}), "/params/name"),
            (
                serde_json::json!({"name": "dev", "colour": "red"}),
                "/params/colour",
            ),
            (
                serde_json::json!({"name": "dev", "cpus": 99}),
                "/params/cpus",
            ),
        ] {
            let problems = check_params(up, &params);
            assert!(
                problems.iter().any(|problem| problem.contains(expected)),
                "params {params} should report {expected}, got {problems:?}"
            );
        }

        let exec = crate::find("env.exec").unwrap();
        for (params, expected) in [
            (serde_json::json!({"env": "dev"}), "missing required field"),
            (
                serde_json::json!({"env": "dev", "argv": ["true"], "env_vars": {"1BAD": "x"}}),
                "/params/env_vars/1BAD",
            ),
        ] {
            let problems = check_params(exec, &params);
            assert!(
                problems.iter().any(|problem| problem.contains(expected)),
                "params {params} should report {expected}, got {problems:?}"
            );
        }
    }

    #[test]
    fn empty_params_are_valid_for_hello() {
        let spec = crate::find("hello").unwrap();
        assert!(check_params(spec, &serde_json::json!({})).is_empty());
    }
}
