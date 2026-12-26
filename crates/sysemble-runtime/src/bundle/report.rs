//! `report.html`: one file for a person who has never seen this software.
//! No script, nothing loaded from anywhere, black on white, and fit to be
//! printed.
//!
//! Everything that comes from a machine, a check file or an agent goes
//! through [`escape`]; the policy in the head forbids scripts and loading
//! on top of that.

use serde_json::Value;
use sysemble_api::{ReportLang, StepKind, StepRecord, Verdict};
use sysemble_verify as bundle;

use super::words::{wire, word};
use super::Facts;

const STYLE: &str = "\
:root{color-scheme:light}\
*{box-sizing:border-box}\
body{margin:0 auto;padding:3rem 1.5rem 4rem;max-width:46rem;background:#fff;color:#111;\
font:1rem/1.6 -apple-system,BlinkMacSystemFont,\"Segoe UI\",\"PingFang SC\",\"Noto Sans CJK SC\",sans-serif}\
h1{font-size:1.1rem;font-weight:600;margin:0}\
h2{font-size:1.1rem;font-weight:600;margin:2.5rem 0 .75rem;padding-top:.75rem;border-top:1px solid #111}\
h3{font-size:1rem;font-weight:600;margin:1.5rem 0 .5rem}\
p{margin:.5rem 0}\
.verdict{font-size:2.25rem;line-height:1.2;font-weight:600;margin:.75rem 0 .5rem}\
.quiet{color:#555}\
code,pre{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:.86em}\
code{overflow-wrap:anywhere;white-space:pre-wrap}\
pre{margin:.5rem 0;padding:.75rem;border:1px solid #bbb;white-space:pre-wrap;overflow-wrap:anywhere}\
table{border-collapse:collapse;width:100%}\
th,td{text-align:left;vertical-align:top;padding:.45rem .75rem .45rem 0;border-bottom:1px solid #ddd}\
th{font-weight:600}\
dl{display:grid;grid-template-columns:minmax(8rem,12rem) 1fr;gap:.35rem 1rem;margin:.5rem 0}\
dt{color:#555}dd{margin:0;min-width:0}\
blockquote{margin:.5rem 0;padding-left:1rem;border-left:3px solid #111}\
ul,ol{padding-left:1.25rem}\
@media (max-width:34rem){dl{grid-template-columns:1fr;gap:0}dd{margin-bottom:.5rem}}\
@media print{body{max-width:none;padding:0;font-size:10pt}tr,dl,blockquote,pre{break-inside:avoid}h2,h3{break-after:avoid}}";

/// The longest piece of a command or an output shown; the whole is in the
/// files beside the report.
const SHOWN_MAX: usize = 600;

/// Text for HTML. Control characters and those that turn the direction of
/// writing are shown as such instead of acting on the page.
pub(super) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\n' | '\t' => out.push(c),
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => out.push('\u{fffd}'),
            c if c.is_control() => out.push('\u{fffd}'),
            c => out.push(c),
        }
    }
    out
}

pub(super) fn code(text: &str) -> String {
    let mut shown: String = text.chars().take(SHOWN_MAX).collect();
    if shown.len() < text.len() {
        shown.push('…');
    }
    format!("<code>{}</code>", escape(&shown))
}

/// Writes in one language.
pub(super) struct Page {
    lang: ReportLang,
    out: String,
}

impl Page {
    pub(super) fn lang(&self) -> ReportLang {
        self.lang
    }

    pub(super) fn word(&self, key: &str) -> String {
        escape(word(self.lang, key))
    }

    /// A sentence with places; the values are HTML already.
    pub(super) fn say(&self, key: &str, vars: &[(&'static str, String)]) -> String {
        bundle::text::substitute(&self.word(key), vars)
    }

    pub(super) fn heading(&mut self, key: &str) {
        let text = self.word(key);
        self.out.push_str(&format!("<h2>{text}</h2>\n"));
    }

    pub(super) fn small_heading(&mut self, key: &str) {
        let text = self.word(key);
        self.small_heading_html(&text);
    }

    /// One whose words are HTML already.
    pub(super) fn small_heading_html(&mut self, html: &str) {
        self.out.push_str(&format!("<h3>{html}</h3>\n"));
    }

    /// Markup made elsewhere, its values HTML already.
    pub(super) fn raw(&mut self, html: &str) {
        self.out.push_str(html);
    }

    pub(super) fn paragraph(&mut self, html: &str) {
        self.out.push_str(&format!("<p>{html}</p>\n"));
    }

    pub(super) fn quiet(&mut self, html: &str) {
        self.out
            .push_str(&format!("<p class=\"quiet\">{html}</p>\n"));
    }

    /// A list of names and values; the values are HTML already.
    pub(super) fn list(&mut self, rows: &[(&str, String)]) {
        self.out.push_str("<dl>\n");
        for (key, value) in rows {
            let name = self.word(key);
            self.out
                .push_str(&format!("<dt>{name}</dt><dd>{value}</dd>\n"));
        }
        self.out.push_str("</dl>\n");
    }

    fn outcome(&self, verdict: Verdict, reason: Option<sysemble_api::Reason>) -> String {
        let text = self.word(&format!("outcome.{}", wire(verdict)));
        match reason {
            Some(reason) => format!(
                "{text}{}",
                self.say(
                    "outcome.because",
                    &[("reason", self.word(&format!("reason.{}", wire(reason))))]
                )
            ),
            None => text,
        }
    }

    fn result_word(&self, result: &Value) -> String {
        self.word(&format!("outcome.{}", result.as_str().unwrap_or("none")))
    }

    /// The step in plain words.
    fn step(&self, step: &StepRecord) -> String {
        let params = &step.params;
        let text = |name: &str| params[name].as_str().map(code);
        let said = match step.kind {
            StepKind::Boot => self.word("step.boot"),
            StepKind::Wait => {
                if let Some(text) = text("serial") {
                    self.say("step.wait.serial", &[("text", text)])
                } else if let Some(text) = text("text") {
                    self.say("step.wait.text", &[("text", text)])
                } else {
                    self.say(
                        "step.wait.stage",
                        &[("stage", text("stage").unwrap_or_default())],
                    )
                }
            }
            StepKind::Input => match params["type"].as_str() {
                // What was typed may be a login; how much is enough here.
                Some(typed) => self.say(
                    "step.input.type",
                    &[("count", typed.chars().count().to_string())],
                ),
                None => {
                    let keys = match &params["key"] {
                        Value::Array(keys) => keys
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" "),
                        one => one.as_str().unwrap_or("").to_string(),
                    };
                    self.say("step.input.key", &[("keys", code(&keys))])
                }
            },
            StepKind::Copy => match (text("to"), text("from")) {
                (Some(to), _) => self.say(
                    "step.copy.in",
                    &[("src", text("src").unwrap_or_default()), ("to", to)],
                ),
                (_, from) => self.say("step.copy.out", &[("from", from.unwrap_or_default())]),
            },
            StepKind::Fault => {
                let kind = params
                    .as_object()
                    .and_then(|fault| fault.keys().next().cloned())
                    .unwrap_or_default();
                let key = format!("step.fault.{kind}");
                if super::words::catalog(self.lang).contains_key(&key) {
                    self.word(&key)
                } else {
                    self.say("step.fault", &[("kind", code(&kind))])
                }
            }
            StepKind::Assert => self.assertion(params),
            StepKind::Sbom => super::inventory::step(self, params),
            StepKind::Audit => super::audit::step(self, params),
        };
        match &step.target {
            Some(target) => format!(
                "{} {said}",
                self.say("step.on", &[("target", code(target))])
            ),
            None => said,
        }
    }

    fn assertion(&self, params: &Value) -> String {
        let text = |name: &str| params[name].as_str().map(code);
        if let Some(command) = text("exec") {
            let mut said = vec![self.say("step.assert.exec", &[("command", command)])];
            let exit = params["expect_exit"].as_i64();
            let whole = text("expect_stdout");
            let part = text("expect_stdout_contains");
            if exit.is_some() || (whole.is_none() && part.is_none()) {
                said.push(self.say(
                    "step.assert.exit",
                    &[("exit", exit.unwrap_or(0).to_string())],
                ));
            }
            if let Some(whole) = whole {
                said.push(self.say("step.assert.stdout", &[("text", whole)]));
            }
            if let Some(part) = part {
                said.push(self.say("step.assert.contains", &[("text", part)]));
            }
            return said.join(" ");
        }
        if let Some(path) = params["file_sha256"]["path"].as_str() {
            let sha256 = params["file_sha256"]["sha256"].as_str().unwrap_or("");
            return self.say(
                "step.assert.file",
                &[("path", code(path)), ("sha256", code(sha256))],
            );
        }
        if let Some(port) = params["port"].as_object() {
            let closed = port.get("expect").and_then(Value::as_str) == Some("closed");
            let address = format!(
                "{}:{}",
                port.get("address").and_then(Value::as_str).unwrap_or("?"),
                port.get("port").and_then(Value::as_u64).unwrap_or(0)
            );
            return self.say(
                if closed {
                    "step.assert.closed"
                } else {
                    "step.assert.open"
                },
                &[("address", code(&address))],
            );
        }
        if let Some(probe) = params["probe"].as_object() {
            if let Some(only) = probe.get("tcp_only").and_then(Value::as_array) {
                let ports: Vec<String> = only.iter().map(Value::to_string).collect();
                return match ports.is_empty() {
                    true => self.word("step.assert.probe_none"),
                    false => self.say("step.assert.probe_only", &[("ports", ports.join(", "))]),
                };
            }
            let word = match (
                probe.contains_key("ssh_password"),
                probe.get("expect").and_then(Value::as_str) == Some("closed"),
                probe.get("or_silent").and_then(Value::as_bool) == Some(true),
            ) {
                (true, _, _) => return self.word("step.assert.probe_ssh"),
                (false, false, _) => "step.assert.probe_open",
                (false, true, false) => "step.assert.probe_closed",
                (false, true, true) => "step.assert.probe_silent",
            };
            let port = probe.get("tcp").and_then(Value::as_u64).unwrap_or(0);
            return self.say(word, &[("port", port.to_string())]);
        }
        if let Some(text) = text("serial") {
            return self.say("step.assert.serial", &[("text", text)]);
        }
        if let Some(text) = text("text") {
            return self.say("step.assert.text", &[("text", text)]);
        }
        self.say(
            "step.assert.stage",
            &[("stage", text("stage").unwrap_or_default())],
        )
    }
}

pub(super) fn render(facts: &Facts, lang: ReportLang) -> String {
    let manifest = &facts.manifest;
    let inputs = &manifest.inputs;
    let mut page = Page {
        lang,
        out: String::new(),
    };
    let title = page.say("title", &[("evidence", escape(&manifest.id))]);
    let html_lang = match lang {
        ReportLang::En => "en",
        ReportLang::Zh => "zh-Hans",
        ReportLang::Es => "es",
    };
    page.out.push_str(&format!(
        "<!DOCTYPE html>\n<html lang=\"{html_lang}\">\n<head>\n<meta charset=\"utf-8\">\n\
<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\n\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n\
<title>{title}</title>\n<style>{STYLE}</style>\n</head>\n<body>\n<h1>{title}</h1>\n"
    ));
    let verdict = page.outcome(manifest.verdict, manifest.reason);
    page.out
        .push_str(&format!("<p class=\"verdict\">{verdict}</p>\n"));
    let meaning = page.word(&format!("meaning.{}", wire(manifest.verdict)));
    page.paragraph(&meaning);
    let when = page.say("when", &[("at", code(&manifest.created_at))]);
    page.quiet(&when);

    // What was to be shown.
    page.heading("claimed.title");
    let requirement = facts.requirement.as_ref();
    if let Some(requirement) = requirement {
        let said = page.say(
            "claimed.requirement",
            &[
                ("id", code(&requirement.id)),
                (
                    "title",
                    escape(requirement.title.as_deref().unwrap_or(&requirement.id)),
                ),
            ],
        );
        page.paragraph(&said);
    }
    for claim in &facts.claims {
        let by = if claim["by"] == "user" {
            page.word("claimed.by_user")
        } else {
            page.word("claimed.by_agent")
        };
        page.out.push_str(&format!(
            "<blockquote><p>{}</p><p class=\"quiet\">{by}</p></blockquote>\n",
            escape(claim["text"].as_str().unwrap_or(""))
        ));
        if let Some(effect) = claim["effect"].as_str() {
            let effect = page.word(&format!("effect.{effect}"));
            page.paragraph(&effect);
        }
        if claim["sensitive"] == true {
            let sensitive = page.word("claimed.sensitive");
            page.paragraph(&sensitive);
        }
    }
    if facts.claims.is_empty() && requirement.is_none() {
        let none = page.word("claimed.none");
        page.paragraph(&none);
    }

    // On which state of which machine.
    page.heading("machine.title");
    let environment = page.word(&match &facts.checker {
        // With a checker the system has a network card after all.
        Some(_) => "machine.with_checker".to_string(),
        // So has a copy of the workspace itself.
        None if crate::supervisor::is_state_verdict(manifest) => {
            "machine.workspace_state".to_string()
        }
        None => format!("machine.{}", wire(manifest.environment)),
    });
    page.paragraph(&environment);
    let mut rows = vec![("machine.workspace", code(&manifest.workspace))];
    rows.push((
        "machine.checkpoint",
        facts
            .checkpoint()
            .map(code)
            .unwrap_or_else(|| page.word("none")),
    ));
    if let Some(sha256) = facts.checkpoint_sha256() {
        rows.push(("machine.checkpoint_sha256", code(sha256)));
    }
    if let Some(machine) = &manifest.machine {
        rows.push(("machine.arch", code(&wire(machine.arch))));
    }
    if let Some(image) = &inputs.base_image {
        rows.push(("machine.base_image", code(image)));
    }
    if let Some(sha256) = &inputs.base_image_sha256 {
        rows.push(("machine.base_image_sha256", code(sha256)));
    }
    for file in &inputs.files {
        use sysemble_api::InputRole::{Disk, Image};
        if matches!(file.role, Image | Disk) {
            rows.push((
                "machine.image",
                format!("{}<br>SHA-256 {}", code(&file.path), code(&file.sha256)),
            ));
        }
    }
    if let Some(checker) = &facts.checker {
        let image = &checker["image"];
        let text = |name: &str| image[name].as_str().unwrap_or("?");
        rows.push((
            "machine.checker",
            format!(
                "{}<br>SHA-256 {}",
                code(&format!("{} {}", text("name"), text("version"))),
                code(text("sha256"))
            ),
        ));
    }
    page.list(&rows);
    if let Some(broken) = facts
        .checker
        .as_ref()
        .and_then(|checker| checker["broken"].as_str())
    {
        let said = page.say("machine.checker_broken", &[("why", code(broken))]);
        page.paragraph(&said);
    }

    // By which check.
    page.heading("check.title");
    let confirmed = match (facts.confirmed, &facts.confirmed_at) {
        (Some(true), Some(at)) => page.say("check.confirmed_at", &[("at", code(at))]),
        (Some(true), None) => page.word("check.confirmed"),
        (Some(false), _) => page.word("check.unconfirmed"),
        (None, _) => page.word("check.unknown"),
    };
    page.paragraph(&confirmed);
    let name = inputs
        .check_file
        .as_deref()
        .map(code)
        .unwrap_or_else(|| page.word("none"));
    page.list(&[
        ("check.file", name),
        ("check.sha256", code(&inputs.check_sha256)),
        ("check.copy", code("evidence/check.yaml")),
    ]);
    if facts.check_was_masked() {
        let masked = page.word("check.masked");
        page.paragraph(&masked);
    }

    // Each step and how it ended.
    page.heading("steps.title");
    for run in &manifest.runs {
        if manifest.runs.len() > 1 {
            let title = page.say(
                "steps.run",
                &[
                    ("run", run.run.to_string()),
                    ("outcome", page.outcome(run.verdict, run.reason)),
                ],
            );
            page.out.push_str(&format!("<h3>{title}</h3>\n"));
        }
        let (what, how) = (page.word("steps.what"), page.word("steps.how"));
        page.out.push_str(&format!(
            "<table>\n<thead><tr><th>#</th><th>{what}</th><th>{how}</th></tr></thead>\n<tbody>\n"
        ));
        for step in &run.steps {
            let mut said = page.step(step);
            if let Some(detail) = step.detail.as_deref().filter(|detail| !detail.is_empty()) {
                said.push_str(&format!(
                    "<br><span class=\"quiet\">{} {}</span>",
                    page.word("steps.detail"),
                    code(detail)
                ));
            }
            let files = facts.files_of_step(run.run, step);
            if !files.is_empty() {
                let files: Vec<String> = files.iter().map(|path| code(path)).collect();
                said.push_str(&format!(
                    "<br><span class=\"quiet\">{} {}</span>",
                    page.word("steps.files"),
                    files.join(", ")
                ));
            }
            page.out.push_str(&format!(
                "<tr><td>{}</td><td>{said}</td><td>{}</td></tr>\n",
                step.index,
                page.outcome(step.verdict, step.reason)
            ));
        }
        page.out.push_str("</tbody>\n</table>\n");
    }
    if manifest.runs.is_empty() {
        let none = page.word("steps.none");
        page.paragraph(&none);
    }

    facts.looks.write(&mut page);
    facts.inventories.write(&mut page);

    // Before and after.
    page.heading("pair.title");
    match &facts.comparison {
        None => {
            let none = page.word("pair.none");
            page.paragraph(&none);
        }
        Some(pair) => {
            let side = |side: &Value| {
                format!(
                    "{} ({})",
                    page.result_word(&side["result"]),
                    code(side["evidence"].as_str().unwrap_or("?"))
                )
            };
            let rows = [
                ("pair.base", side(&pair["base"])),
                ("pair.head", side(&pair["head"])),
            ];
            page.list(&rows);
            let effect = page.word(&format!(
                "effect.{}",
                pair["effect"].as_str().unwrap_or("no_evidence")
            ));
            page.paragraph(&effect);
            facts.inventories.write_changes(&mut page, &manifest.id);
        }
    }

    if !manifest.limitations.is_empty() {
        page.heading("limits.title");
        let about = page.word("limits.about");
        page.quiet(&about);
        page.out.push_str("<ul>\n");
        for line in &manifest.limitations {
            page.out.push_str(&format!("<li>{}</li>\n", code(line)));
        }
        page.out.push_str("</ul>\n");
    }

    // How to check this without us.
    page.heading("yourself.title");
    let about = page.word("yourself.about");
    page.paragraph(&about);
    let signers = page.word("yourself.signers");
    let identity = page.word("yourself.identity");
    for (key, command) in [
        (
            "yourself.verifier",
            format!("sysemble-verify . --signers {signers}"),
        ),
        (
            "yourself.files",
            format!("shasum -a 256 -c {}", bundle::MANIFEST_FILE),
        ),
        (
            "yourself.signature",
            format!(
                "ssh-keygen -Y verify -f {signers} -I {identity} -n {} -s {} &lt; {}",
                bundle::NAMESPACE,
                bundle::SIGNATURE_FILE,
                bundle::MANIFEST_FILE
            ),
        ),
    ] {
        let said = page.word(key);
        page.paragraph(&said);
        page.out
            .push_str(&format!("<pre><code>{command}</code></pre>\n"));
    }
    let registered = page.say(
        "yourself.registered",
        &[
            ("seq", facts.registered.seq.to_string()),
            ("digest", code(&facts.registered.digest)),
            ("hash", code(&facts.registered_hash)),
        ],
    );
    page.paragraph(&registered);
    let not = page.word("yourself.not");
    page.paragraph(&not);
    page.out.push_str("</body>\n</html>\n");
    page.out
}
