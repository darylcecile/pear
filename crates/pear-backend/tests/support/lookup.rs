use super::*;
use pear_core::{SourceFile, contracts::ModuleUnit};

#[test]
fn direct_wrappers_retain_runtime_families_and_forward_fresh_results() {
    let source = SourceFile::new(
        "lookup.pr",
        include_str!("../../../../benchmarks/data_operations.pr"),
    );
    let program = pear_parser::parse(&source).unwrap();
    let checked = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let mut lowered = lower(&checked, false).unwrap();
    for name in ["std.json.parse", "String.split", "String.to_nat"] {
        let source = &lowered.functions[name].source;
        assert!(source.contains("out=pear_builtin("), "{source}");
        assert!(!source.contains("pear_clone("), "{source}");
    }
    for (name, entry, family) in [
        ("std.json.field_at", "pear_json_lookup", "FAMILY_JSON"),
        ("std.json.item_at", "pear_json_lookup", "FAMILY_JSON"),
        ("std.json.int_at", "pear_json_lookup", "FAMILY_JSON"),
        ("std.json.string_at", "pear_json_lookup", "FAMILY_JSON"),
        ("std.json.emit_at", "pear_json_lookup", "FAMILY_JSON"),
        ("std.builder.append", "pear_builder_op", "FAMILY_BUILDER"),
        ("std.builder.to_text", "pear_builder_op", "FAMILY_BUILDER"),
        ("std.data.get", "pear_data_op", "FAMILY_DATA"),
        ("std.data.text", "pear_data_op", "FAMILY_DATA"),
    ] {
        let wrapper = lowered.functions.remove(name).unwrap();
        let source = &wrapper.source;
        assert!(source.contains(entry), "{source}");
        if name != "std.builder.append" {
            assert!(source.contains(&format!("out={entry}(")), "{source}");
            assert!(!source.contains("pear_clone("), "{source}");
            if name != "std.json.item_at" {
                assert!(!source.contains("pear_frame_new("), "{source}");
            }
        }
        // No other wrapper can keep this runtime family alive.
        let mut isolated = Lowered {
            functions: BTreeMap::from([("__pear_entry".into(), wrapper)]),
            dependencies: BTreeMap::new(),
        };
        assert_eq!(isolated.prune(), family);
    }
}
