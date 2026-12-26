//! One definition of each kind, as OpenSCAP writes them.

use super::*;

/// A result data stream with one definition for each rule in `RESULTS`.
fn arf() -> String {
    let rule = |id: &str, title: &str, references: &str| {
        format!(
            r#"<x:Rule id="{RULE_PREFIX}{id}" severity="high"><x:title>{title}</x:title>
            <x:description>not <html:b>the title</html:b></x:description>{references}</x:Rule>"#
        )
    };
    let rules = [
        rule(
            "one_root",
            "Only root\n      is &lt;0&gt;",
            r#"<x:reference href="https://www.cisecurity.org/controls/">4</x:reference>
            <x:reference href="http://nvlpubs.nist.gov/nistpubs/SpecialPublications/NIST.SP.800-53r4.pdf">AC-6(5)</x:reference>
            <x:reference href="https://docs-prv.pcisecuritystandards.org/PCI%20DSS/Standard/PCI-DSS-v4_0.pdf">2.2.6</x:reference>"#,
        ),
        rule("forward_off", "Forwarding is off", ""),
    ]
    .concat();
    let parts = r#"
        <ind:textfilecontent54_test id="tst:file"><ind:object object_ref="obj:passwd"/></ind:textfilecontent54_test>
        <ind:textfilecontent54_object id="obj:passwd"><ind:filepath>/etc/passwd</ind:filepath></ind:textfilecontent54_object>
        <unix:sysctl_test id="tst:sysctl"><unix:object object_ref="obj:sysctl"/></unix:sysctl_test>
        <unix:file_test id="tst:path"><unix:object object_ref="obj:path"/></unix:file_test>
        <unix:file_object id="obj:path"><unix:path var_ref="var:path"/><filter action="include">ste:mode</filter></unix:file_object>
        <local_variable id="var:path"><split><object_component object_ref="obj:env"/></split></local_variable>
        <ind:environmentvariable58_object id="obj:env"><ind:name>PATH</ind:name></ind:environmentvariable58_object>
        <ind:textfilecontent54_test id="tst:cmdline"><ind:object object_ref="obj:both"/></ind:textfilecontent54_test>
        <ind:textfilecontent54_object id="obj:both"><set><object_reference>obj:cmdline</object_reference></set></ind:textfilecontent54_object>
        <ind:textfilecontent54_object id="obj:cmdline"><ind:filepath operation="pattern match">^\/proc\/cmdline$</ind:filepath></ind:textfilecontent54_object>
        <linux:partition_test id="tst:shm"><linux:object object_ref="obj:shm"/></linux:partition_test>
        <linux:partition_object id="obj:shm"><linux:mount_point>/dev/shm</linux:mount_point></linux:partition_object>
        <linux:partition_test id="tst:home"><linux:object object_ref="obj:home"/></linux:partition_test>
        <linux:partition_object id="obj:home"><linux:mount_point>/home</linux:mount_point></linux:partition_object>
        <unix:file_test id="tst:round"><unix:object object_ref="obj:round"/></unix:file_test>
        <unix:file_object id="obj:round"><unix:path var_ref="var:round"/></unix:file_object>
        <local_variable id="var:round"><object_component object_ref="obj:round"/></local_variable>"#;
    let mut definitions = String::new();
    let mut results = String::new();
    for (id, result, criteria, _) in RESULTS {
        definitions.push_str(&format!(
            r#"<definition definition_id="def:{id}" result="true">{criteria}</definition>"#
        ));
        let check = match criteria.is_empty() {
            true => String::new(),
            false => format!(r#"<check><check-content-ref name="def:{id}" href="o"/></check>"#),
        };
        results.push_str(&format!(
            r#"<rule-result idref="{RULE_PREFIX}{id}" severity="medium"><result>{result}</result>{check}</rule-result>"#
        ));
    }
    format!(
        r#"<?xml version="1.0"?><arf><x:Benchmark>
        <x:Profile id="p"><x:title>A profile</x:title></x:Profile>{rules}</x:Benchmark>
        <oval_definitions><definitions><definition id="def:one_root" class="compliance">
          <criteria><criterion test_ref="tst:sysctl"/></criteria></definition></definitions>
        {parts}</oval_definitions>
        <oval_results><definitions>{definitions}</definitions></oval_results>
        <TestResult>{results}</TestResult></arf>"#
    )
}

/// A rule, what OpenSCAP says of it, how its definition came out, and
/// what that is worth.
const RESULTS: &[(&str, &str, &str, Option<Outcome>)] = &[
    (
        "one_root",
        "pass",
        r#"<criteria><criterion test_ref="tst:file" result="true"/></criteria>"#,
        Some(Outcome::Pass),
    ),
    // The setting in the file is right; whether it is in force, nobody
    // knows.
    (
        "forward_off",
        "fail",
        r#"<criteria operator="AND"><criterion test_ref="tst:file" result="true"/>
           <criterion test_ref="tst:sysctl" result="false"/></criteria>"#,
        Some(Outcome::NotAnswered),
    ),
    // Wrong in the file is wrong.
    (
        "forward_wrong",
        "fail",
        r#"<criteria operator="AND"><criterion test_ref="tst:file" result="false"/>
           <criterion test_ref="tst:sysctl" result="false"/></criteria>"#,
        Some(Outcome::Fail),
    ),
    // One way is enough, and it is there.
    (
        "either",
        "pass",
        r#"<criteria operator="OR"><criterion test_ref="tst:sysctl" result="not applicable"/>
           <criteria negate="true"><criterion test_ref="tst:file" result="false"/></criteria></criteria>"#,
        Some(Outcome::Pass),
    ),
    // No bad directory in the `PATH` of no process.
    (
        "path_dirs",
        "pass",
        r#"<criteria><criterion test_ref="tst:path" result="true"/></criteria>"#,
        Some(Outcome::NotAnswered),
    ),
    (
        "boot_option",
        "fail",
        r#"<criteria><criterion test_ref="tst:cmdline" result="false"/></criteria>"#,
        Some(Outcome::NotAnswered),
    ),
    (
        "shm",
        "fail",
        r#"<criteria><criterion test_ref="tst:shm" result="false"/></criteria>"#,
        Some(Outcome::NotAnswered),
    ),
    (
        "home",
        "fail",
        r#"<criteria><criterion test_ref="tst:home" result="false"/></criteria>"#,
        Some(Outcome::Fail),
    ),
    // By way of another definition, turned round.
    (
        "by_way",
        "fail",
        r#"<criteria><extend_definition definition_ref="def:shm" negate="true"/></criteria>"#,
        Some(Outcome::NotAnswered),
    ),
    (
        "by_way_known",
        "fail",
        r#"<criteria><extend_definition definition_ref="def:one_root" negate="true"/></criteria>"#,
        Some(Outcome::Fail),
    ),
    // In a circle, both ways.
    (
        "circle",
        "pass",
        r#"<criteria><extend_definition definition_ref="def:circle"/></criteria>"#,
        Some(Outcome::NotAnswered),
    ),
    (
        "round",
        "pass",
        r#"<criteria><criterion test_ref="tst:round" result="true"/></criteria>"#,
        Some(Outcome::Pass),
    ),
    (
        "no_kernel",
        "notapplicable",
        "",
        Some(Outcome::NotApplicable),
    ),
    (
        "no_database",
        "notapplicable",
        r#"<criteria><criterion test_ref="tst:file" result="not applicable"/></criteria>"#,
        Some(Outcome::NotAnswered),
    ),
    (
        "only_a_script",
        "notchecked",
        "",
        Some(Outcome::NotAnswered),
    ),
    ("another_profile", "notselected", "", None),
];

#[test]
fn a_result_stands_only_when_a_disk_can_give_it() {
    let results = read(&arf()).unwrap();
    let expected: Vec<(&str, Outcome)> = RESULTS
        .iter()
        .filter_map(|(id, _, _, outcome)| Some((*id, (*outcome)?)))
        .collect();
    let got: Vec<(&str, Outcome)> = results
        .iter()
        .map(|result| (result.id.as_str(), result.outcome))
        .collect();
    assert_eq!(got, expected);
    assert!(results
        .iter()
        .all(|result| result.exam == Exam::NotExamined));
}

#[test]
fn a_rule_comes_with_its_title_and_the_requirements_with_a_version() {
    let results = read(&arf()).unwrap();
    assert_eq!(results[0].title, "Only root is <0>");
    assert_eq!(results[0].severity, "medium", "as the profile has it");
    assert_eq!(
        results[0].references,
        ["NIST SP 800-53: AC-6(5)", "PCI DSS v4.0: 2.2.6"]
    );
    assert!(results[1].references.is_empty());
}

#[test]
fn half_a_file_is_an_error_and_never_fewer_results() {
    let whole = arf();
    for end in (0..whole.len()).step_by(7) {
        assert!(read(&whole[..end]).is_err(), "{end}");
    }
    let middle = whole.rfind("<rule-result").unwrap();
    assert!(read(&whole[..middle])
        .unwrap_err()
        .contains("in the middle"));
    assert!(read("<arf/>").unwrap_err().contains("no results"));
}

#[test]
fn the_operators_are_those_of_oval() {
    use Truth::{No, Open, Silent, Yes};
    for (operator, all, result) in [
        ("AND", vec![Yes, Yes, Silent], Yes),
        ("AND", vec![Yes, Open], Open),
        ("AND", vec![No, Open], No),
        ("", vec![Yes, No], No),
        ("OR", vec![No, Yes, Open], Yes),
        ("OR", vec![No, Open], Open),
        ("OR", vec![No, Silent], No),
        ("ONE", vec![Yes, No, Silent], Yes),
        ("ONE", vec![Yes, Yes, Open], No),
        ("ONE", vec![Yes, Open], Open),
        ("ONE", vec![No, No], No),
        ("XOR", vec![Yes, Yes, Yes], Yes),
        ("XOR", vec![Yes, Yes], No),
        ("XOR", vec![Yes, Open], Open),
        ("OR", vec![Silent], Silent),
        ("AND", vec![], Silent),
    ] {
        assert_eq!(together(operator, &all), result, "{operator} {all:?}");
    }
}
