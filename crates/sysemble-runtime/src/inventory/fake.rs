//! A system that answers the inventory's queries from text, for tests on
//! the stand-in targets: the commands and what each prints.

use sysemble_verify::sha256_hex;

use super::queries::{self, Place, MANAGERS, PAGE_BYTES};

/// `lists` are the package managers that are there, by name, with the lines
/// each prints.
pub fn answers(os_release: Option<&str>, lists: &[(&str, &str)]) -> Vec<(String, Vec<u8>)> {
    let place = Place::default();
    let mut survey = "sysemble-inventory-begin\n".to_string();
    let mut answers = Vec::new();
    for manager in MANAGERS {
        let Some((name, list)) = lists.iter().find(|(name, _)| *name == manager.name) else {
            survey.push_str(&format!("source {} absent\n", manager.name));
            continue;
        };
        let output = format!("{list}sysemble-inventory-exit 0\n").into_bytes();
        survey.push_str(&format!("source {name} there {}  -\n", sha256_hex(&output)));
        // One page more than there is, which is empty.
        for page in 0..=output.len() / PAGE_BYTES {
            let from = (page * PAGE_BYTES).min(output.len());
            let to = (from + PAGE_BYTES).min(output.len());
            let mut printed = b"sysemble-inventory-begin\n".to_vec();
            printed.extend_from_slice(&output[from..to]);
            answers.push((queries::page(&place, manager, page), printed));
        }
    }
    match os_release {
        Some(text) => survey.push_str(&format!("os-release there\n{text}")),
        None => survey.push_str("os-release absent\n"),
    }
    answers.insert(0, (queries::survey(&place), survey.into_bytes()));
    answers
}
