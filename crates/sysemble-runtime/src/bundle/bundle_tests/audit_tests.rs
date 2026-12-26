//! The look at a system's disk in the report, in `verdict.json` and for the
//! reader's check (AU contract item 18).

use super::*;
use sysemble_api::{AuditOpenscap, AuditRecord};
use sysemble_audit::catalogue::RULES;
use sysemble_audit::job::{Job, OpenscapJob, JOB_VERSION};
use sysemble_audit::report::{Exam, Outcome, Report, RuleResult, ScapResult};
use sysemble_audit::system::SystemDeclaration;

use crate::target::peer::reader::fake::{clean_report, finding};

const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - audit: {system: system.yaml}\n";
/// What a name on a disk can be made of.
const EVIL: &str = "/srv/<script>alert(\"x\")</script>\u{1b}[2J\u{202e}&amp;";

fn system() -> SystemDeclaration {
    serde_json::from_value(json!({
        "apiVersion": "sysemble.dev/system/v1", "name": "Field<box>", "version": "0.3",
    }))
    .unwrap()
}

fn job(openscap: bool) -> Job {
    Job {
        version: JOB_VERSION,
        system: Some(system()),
        openscap: openscap.then(OpenscapJob::default),
        exam: true,
        draw: Some("417 <b>".to_string()),
        draft: false,
    }
}

fn rule<'a>(report: &'a mut Report, id: &str) -> &'a mut RuleResult {
    report.rules.iter_mut().find(|rule| rule.id == id).unwrap()
}

fn seal(home: &Home, job_id: &str, report: &Report, verdict: Verdict) -> String {
    let text = serde_json::to_string_pretty(report).unwrap() + "\n";
    let mut record = AuditRecord::of(report, bundle::sha256_hex(text.as_bytes()), Some(&system()));
    record.file = Some("audit.json".to_string());
    let mut steps = usual(verdict);
    steps[1] = step(
        2,
        StepKind::Audit,
        json!({"system": "system.yaml"}),
        verdict,
    );
    steps[1].reason = (verdict == Verdict::Inconclusive).then_some(Reason::NotRead);
    steps[1].audit = Some(record);
    let reader = json!({"version": 1, "image": {"name": "sysemble-reader", "version": "1.0.0",
        "sha256": "5".repeat(64)}});
    home.seal_with(
        job_id,
        CHECK,
        steps,
        &[
            ("audit.json", text),
            ("steps/2/audit/reader.json", reader.to_string()),
            ("steps/2/audit/findings.jsonl", "{}\n".to_string()),
        ],
    )
}

/// The page is whole: every element that was opened is closed, and there is
/// none that somebody else brought.
fn whole(page: &str) {
    let style = page.find("</style>").unwrap();
    elements(
        &format!("<html><head>{}", &page[style + 8..]),
        &["meta", "br"],
    );
    assert!(!page.contains("<script"), "a script of the disk's");
    for hidden in ['\u{1b}', '\u{202e}'] {
        assert!(!page.contains(hidden), "{hidden:?}");
    }
}

/// Where each of `parts` begins, in the order of the page.
fn in_order(page: &str, parts: &[&str]) {
    let mut from = 0;
    for part in parts {
        match page[from..].find(part) {
            Some(at) => from += at,
            None => panic!("{part:?} is not there, or before what comes before it"),
        }
    }
}

#[test]
fn what_is_wrong_is_shown_with_its_place_and_what_it_has_to_do_with() {
    let home = Home::new();
    let mut report = clean_report(&job(false));
    finding(&mut report, "every-owner-exists", &[(EVIL, None)]);
    finding(
        &mut report,
        "no-empty-password",
        &[("root", None), ("guest", Some("a kiosk <b>"))],
    );
    // A table: a row that is graver than the rule, some that held, some
    // without an answer.
    finding(
        &mut report,
        "kernel-settings",
        &[("kernel.kptr_restrict", None), ("/etc/sysctl.conf", None)],
    );
    let table = rule(&mut report, "kernel-settings");
    table.findings[0].severity = Some(sysemble_audit::catalogue::Severity::High);
    for one in &mut table.findings {
        one.row = Some("kernel-kptr".to_string());
    }
    table.findings[0].references = vec!["ETSI EN 304 626 V1.0.1 (draft): MI-<1>".to_string()];
    table.held = ["a", "b", "c"].map(str::to_string).to_vec();
    table.unanswered = vec!["net-<rp>".to_string()];
    // Found nothing, and missed something or was not examined.
    let blind = rule(&mut report, "no-stray-device-files");
    (blind.outcome, blind.exam) = (Outcome::NotAnswered, Exam::Missed);
    (blind.planted, blind.noticed) = (59, 58);
    let unexamined = rule(&mut report, "init-can-start");
    (unexamined.outcome, unexamined.exam) = (Outcome::NotAnswered, Exam::NotExamined);
    (unexamined.planted, unexamined.noticed) = (0, 0);
    // Says that there is none, and was shown some.
    let absent = rule(&mut report, "ssh-server-settings");
    (absent.outcome, absent.exam) = (Outcome::NotApplicable, Exam::Missed);
    (absent.planted, absent.noticed) = (20, 0);
    absent.note = Some("There is no SSH <server>.".to_string());
    let unanswered = rule(&mut report, "programs-can-start");
    unanswered.outcome = Outcome::NotAnswered;
    unanswered.note = Some("The loader cannot be read.".to_string());
    report.limits = vec!["Partition 3 (<LUKS>) was not looked at.".to_string()];
    let id = seal(&home, "jaudit00001", &report, Verdict::Fail);

    for (lang, words) in [
        (
            "en",
            [
                "Rules that do not hold",
                "No account in the account files has an empty password",
                "Severity of this one: high",
                "Rules that hold",
                "59 of 59 noticed",
                "Requirements that held: 3; that did not: 1; without an answer: 1.",
                "Rules that did not notice every planted defect",
                "0 of 20 noticed",
                "Rules without an answer",
                "58 of 59 noticed",
                "Rules that do not apply here",
                "What was not looked at",
                "does not mean that the system is secure",
            ],
        ),
        (
            "zh",
            [
                "不成立的规则",
                "没有口令为空的账户",
                "这一处的严重程度：高",
                "成立的规则",
                "59 处认出 59 处",
                "3 条要求做到了，1 条没有，1 条没有答案。",
                "没有把所埋的缺陷全认出来的规则",
                "20 处认出 0 处",
                "没有答案的规则",
                "59 处认出 58 处",
                "在这里不适用的规则",
                "没有看的",
                "不等于系统安全",
            ],
        ),
        (
            "es",
            [
                "Reglas que no se cumplen",
                "Ninguna cuenta",
                "Gravedad de este: alta",
                "Reglas que se cumplen",
                "59 de 59 detectados",
                "Requisitos que se cumplen: 3; que no: 1; sin respuesta: 1.",
                "Reglas que no detectaron todos los defectos introducidos",
                "0 de 20 detectados",
                "Reglas sin respuesta",
                "58 de 59 detectados",
                "Reglas que no son aplicables aquí",
                "Lo que no se examinó",
                "no significa que el sistema sea seguro",
            ],
        ),
    ] {
        home.export_with(
            json!({"id": id, "out": lang, "lang": lang}),
            None,
            &|_, _| None,
        )
        .unwrap();
        let checked = bundle::check(&home.root.join(lang), None);
        assert!(checked.holds(), "{}", checked.render(bundle::Lang::En));
        let page = home.read(&format!("{lang}/report.html"));
        whole(&page);
        in_order(&page, &words);
        for part in [
            // The disk's words, written out and escaped.
            "&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;",
            "a kiosk &lt;b&gt;",
            "There is no SSH &lt;server&gt;.",
            "Partition 3 (&lt;LUKS&gt;) was not looked at.",
            "Field&lt;box&gt; 0.3",
            "<code>net-&lt;rp&gt;</code>",
            // What a finding has to do with, behind its sentence.
            "ETSI EN 304 626 V1.0.1 (draft): MI-&lt;1&gt;",
            "NIST SP 800-53: IA-5(1)",
            "evidence/audit.json",
            "evidence/steps/2/audit/findings.jsonl",
            "<code>417 &lt;b&gt;</code>",
            "sysemble-reader 1.0.0",
        ] {
            assert!(page.contains(part), "{lang}: {part}");
        }
        // One that missed a planted defect is without an answer and nowhere
        // else, and so is one that had none.
        assert_eq!(page.matches("no-stray-device-files").count(), 1, "{lang}");
        in_order(&page, &[words[8], "init-can-start", words[10]]);
        assert_eq!(page.matches("init-can-start").count(), 1, "{lang}");
        // The worst first: the row that is graver than its rule counts.
        in_order(
            &page,
            &["no-empty-password", "kernel-settings", "every-owner-exists"],
        );
        for key in ["audit.", "step.audit", "{severity}", "{noticed}", "{count}"] {
            assert!(!page.contains(&format!(">{key}")), "{lang}: {key}");
        }
    }

    // The rules' own words, in the language of the page.
    let title = sysemble_audit::catalogue::find("one-root-account");
    let title = title.unwrap().title.en;
    assert!(home.read("en/report.html").contains(title));

    let verdict = home.json("en/verdict.json");
    let step = &verdict["runs"][0]["steps"][1];
    assert_eq!(step["audit"]["counts"]["fail"], 3);
    assert_eq!(step["audit"]["counts"]["not_answered"], 3);
    assert_eq!(step["audit"]["open"][0]["id"], "no-empty-password");
    let files = step["files"].as_array().unwrap();
    for file in ["evidence/audit.json", "evidence/steps/2/audit/reader.json"] {
        assert!(files.contains(&json!(file)), "{files:?}");
    }
}

/// The rules of the catalogue in the third language: one that is new has to
/// be written there too.
#[test]
fn every_rule_has_its_words_in_spanish() {
    let words = super::super::audit::spanish();
    for rule in RULES {
        let (title, why) = words
            .get(rule.id)
            .unwrap_or_else(|| panic!("`{}` has no words in text/rules.es.json", rule.id));
        assert!(!title.is_empty() && !why.is_empty(), "{}", rule.id);
        assert!(title != rule.title.en && why != rule.why.en, "{}", rule.id);
    }
}

#[test]
fn a_clean_disk_says_so_and_a_long_list_is_cut() {
    let home = Home::new();
    let clean = clean_report(&job(false));
    let id = seal(&home, "jaudit00001", &clean, Verdict::Pass);
    home.export(json!({"id": id, "out": "clean"})).unwrap();
    let page = home.read("clean/report.html");
    whole(&page);
    assert!(page.contains("None of the rules that gave an answer failed."));
    for absent in [
        "Rules without an answer",
        "Rules that do not apply here",
        "every planted defect</h",
        "Ready-made rules",
        "What was not looked at",
    ] {
        assert!(!page.contains(absent), "{absent}");
    }

    // Places beyond twenty, and OpenSCAP's failures beyond fifty.
    let mut long = clean_report(&job(true));
    let places: Vec<String> = (0..60).map(|n| format!("/f{n:02}")).collect();
    let places: Vec<(&str, Option<&str>)> =
        places.iter().map(|place| (place.as_str(), None)).collect();
    finding(&mut long, "every-owner-exists", &places);
    // The reader counts more than it writes out.
    rule(&mut long, "every-owner-exists").count = 900;
    let openscap = long.openscap.as_mut().unwrap();
    openscap.rules = (0..70)
        .map(|n| ScapResult {
            id: format!("rule_{n:02}"),
            title: format!("Rule <{n:02}>"),
            severity: ["low", "high", "unknown", "medium"][n % 4].to_string(),
            outcome: Outcome::Fail,
            exam: Exam::NotExamined,
            references: vec!["CIS: 1.1".to_string()],
        })
        .collect();
    let id = seal(&home, "jaudit00002", &long, Verdict::Pass);
    home.export(json!({"id": id, "out": "long"})).unwrap();
    let page = home.read("long/report.html");
    whole(&page);
    assert!(page.contains("/f19") && !page.contains("/f20"));
    assert!(page.contains("880 more are not shown here"));
    assert!(page.contains("20 more are not shown here"));
    // By severity: all that are high come before the first that is medium.
    let at = |part: &str| page.find(part).unwrap_or_else(|| panic!("no {part}"));
    assert!(at("rule_69") < at("rule_03") && at("rule_67") < at("rule_00"));
    // Fifty of them, and those not stated come last: they are the ones left
    // out.
    assert!(!page.contains("rule_02"));
    assert_eq!(page.matches("Rule &lt;").count(), 50);
}

#[test]
fn a_changed_report_is_found_by_the_reader_and_one_that_is_none_is_said_to_be() {
    let home = Home::new();
    let mut report = clean_report(&job(false));
    finding(&mut report, "one-root-account", &[("toor", None)]);
    let id = seal(&home, "jaudit00001", &report, Verdict::Fail);
    home.export(json!({"id": id, "out": "out"})).unwrap();
    let file = home.root.join("out/evidence/audit.json");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.replace("toor", "nobody")).unwrap();
    let checked = bundle::check(&home.root.join("out"), None);
    assert!(!checked.holds());
    assert!(checked
        .render(bundle::Lang::En)
        .contains("evidence/audit.json"));

    // A credential of the person's that was on the disk is not in what is
    // handed on, and the check of the bundle knows why the digest differs.
    let masker = Arc::new(Masker::new());
    masker.set(&[("gh".to_string(), b"ghp_ONTHEDISK0123".to_vec())]);
    home.store.set_masker(masker);
    let mut report = clean_report(&job(false));
    finding(
        &mut report,
        "no-secrets-on-disk",
        &[("/root/.netrc ghp_ONTHEDISK0123", None)],
    );
    let id = seal(&home, "jaudit00002", &report, Verdict::Fail);
    home.export(json!({"id": id, "out": "masked"})).unwrap();
    let checked = bundle::check(&home.root.join("masked"), None);
    assert!(checked.holds(), "{}", checked.render(bundle::Lang::En));
    for name in [
        "evidence/audit.json",
        "evidence/manifest.json",
        "report.html",
    ] {
        let text = home.read(&format!("masked/{name}"));
        assert!(!text.contains("ONTHEDISK"), "{name}");
    }
}

/// Without a report the step says why; no section is made of nothing.
#[test]
fn a_disk_that_was_not_read_has_no_section() {
    let home = Home::new();
    let mut steps = usual(Verdict::Inconclusive);
    steps[1] = step(
        2,
        StepKind::Audit,
        json!({"system": "system.yaml", "fail_on": "high",
            "openscap": serde_json::to_value(AuditOpenscap {
                profile: Some("cis".to_string()),
                must_pass: vec!["accounts_no_uid_except_zero".to_string()],
            }).unwrap()}),
        Verdict::Inconclusive,
    );
    steps[1].reason = Some(Reason::NotRead);
    let id = home.seal("jaudit00001", CHECK, steps);
    for (lang, step_words, reason) in [
        (
            "en",
            "Nothing of the severity “high” or worse may be wrong",
            "the disk was not read, or not so that the answer can be relied on",
        ),
        (
            "zh",
            "不能有严重程度到“高”或以上的问题",
            "没有读出盘，或者读出的结果靠不住",
        ),
        (
            "es",
            "No puede haber nada mal de gravedad «alta» o peor",
            "no se leyó el disco",
        ),
    ] {
        home.export_with(
            json!({"id": id, "out": lang, "lang": lang}),
            None,
            &|_, _| None,
        )
        .unwrap();
        let page = home.read(&format!("{lang}/report.html"));
        whole(&page);
        for part in [
            step_words,
            reason,
            "accounts_no_uid_except_zero",
            "system.yaml",
        ] {
            assert!(page.contains(part), "{lang}: {part}");
        }
        assert!(!page.contains("audit.json"), "{lang}");
    }
}
