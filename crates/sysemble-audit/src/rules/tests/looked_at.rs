//! A pass over nothing is none: each says how many things it looked at, and a
//! rule that does not apply says where it looked for what it is about.

use super::*;

/// What is wrong with the answers in this respect.
fn wrong(rules: &[RuleResult]) -> Vec<String> {
    let mut wrong = Vec::new();
    for rule in rules {
        let count = rule.looked_at.as_ref().map_or(0, |looked| looked.count);
        let note = rule.note.as_deref().unwrap_or_default();
        let fine = match rule.outcome {
            Outcome::Pass => count > 0 || !rule.held.is_empty(),
            Outcome::NotApplicable => note.contains("`/") || note.contains("no declaration"),
            _ => true,
        };
        if !fine {
            wrong.push(format!("{} {:?} {count} {note}", rule.id, rule.outcome));
        }
    }
    wrong
}

#[test]
fn every_pass_says_how_many_it_looked_at() {
    let little = good();
    let system = declared();
    assert_eq!(wrong(&little.look(Some(&system))), Vec::<String>::new());
    assert_eq!(wrong(&little.look(None)), Vec::<String>::new());
    let rules = little.look(Some(&system));
    let looked = of(&rules, "one-root-account").looked_at.clone().unwrap();
    assert_eq!((looked.count, &looked.of[..]), (2, "accounts"));
    let looked = of(&rules, "init-can-start").looked_at.clone().unwrap();
    assert_eq!((looked.count, &looked.of[..]), (1, "program"));
    // Rows say it themselves.
    let little = with_ssh("PermitRootLogin no\n");
    let rules = little.look(Some(&system));
    assert_eq!(wrong(&rules), Vec::<String>::new());
    assert_eq!(of(&rules, "ssh-server-settings").looked_at, None);
}

/// The same of a real system, when somebody names the root of one.
#[test]
fn so_it_is_on_a_real_system() {
    let Ok(root) = std::env::var("SYSEMBLE_AUDIT_ROOT") else {
        return;
    };
    let look = crate::look::Look {
        root: std::path::Path::new(&root),
        system: None,
        partitions: &[],
        partition_ids: &[],
        beside: &[],
    };
    assert_eq!(wrong(&crate::look(&look).rules), Vec::<String>::new());
}
