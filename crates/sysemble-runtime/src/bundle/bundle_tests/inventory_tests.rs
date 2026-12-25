//! The software inventory in the report, in `verdict.json` and for the
//! reader's check (design 0036).

use super::*;
use crate::inventory::parse::{self, Package};

const CHECK: &str = "apiVersion: sysemble.dev/check/v1\ntarget: target.yaml\nsteps:\n  - boot: {}\n  - sbom: {expect: {absent: [telnetd]}}\n";

fn packages(list: &[(&str, &str)]) -> Vec<Package> {
    list.iter()
        .map(|(name, version)| Package {
            kind: "deb",
            name: name.to_string(),
            version: version.to_string(),
            epoch: None,
            arch: Some("arm64".to_string()),
        })
        .collect()
}

fn seal(home: &Home, job: &str, list: &[(&str, &str)], verdict: Verdict) -> String {
    let os = parse::os_release(b"ID=debian\nPRETTY_NAME=\"Debian <12>\"\n");
    let (document, components) = crate::inventory::cyclonedx::document(Some(&os), &packages(list));
    let document = String::from_utf8(document).unwrap();
    let mut steps = usual(verdict);
    steps[1] = step(
        2,
        StepKind::Sbom,
        json!({"expect": {"absent": ["telnetd"]}}),
        verdict,
    );
    steps[1].sbom = serde_json::from_value(json!({
        "file": "sbom.cdx.json", "sha256": bundle::sha256_hex(document.as_bytes()),
        "components": components, "os": "Debian <12>", "via": "checker",
        "sources": [{"name": "dpkg", "packages": components, "left_out": 4,
            "query": "dpkg-query -W", "output_sha256": "0".repeat(64)}],
        "statement": sysemble_api::SBOM_STATEMENT,
    }))
    .unwrap();
    home.seal_with(job, CHECK, steps, &[("sbom.cdx.json", document)])
}

fn pair_of<'a>(before: &'a str, after: &'a str) -> impl Fn(&str, Value) -> Option<Value> + 'a {
    move |method, _| {
        (method == "job.status").then(|| {
            json!({"kind": "verify.compare", "result": {
                "base": {"evidence": before, "result": "fail"},
                "head": {"evidence": after, "result": "pass"}, "effect": "caused"}})
        })
    }
}

#[test]
fn a_pair_with_two_inventories_shows_what_is_different() {
    let home = Home::new();
    let before = seal(
        &home,
        "jcompare001",
        &[("telnetd", "0.17"), ("openssl", "3.0.11"), ("bash", "5.2")],
        Verdict::Fail,
    );
    let after = seal(
        &home,
        "jcompare001",
        &[("openssl", "3.0.15"), ("bash", "5.2"), ("nftables", "1.0")],
        Verdict::Pass,
    );
    let ask = pair_of(&before, &after);
    for (lang, title, counted, limits) in [
        (
            "en",
            "Installed software, before and after",
            "1 packages added, 1 removed, 1 in another version, 1 the same.",
            "Files copied in by hand",
        ),
        (
            "zh",
            "已装的软件，之前与之后",
            "多了 1 个软件包，少了 1 个，换了版本的 1 个，相同的 1 个。",
            "手工拷进去的文件",
        ),
        (
            "es",
            "Software instalado, antes y después",
            "1 paquetes añadidos, 1 eliminados, 1 con otra versión, 1 iguales.",
            "Los archivos copiados a mano",
        ),
    ] {
        home.export_with(json!({"id": after, "out": lang, "lang": lang}), None, &ask)
            .unwrap();
        assert!(bundle::check(&home.root.join(lang), None).holds());
        let page = home.read(&format!("{lang}/report.html"));
        for words in [
            title,
            counted,
            limits,
            "Debian &lt;12&gt;",
            "evidence/sbom.cdx.json",
        ] {
            assert!(page.contains(words), "{lang}: {words}");
        }
        assert!(page.contains(
            "<tr><td><code>openssl (arm64)</code></td><td><code>3.0.11</code></td><td><code>3.0.15</code></td></tr>"
        ));
        for key in ["sbom.", "step.", "pair.", "{names}", "{added}"] {
            assert!(!page.contains(&format!(">{key}")), "{lang}: {key}");
        }
        let style = page.find("</style>").unwrap();
        elements(
            &format!("<html><head>{}", &page[style + 8..]),
            &["meta", "br"],
        );
    }
    let verdict = home.json("en/verdict.json");
    let difference = &verdict["sbom_diff"][0]["difference"];
    assert_eq!(difference["added"][0]["name"], "nftables");
    assert_eq!(difference["base"]["evidence"], before.as_str());
    let step = &verdict["runs"][0]["steps"][1];
    assert_eq!(step["sbom"]["components"], 3);
    assert!(step["files"]
        .as_array()
        .unwrap()
        .contains(&json!("evidence/sbom.cdx.json")));

    // The other side of the pair says the same.
    home.export_with(json!({"id": before, "out": "base"}), None, &ask)
        .unwrap();
    assert_eq!(
        home.json("base/verdict.json")["sbom_diff"],
        verdict["sbom_diff"]
    );
}

#[test]
fn without_a_second_inventory_nothing_is_compared() {
    let home = Home::new();
    let plain = home.seal("jplain00001", CHECK, usual(Verdict::Fail));
    let after = seal(&home, "jcompare001", &[("bash", "5.2")], Verdict::Pass);
    // No pair: the inventory, and no comparison.
    home.export(json!({"id": after, "out": "alone"})).unwrap();
    let page = home.read("alone/report.html");
    assert!(page.contains("Software in the judged system"));
    assert!(!page.contains("Installed software, before and after"));
    assert_eq!(home.json("alone/verdict.json")["sbom_diff"], Value::Null);
    // A pair of which one side has none.
    let ask = pair_of(&plain, &after);
    home.export_with(json!({"id": after, "out": "half"}), None, &ask)
        .unwrap();
    assert!(home
        .read("half/report.html")
        .contains("Not both verdicts have a list of the installed software"));
    // No inventory at all: nothing about it.
    home.export(json!({"id": plain, "out": "none"})).unwrap();
    let page = home.read("none/report.html");
    assert!(!page.contains("Software in the judged system") && !page.contains("CycloneDX"));
}

#[test]
fn a_long_difference_is_cut_in_the_page_and_whole_beside_it() {
    let home = Home::new();
    let many: Vec<(String, &str)> = (0..620).map(|n| (format!("p{n}"), "1")).collect();
    let many: Vec<(&str, &str)> = many.iter().map(|(name, v)| (name.as_str(), *v)).collect();
    let before = seal(&home, "jcompare001", &[("bash", "5.2")], Verdict::Fail);
    let after = seal(&home, "jcompare001", &many, Verdict::Pass);
    home.export_with(
        json!({"id": after, "out": "out"}),
        None,
        &pair_of(&before, &after),
    )
    .unwrap();
    assert!(home
        .read("out/report.html")
        .contains("121 more are not shown here"));
    let added = home.json("out/verdict.json")["sbom_diff"][0]["difference"]["added"].clone();
    assert_eq!(added.as_array().unwrap().len(), 620);
}

#[test]
fn a_changed_inventory_is_found_by_the_reader_and_a_masked_one_is_explained() {
    let home = Home::new();
    let id = seal(&home, "jcompare001", &[("bash", "5.2")], Verdict::Pass);
    home.export(json!({"id": id, "out": "out"})).unwrap();
    let file = home.root.join("out/evidence/sbom.cdx.json");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.replace("5.2", "5.3")).unwrap();
    let report = bundle::check(&home.root.join("out"), None);
    assert!(!report.holds());
    assert!(report
        .render(bundle::Lang::En)
        .contains("evidence/sbom.cdx.json is not the file"));

    // A credential whose value is a version somewhere: the file is not the
    // one the step made, and the evidence says why.
    let masker = Arc::new(Masker::new());
    masker.set(&[("gh".to_string(), b"9.8.7-secret".to_vec())]);
    home.store.set_masker(masker);
    let masked = seal(
        &home,
        "jmasked0001",
        &[("bash", "9.8.7-secret")],
        Verdict::Pass,
    );
    home.export(json!({"id": masked, "out": "masked"})).unwrap();
    let text = home.read("masked/evidence/sbom.cdx.json");
    assert!(!text.contains("9.8.7-secret"));
    crate::inventory::diff::sbom_diff(
        &home.store,
        &home.oplog,
        &serde_json::from_value(json!({"base": id, "head": masked})).unwrap(),
    )
    .unwrap();
}
