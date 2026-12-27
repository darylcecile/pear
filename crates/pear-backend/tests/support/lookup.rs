use super::*;
use pear_core::{SourceFile, contracts::ModuleUnit};

#[test]
fn cursor_wrappers_forward_owned_results_and_retain_json_without_dispatch_names() {
    let source = SourceFile::new(
        "lookup.pr",
        include_str!("../../../../benchmarks/json_lookup.pr"),
    );
    let program = pear_parser::parse(&source).unwrap();
    let checked = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let mut lowered = lower(&checked, false).unwrap();
    for name in ["std.json.field_at", "std.json.item_at"] {
        let wrapper = lowered.functions.remove(name).unwrap();
        let source = &wrapper.source;
        assert!(source.contains("out=pear_json_lookup("), "{source}");
        assert!(!source.contains("pear_clone("), "{source}");
        if name == "std.json.field_at" {
            assert!(!source.contains("pear_frame_new("), "{source}");
        }
        // Do not let document creation or another wrapper keep JSON alive.
        let mut isolated = Lowered {
            functions: BTreeMap::from([("__pear_entry".into(), wrapper)]),
            dependencies: BTreeMap::new(),
        };
        assert_eq!(isolated.prune(), "FAMILY_JSON");
    }
}
