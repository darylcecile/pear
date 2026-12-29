use super::*;
use crate::llvm::{Context, Machine};
use llvm_sys::core::{LLVMDisposeMessage, LLVMGetNamedFunction, LLVMPrintValueToString};
use pear_core::{
    SourceFile,
    contracts::{BuildOptions, ModuleUnit, Target},
};
use std::ffi::{CStr, CString};

fn direct_ir(function: &Function, lazy: bool) -> String {
    let context = Context::new();
    let machine = Machine::new(&BuildOptions {
        target: if lazy { Target::Jit } else { Target::Native },
        optimize: 1,
        ..Default::default()
    })
    .unwrap();
    let module = machine.module(&context, &function.name).unwrap();
    unsafe { function.emit(module.raw, false, Part::Full).unwrap() };
    machine.optimize(&module).unwrap();
    let symbol = CString::new(format!("{}_d", function.symbol)).unwrap();
    unsafe {
        let direct = LLVMGetNamedFunction(module.raw, symbol.as_ptr());
        assert!(
            !direct.is_null(),
            "missing direct entry for {}",
            function.name
        );
        let message = LLVMPrintValueToString(direct);
        let ir = CStr::from_ptr(message).to_string_lossy().into_owned();
        LLVMDisposeMessage(message);
        ir
    }
}

fn assert_forwarded(function: &Function, ir: &str, entry: &str) {
    use super::ir::{Arg::Slot, Op, Terminator};
    let blocks = &function.direct.blocks;
    let operations = || blocks.iter().flat_map(|block| &block.ops);
    let result = operations()
        .find_map(|op| match op {
            Op::Call { name, dst, .. } if name == entry => *dst,
            _ => None,
        })
        .unwrap();
    let returned = blocks
        .iter()
        .find_map(|block| match block.term {
            Terminator::Return(Slot(slot)) => Some(slot),
            _ => None,
        })
        .unwrap();
    assert!(
        operations().any(|op| matches!(op,
            Op::Set { dst, value: Slot(value) } if *dst == returned && *value == result
        )),
        "{ir}"
    );
    assert!(ir.contains(&format!("call ptr @{entry}(")), "{ir}");
    assert!(!ir.contains("@pear_clone("), "{ir}");
}

#[test]
fn task_blocks_require_live_owners_and_compatible_poll_results() {
    use super::ir::{CTX, Graph, Terminator, Ty};

    let graph = || Graph::new(vec![Ty::Ptr], Ty::Ptr, Default::default());
    let rejects = |mut g: Graph, message: &str| {
        g.end(Terminator::Return(Arg::Null));
        let diagnostic = &g.finish().unwrap_err()[0];
        assert!(diagnostic.message.contains(message), "{diagnostic}");
    };
    let mut g = graph();
    let group = g.ptr("pear_scope_enter", vec![CTX]);
    g.ptr("pear_scope_leave", vec![CTX, group.clone()]);
    g.ptr("pear_scope_leave", vec![CTX, group]);
    rejects(g, "uninitialized or moved slot");

    let mut g = graph();
    let provider = g.ptr(
        "pear_provide",
        vec![CTX, Arg::Str("Files".into()), Arg::Null],
    );
    g.void("pear_frame_free", vec![provider]);
    rejects(g, "expected pear_end_provide");

    let mut g = graph();
    let Arg::Slot(frame) = g.ptr("pear_frame_new", vec![CTX]) else {
        unreachable!()
    };
    g.set(frame, Arg::Null);
    rejects(g, "before pear_frame_free");

    let mut g = graph();
    g.void("pear_frame_new", vec![CTX]);
    rejects(g, "missing destination for pear_frame_new");

    let mut g = graph();
    g.ptr("pear_await", vec![CTX, Arg::Param(1)]);
    rejects(g, "invalid slot or parameter");

    let mut g = graph();
    g.int("pear_await", vec![CTX, Arg::Null]);
    rejects(g, "incompatible operands");

    let mut g = graph();
    let record = g.saved(Arg::Zero(Ty::Record(1)));
    g.extract(Ty::Scalar, Arg::Slot(record), &[0, 1]);
    rejects(g, "incompatible operands");
}

#[test]
fn task_entries_reject_incompatible_calling_conventions() {
    let source = SourceFile::new(
        "resume.pr",
        "fn value() -> Nat { 7 }\nfn read() -> Nat { value() }\nlog(await async read())",
    );
    let program = pear_parser::parse(&source).unwrap();
    let checked = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(checked.is_ok(), "{:?}", checked.diagnostics);
    let mut lowered = lower(&checked, false).unwrap();
    let mut function = lowered.functions.remove("__main__.read").unwrap();
    let context = Context::new();
    let machine = Machine::new(&BuildOptions::default()).unwrap();
    for (body, message) in [
        (function.direct.clone(), "invalid resume ABI"),
        (function.wrapper.clone(), "direct call in task entry"),
    ] {
        function.resume = Some(body);
        let module = machine.module(&context, &function.name).unwrap();
        let diagnostic = &unsafe { function.emit(module.raw, false, Part::Full) }.unwrap_err()[0];
        assert!(diagnostic.message.contains(message), "{diagnostic}");
    }

    // A caller compiled against the old signature must not call a changed callee.
    let module = machine.module(&context, "changed-signature").unwrap();
    function.resume = None;
    unsafe { function.emit(module.raw, false, Part::Full) }.unwrap();
    let callee = lowered.functions.get_mut("__main__.value").unwrap();
    callee.direct.params.push(ir::Ty::Scalar);
    let adapter = machine.module(&context, "separate-wrapper").unwrap();
    for (module, part) in [(module, Part::Full), (adapter, Part::Wrapper)] {
        let diagnostic = &unsafe { callee.emit(module.raw, false, part) }.unwrap_err()[0];
        assert!(
            diagnostic.message.contains("inconsistent call ABI"),
            "{diagnostic}"
        );
    }
}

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
fn with_callback() -> Nat {
  let read = fn() -> Nat { await async total(1) }
  read()
}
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
        assert_eq!(
            lowered.functions["__main__.with_callback"].direct.result,
            ir::Ty::Scalar
        );
        for name in ["Size", "Size.area", "Point", "shift", "larger", "total"] {
            let function = &lowered.functions[&format!("__main__.{name}")];
            let direct = direct_ir(function, lazy);
            assert!(
                !direct.contains("@pear_frame_new(")
                    && !direct.contains("@pear_ir_box(")
                    && !direct.contains("@pear_box"),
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
        let function = &lowered.functions[name];
        assert_forwarded(function, &direct_ir(function, false), "pear_builtin");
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
        let source = direct_ir(&wrapper, false);
        assert!(source.contains(&format!("@{entry}(")), "{source}");
        if name != "std.builder.append" {
            assert_forwarded(&wrapper, &source, entry);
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
