use super::*;
use serde_json::json;

const HIDDEN: &str = "toor\u{1b}[31m\u{202e}";

/// What the runtime answers, with the catalogue's rules all passing but for
/// what `change` does to them.
fn result(verdict: (&str, Option<&str>), change: impl Fn(&mut BTreeMap<&str, Value>)) -> Value {
    let rules = AuditRulesResult::in_language(sysemble_api::Lang::En).rules;
    let mut by_id: BTreeMap<&str, Value> = rules
        .iter()
        .map(|rule| {
            let said = json!({
                "id": rule.id, "outcome": "pass", "exam": "noticed", "planted": 3, "noticed": 3,
                "count": 0, "findings": [], "accepted": 0,
            });
            (rule.id.as_str(), said)
        })
        .collect();
    change(&mut by_id);
    let in_order: Vec<Value> = rules
        .iter()
        .map(|rule| by_id[rule.id.as_str()].clone())
        .collect();
    json!({
        "image": "out/disk.raw", "verdict": verdict.0, "reason": verdict.1,
        "detail": "what was made of it", "fail_on": "medium", "counts": null,
        "report": {
            "version": 1,
            "disk": {"table": "gpt", "partitions": [], "root": 2, "root_filesystem": "ext4",
                "files": 1200, "directories": 80, "bytes": 1},
            "system": {"id": "fieldbox", "version_id": null, "pretty_name": "Fieldbox 0.3",
                "declared": null, "packages": null, "arch": "aarch64"},
            "rules": in_order, "openscap": null, "limits": [],
            "took_ms": {"mount": 1, "rules": 1, "exam": 1, "openscap": 0},
        },
        "draft": null,
        "reader": {"name": "sysemble-reader", "version": "1.0.0", "sha256": "0"},
        "statement": "What this does not show.",
    })
}

fn finding(what: &str, accepted: Option<&str>) -> Value {
    json!({"what": what, "why": "It is there.", "accepted": accepted})
}

fn fails(rule: &mut Value, findings: Vec<Value>) {
    rule["outcome"] = json!("fail");
    rule["count"] = json!(findings.len());
    rule["accepted"] = json!(findings
        .iter()
        .filter(|one| !one["accepted"].is_null())
        .count());
    rule["findings"] = json!(findings);
}

#[test]
fn a_result_is_known_by_its_shape() {
    let look = result(("pass", None), |_| {});
    assert!(is_result(&look));
    assert!(!super::super::is_check_result(&look));
    let check = json!({"protection": "self_test", "verdict": "pass", "tally": {}, "runs": []});
    assert!(!is_result(&check) && super::super::is_check_result(&check));
    // One that says more than this command line knows is shown as it is.
    let mut newer = look;
    newer["since_later"] = json!(1);
    let lines = result_lines(&newer);
    assert!(lines.iter().any(|line| line.contains("since_later")));
}

/// The order of the contract: the disk, the counts, what is wrong with the
/// worst first, what did not count, what was not looked at.
#[test]
fn what_is_wrong_comes_worst_first_each_with_its_place_and_why() {
    let look = result(("fail", None), |rules| {
        fails(
            rules.get_mut("one-root-account").unwrap(),
            vec![
                finding(HIDDEN, None),
                finding("admin", Some("the old name")),
            ],
        );
        fails(
            rules.get_mut("no-empty-password").unwrap(),
            vec![finding("root", None)],
        );
        fails(
            rules.get_mut("every-owner-exists").unwrap(),
            vec![finding("/srv", None)],
        );
        fails(
            rules.get_mut("no-secrets-on-disk").unwrap(),
            vec![finding("/etc/ssh/key", Some("made at the first start"))],
        );
        // Of a table: one row graver than the rule, some without an answer.
        let mut grave = finding("kernel.kptr_restrict", None);
        grave["severity"] = json!("critical");
        grave["row"] = json!("kptr");
        grave["references"] = json!(["ETSI EN 304 626: MI-1"]);
        fails(rules.get_mut("kernel-settings").unwrap(), vec![grave]);
        let table = rules.get_mut("kernel-settings").unwrap();
        table["count"] = json!(70);
        table["unanswered"] = json!(["a", "b"]);
        let missed = rules.get_mut("no-stray-device-files").unwrap();
        *missed = json!({"id": "no-stray-device-files", "outcome": "not_answered", "exam": "missed",
            "planted": 59, "noticed": 58, "count": 0, "findings": [], "accepted": 0,
            "note": "Nothing was found, but it did not notice `/opt/x/dev`."});
        // One that has no word of its own, one that found something, and one
        // that says there is nothing of the kind.
        let missed = rules.get_mut("programs-hardened").unwrap();
        *missed = json!({"id": "programs-hardened", "outcome": "not_answered", "exam": "missed",
            "planted": 59, "noticed": 58, "count": 0, "findings": [], "accepted": 0});
        let missed = rules.get_mut("every-owner-exists").unwrap();
        missed["exam"] = json!("missed");
        (missed["planted"], missed["noticed"]) = (json!(60), json!(59));
        let missed = rules.get_mut("ssh-server-settings").unwrap();
        *missed = json!({"id": "ssh-server-settings", "outcome": "not_applicable", "exam": "missed",
            "planted": 20, "noticed": 0, "count": 0, "findings": [], "accepted": 0,
            "note": "There is no server."});
        let absent = rules.get_mut("accounts-as-declared").unwrap();
        *absent = json!({"id": "accounts-as-declared", "outcome": "not_applicable",
            "exam": "not_examined", "count": 0, "findings": [], "accepted": 0,
            "note": "There is no declaration."});
        let unanswered = rules.get_mut("programs-can-start").unwrap();
        *unanswered = json!({"id": "programs-can-start", "outcome": "not_answered",
            "exam": "not_examined", "count": 0, "findings": [], "accepted": 0,
            "note": "The loader cannot be read."});
    });
    let mut look = look;
    look["report"]["limits"] = json!(["Partition 3 was not looked at."]);
    let lines = result_lines(&look);
    let text = lines.join("\n");
    assert_eq!(lines[0], "audit: fail");
    assert_eq!(
        lines[1],
        "disk: Fieldbox 0.3 (aarch64): ext4 on partition 2 (gpt), 1200 files in 80 directories; \
         no declaration, so the rules that need one say nothing"
    );
    assert!(lines[2].starts_with("rules: "), "{text}");
    assert!(
        lines[2].ends_with(" 5 fail, 2 not applicable, 3 not answered"),
        "{text}"
    );
    let at = |part: &str| {
        text.find(part)
            .unwrap_or_else(|| panic!("no {part:?} in\n{text}"))
    };
    let title = |id: &str| &sysemble_audit::catalogue::find(id).unwrap().title;
    let empty = title("no-empty-password").en;
    let empty = format!("  critical no-empty-password: {empty}");
    let one_root = title("one-root-account");
    let named = format!("  high one-root-account: {}", one_root.en);
    let order = [
        "does not hold:",
        &empty,
        "    root: It is there.",
        "  critical kernel-settings: ",
        "    kernel.kptr_restrict: It is there. [critical]",
        "    and 69 more; ",
        &named,
        "    toor\\u{1b}[31m\\u{202e}: It is there.",
        "    admin: It is there. (accepted: the old name)",
        "  low every-owner-exists: ",
        "(below medium: no reason to fail)",
        "    /srv: It is there.",
        "accepted in the declaration:",
        "  no-secrets-on-disk: /etc/ssh/key: It is there. (accepted: made at the first start)",
        "does not count:",
        "  every-owner-exists: noticed 59 of the 60 defects planted for it, so there may be more",
        "  no-stray-device-files: not answered (Nothing was found, but it did not notice `/opt/x/dev`.)",
        "  programs-can-start: not answered (The loader cannot be read.)",
        "  programs-hardened: not answered; noticed 58 of the 59 defects planted for it",
        "  ssh-server-settings: noticed 0 of the 20 defects planted for it, so its word says nothing (There is no server.)",
        "  kernel-settings: 2 of its requirements were not answered",
        "does not apply, which is no pass:",
        "  accounts-as-declared: There is no declaration.",
        "not looked at:",
        "  Partition 3 was not looked at.",
        "What this does not show.",
    ];
    let places: Vec<usize> = order.iter().map(|part| at(part)).collect();
    assert!(places.windows(2).all(|two| two[0] < two[1]), "{text}");
    // References are for `--json`, and nothing of the disk's moves a cursor.
    assert!(!text.contains("ETSI") && !text.contains('\u{1b}') && !text.contains('\u{202e}'));

    let _zh = crate::lang::scoped(sysemble_api::Lang::Zh);
    let text = result_lines(&look).join("\n");
    let named = format!("one-root-account: {}", one_root.zh);
    assert!(text.contains(&named), "{text}");
}

#[test]
fn a_clean_disk_and_one_that_was_not_read_take_few_lines() {
    let clean = result(("pass", None), |_| {});
    let lines = result_lines(&clean);
    assert_eq!(lines.len(), 4, "{lines:?}");
    assert_eq!(lines[0], "audit: pass");
    assert!(lines[2].ends_with(" 0 not answered"), "{lines:?}");

    // Without an exam that is said once, and not of each rule.
    let unproven = result(("inconclusive", Some("not_read")), |rules| {
        for rule in rules.values_mut() {
            rule["exam"] = json!("not_examined");
        }
    });
    let lines = result_lines(&unproven);
    assert!(
        lines[2].ends_with(" 0 not answered; nothing was examined"),
        "{lines:?}"
    );
    assert_eq!(
        lines[3..5],
        [
            "does not count:",
            "  nothing was examined: that a rule passes only says that it found nothing"
        ]
    );
    assert_eq!(lines.len(), 6, "{lines:?}");

    let mut unread = clean;
    unread["verdict"] = json!("inconclusive");
    unread["reason"] = json!("not_read");
    unread["detail"] = json!("the disk was not read: no partition holds a root file system");
    unread["report"] = Value::Null;
    assert_eq!(
        result_lines(&unread),
        [
            "audit: inconclusive (not_read): the disk was not read: no partition holds a root file system",
            "What this does not show."
        ]
    );
}

/// A rule of others that had to pass is why, and no line of the rules says
/// so: then the sentence of the verdict does.
#[test]
fn what_openscap_found_is_told_apart() {
    let mut look = result(("fail", None), |_| {});
    look["detail"] = json!("does not hold: package_telnetd_removed (must_pass) failed");
    let rule = |id: &str, severity: &str, outcome: &str| json!({"id": id, "title": id, "severity": severity, "outcome": outcome, "exam": "noticed"});
    look["report"]["openscap"] = json!({
        "program": "oscap", "content": "ssg-debian13-ds.xml", "content_sha256": "0",
        "content_version": "0.1.83", "profile": "general", "profile_title": "General",
        "written_for": "general",
        "rules": [rule("one_of_low", "low", "fail"), rule("package_telnetd_removed", "high", "fail"),
            rule("fine", "medium", "pass")],
    });
    let lines = result_lines(&look);
    assert_eq!(
        lines[0],
        "audit: fail: does not hold: package_telnetd_removed (must_pass) failed"
    );
    let at = lines
        .iter()
        .position(|line| line.starts_with("openscap: 1 pass, 2 fail, "))
        .unwrap_or_else(|| panic!("{lines:?}"));
    assert!(lines[at].ends_with("profile general of ssg-debian13-ds.xml 0.1.83"));
    assert_eq!(
        lines[at + 1],
        "  high package_telnetd_removed: package_telnetd_removed"
    );
    assert_eq!(lines[at + 2], "  low one_of_low: one_of_low");
}

#[test]
fn a_step_of_a_check_names_the_rules_that_did_not_hold() {
    let open =
        |id: &str, severity: &str, outcome: &str, count: u64, accepted: u64, first: &[&str]| {
            json!({"id": id, "severity": severity, "outcome": outcome, "exam": "noticed",
            "planted": 3, "noticed": 3, "count": count, "accepted": accepted, "first": first})
        };
    let mut missed = open("no-stray-device-files", "high", "not_answered", 0, 0, &[]);
    missed["exam"] = json!("missed");
    missed["noticed"] = json!(2);
    let step = json!({
        "index": 1, "kind": "audit", "verdict": "fail", "reason": null,
        "params": {"system": "system.yaml", "fail_on": "high"}, "detail": "does not hold: x",
        "audit": {
            "file": "audit.json", "sha256": "0",
            "counts": {"pass": 1, "fail": 3, "not_applicable": 0, "not_answered": 2, "unexamined": 0},
            "declared": null, "root": 2, "openscap": null, "statement": "s",
            "open": [
                missed,
                open("kernel-settings", "medium", "not_answered", 0, 0, &[]),
                open("no-secrets-on-disk", "high", "fail", 2, 2, &[]),
                open("one-root-account", "high", "fail", 6, 1, &[HIDDEN, "a", "b"]),
            ],
        },
    });
    let run =
        |number: u32| json!({"run": number, "verdict": "fail", "reason": null, "steps": [step]});
    let check = json!({
        "protection": "self_test", "verdict": "fail", "reason": null,
        "tally": {"pass": 0, "fail": 2, "inconclusive": 0}, "runs": [run(1), run(2)],
        "limitations": [],
    });
    let lines = super::super::check_result_lines(&check);
    let step_at = lines
        .iter()
        .position(|line| line.contains("audit system=system.yaml fail_on=high"))
        .unwrap_or_else(|| panic!("{lines:?}"));
    assert_eq!(
        lines[step_at + 1..step_at + 5],
        [
            "       one-root-account (high): fails: toor\\u{1b}[31m\\u{202e}, a, b, 2 more; 1 accepted",
            "       no-stray-device-files (high): not answered; noticed 2 of the 3 defects planted for it",
            "       no-secrets-on-disk (high): 2 accepted",
            "       kernel-settings (medium): not answered",
        ]
    );
    // Every run has the same disk before it: once is enough.
    assert_eq!(lines[step_at + 5], "run 2: fail");
    assert!(lines[step_at + 7].starts_with("limitations"), "{lines:?}");
}

#[test]
fn the_rules_are_listed_by_what_they_are_about() {
    for lang in [sysemble_api::Lang::En, sysemble_api::Lang::Zh] {
        let all = AuditRulesResult::in_language(lang);
        let lines = rules(&serde_json::to_value(&all).unwrap());
        for rule in &all.rules {
            let at = lines
                .iter()
                .position(|line| line.starts_with(&format!("  {} (", rule.id)))
                .unwrap_or_else(|| panic!("no {}", rule.id));
            assert_eq!(lines[at + 1], format!("    {}", rule.title));
            assert_eq!(lines[at + 2], format!("    {}", rule.why));
            // A rule that is a table has its requirements below it.
            for (row, line) in rule.rows.iter().zip(&lines[at + 3..]) {
                assert!(line.starts_with(&format!("      {} (", row.id)), "{line}");
                assert!(line.ends_with(&row.title), "{line}");
            }
        }
        let rows: usize = all.rules.iter().map(|rule| rule.rows.len()).sum();
        assert!(rows > 90, "{rows}");
        let groups = lines.iter().filter(|line| !line.starts_with(' ')).count();
        assert_eq!(lines.len(), groups + 3 * all.rules.len() + rows);
        assert_eq!(lines[0], "accounts:");
        assert_eq!(
            lines[1],
            "  accounts-as-declared (high; needs the declaration)"
        );
    }
}
