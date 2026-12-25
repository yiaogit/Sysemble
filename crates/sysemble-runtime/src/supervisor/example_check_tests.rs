//! The example checks the repository ships (`checks/examples/`) are ones
//! the runtime takes.

use std::path::Path;

use super::checks::parse_check;
use super::peers::{peer_step_refusal, PeerGate};
use crate::target::service::parse_definition;

#[test]
fn the_inventory_example_can_be_run_and_can_pass() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |path: &str| std::fs::read(root.join(path)).expect(path);
    let definition = parse_check(&read("checks/examples/inventory/check.yaml")).unwrap();
    let target = parse_definition(&read(definition.v1_target().unwrap())).unwrap();
    assert_eq!(definition.problems(&target), Vec::<String>::new());
    assert!(definition.has_assert());
    assert!(crate::inventory::wanted_by(&definition));
    for gate in [PeerGate::CheckRun, PeerGate::VerifyRun] {
        assert!(peer_step_refusal(gate, &definition, &target, false).is_none());
    }
    // Each language says what is not in an inventory.
    for (name, words) in [
        ("README.md", "files copied in by hand"),
        ("README.zh.md", "手工拷进去的文件"),
        ("README.es.md", "los archivos copiados a mano"),
    ] {
        let text = read(&format!("checks/examples/inventory/{name}"));
        assert!(String::from_utf8(text).unwrap().contains(words), "{name}");
    }
}
