//! Formatting shared by the commands.
//!
//! Everything here is pure: the functions return strings and never touch the
//! process streams, so the output formats can be unit-tested.

use sysemble_core::{Diagnostic, Plan, SpecError};
use sysemble_runtime::audit::declaration::{self, Wrong};

/// Human-readable diagnostic line: `error[code] /path: message`.
pub fn diagnostic_line(diagnostic: &Diagnostic) -> String {
    format!(
        "{}[{}] {}: {}",
        diagnostic.severity.as_str(),
        diagnostic.code,
        diagnostic.path,
        diagnostic.message
    )
}

/// One-line summary printed to stderr after a successful plan.
pub fn plan_summary(plan: &Plan) -> String {
    format!(
        "plan: {} packages, {} MB",
        plan.packages.len(),
        plan.estimates.image_mb
    )
}

/// Pretty JSON array of diagnostics, as emitted by `validate --json`.
pub fn diagnostics_json(diagnostics: &[Diagnostic]) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(diagnostics)
}

/// Pretty JSON plan document, as emitted by `plan`.
pub fn plan_json(plan: &Plan) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(plan)
}

/// Wrap a document-level load failure as a diagnostic.
///
/// [`sysemble_core`] returns [`SpecError`] rather than a [`Diagnostic`] when a
/// spec cannot be read or parsed, because there is no spec document to point
/// into. The CLI wraps it so `validate --json` always emits the same array
/// shape. `spec.read` and `spec.parse` are CLI-level codes; they are not part
/// of the core's stable validation code set.
pub fn spec_error_diagnostic(error: &SpecError) -> Diagnostic {
    let code = match error {
        SpecError::Read { .. } => "spec.read",
        SpecError::Parse { .. } => "spec.parse",
    };
    Diagnostic::error(code, "/", error.to_string())
}

/// What is wrong with the declaration of a system in `text`, each with its
/// place, in the shape of a build spec's diagnostics.
pub fn declaration_diagnostics(text: &str) -> Vec<Diagnostic> {
    if text.len() as u64 > declaration::MAX_BYTES {
        let most = declaration::MAX_BYTES;
        return vec![Diagnostic::error(
            "system.size",
            "/",
            format!("larger than a declaration may be ({most} bytes)"),
        )];
    }
    match declaration::read(text.as_bytes()) {
        Ok(_) => Vec::new(),
        Err(Wrong::Unparsable(why)) => vec![Diagnostic::error("system.parse", "/", why)],
        Err(Wrong::Fields(problems)) => problems
            .iter()
            .map(|problem| {
                let (field, message) = problem.split_once(": ").unwrap_or(("", problem));
                Diagnostic::error("system.invalid", pointer(field), message)
            })
            .collect(),
    }
}

/// `components[0].files` as `/components/0/files`.
fn pointer(field: &str) -> String {
    let steps: Vec<&str> = field
        .split(['.', '[', ']'])
        .filter(|step| !step.is_empty())
        .collect();
    format!("/{}", steps.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_wrong_with_a_declaration_is_told_by_its_place() {
        let good = "apiVersion: sysemble.dev/system/v1\nname: Fieldbox\n";
        assert!(declaration_diagnostics(good).is_empty());
        let wrong = format!(
            "{good}components: [{{name: a, version: \"1\", files: [bin]}}]\nports: [0]\naccept: [{{rule: none, because: x}}]\n"
        );
        let found: Vec<(String, String)> = declaration_diagnostics(&wrong)
            .into_iter()
            .map(|one| (one.code, one.path))
            .collect();
        let at = |path: &str| ("system.invalid".to_string(), path.to_string());
        assert_eq!(
            found,
            [
                at("/ports"),
                at("/components/0/files"),
                at("/accept/0/rule")
            ]
        );
        for (text, code) in [
            (format!("{good}prots: [1]\n"), "system.parse"),
            (
                format!("{good}# {}\n", "x".repeat(4 * 1024 * 1024)),
                "system.size",
            ),
        ] {
            let found = declaration_diagnostics(&text);
            assert_eq!((found.len(), found[0].code.as_str()), (1, code));
            assert_eq!(found[0].path, "/");
        }
    }

    #[test]
    fn formats_diagnostics_one_per_line() {
        let error = Diagnostic::error("spec.meta.name.invalid", "/meta/name", "bad name");
        assert_eq!(
            diagnostic_line(&error),
            "error[spec.meta.name.invalid] /meta/name: bad name"
        );

        let warning = Diagnostic::warning(
            "spec.target.base.release.missing",
            "/target/base/release",
            "no release",
        );
        assert_eq!(
            diagnostic_line(&warning),
            "warning[spec.target.base.release.missing] /target/base/release: no release"
        );
    }

    #[test]
    fn diagnostic_json_is_a_pretty_array() {
        let json = diagnostics_json(&[Diagnostic::error("x", "/x", "boom")])
            .expect("diagnostics must serialize");
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("must be valid JSON");
        assert!(parsed.is_array());
        assert_eq!(parsed[0]["severity"], "error");
        assert_eq!(parsed[0]["code"], "x");
        assert!(json.contains('\n'), "expected pretty output, got {json}");
    }

    #[test]
    fn wraps_spec_errors_as_diagnostics() {
        let error = SpecError::Read {
            path: std::path::PathBuf::from("missing.yaml"),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "missing"),
        };
        let diagnostic = spec_error_diagnostic(&error);
        assert_eq!(diagnostic.code, "spec.read");
        assert_eq!(diagnostic.path, "/");
        assert!(diagnostic.message.contains("missing.yaml"));
    }
}
