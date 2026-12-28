use super::*;
use pear_core::{SourceFile, contracts::ModuleUnit};

#[test]
fn scalar_records_use_no_boxed_storage_in_direct_loops() {
    let source = SourceFile::new(
        "records.pr",
        r#"
struct Size(cols: Nat, rows: Nat)
prototype Size { fn area() -> Nat { cols * self.rows } }
class Point { construct(x: Nat, y: Nat) {} }
fn larger(s: Size) -> Size { s with { cols: s.cols + 1 } }
fn shift(p: Point) -> Point { p with { x: p.x + 1 } }
fn total(n: Nat) -> Nat {
  var s = Size(n, 2)
  var p = Point(n, 3)
  repeat n { s = larger(s); p = shift(p) }
  let sizes: List[Size] = [s, Size(p.x, p.y)]
  var sum = sizes[1].area() + len(sizes)
  for size in sizes { sum += size.area() }
  sum
}
log(total(3))
"#,
    );
    let program = pear_parser::parse(&source).unwrap();
    let checked = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    for lazy in [false, true] {
        let lowered = lower(&checked, lazy).unwrap();
        for name in ["Size", "Size.area", "Point", "shift", "larger", "total"] {
            let function = &lowered.functions[&format!("__main__.{name}")];
            let wrapper = format!("PearValue *{}(PearContext *ctx", function.symbol);
            let (direct, _) = function.source.split_once(&wrapper).unwrap();
            assert!(
                !direct.contains("pear_frame_new(") && !direct.contains("pear_box"),
                "{name}: {direct}"
            );
        }
    }
}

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
