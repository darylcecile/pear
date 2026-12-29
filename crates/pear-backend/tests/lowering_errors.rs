use pear_core::{
    SourceFile,
    ast::*,
    contracts::{CheckedProgram, ModuleUnit},
};
use std::collections::BTreeMap;

fn checked(text: &str) -> CheckedProgram {
    let source = SourceFile::new("stale-checked-program.pr", text);
    let program = pear_parser::parse(&source).unwrap();
    let checked = pear_checker::check(ModuleUnit { source, program }, BTreeMap::new());
    assert!(checked.is_ok(), "{text}\n{:#?}", checked.diagnostics);
    checked
}

fn expression(program: &mut CheckedProgram) -> &mut Expr {
    let StmtKind::Expression(expression) =
        &mut program.entry.program.statements.last_mut().unwrap().kind
    else {
        panic!("expression fixture")
    };
    expression
}

fn fails(program: &CheckedProgram, message: &str) {
    let result = pear_core::contracts::CheckResult {
        program: program.clone(),
        proofs: vec![],
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    };
    let options = pear_core::contracts::BuildOptions::default();
    for errors in [
        pear_backend::compile(&result, &options).err(),
        pear_backend::run(&result, &[], &options).err(),
    ] {
        let errors = errors.expect("inconsistent checked metadata must fail lowering");
        assert!(
            errors.iter().any(|error| error.message.contains(message)),
            "{errors:#?}"
        );
    }
}

#[test]
fn stale_checked_metadata_never_guesses_missing_canonical_names() {
    let mut missing = checked("log(1)");
    let ExprKind::Call { callee, .. } = &expression(&mut missing).kind else {
        unreachable!()
    };
    let id = callee.id;
    missing.symbols.remove(&id);
    fails(&missing, "canonical symbol");
    let mut missing = checked("var n=1\nn=2");
    let StmtKind::Assignment { target, .. } = &missing.entry.program.statements[1].kind else {
        unreachable!()
    };
    let id = target.id;
    missing.symbols.remove(&id);
    fails(&missing, "assignment");
    let mut missing = checked("prototype String {fn number()->Int {4}}");
    let id = missing.entry.program.statements[0].id;
    missing.symbols.remove(&id);
    fails(&missing, "canonical target");
    let mut missing = checked(
        "effect E {fn read()->Int}\nclass P {fn read()->Int {1}}\nprovide E=P() {log(E.read())}",
    );
    let id = missing.entry.program.statements.last().unwrap().id;
    missing.symbols.remove(&id);
    fails(&missing, "canonical effect");
    let mut missing = checked("fn f() {}\nf()");
    let StmtKind::Function(function) = &mut missing.entry.program.statements[0].kind else {
        unreachable!()
    };
    function.body = None;
    fails(&missing, "no implementation");
    let mut missing = checked("log(1)");
    let ExprKind::Call { callee, .. } = &expression(&mut missing).kind else {
        unreachable!()
    };
    let id = callee.id;
    missing.symbols.insert(id, "missing.storage".into());
    fails(&missing, "no checked storage");
    let mut missing = checked("let x=1\nlog(x)");
    for symbol in missing.symbols.values_mut() {
        if symbol == "__main__.x" {
            *symbol = "self.x".into();
        }
    }
    fails(&missing, "field has no receiver");
}

#[test]
fn stale_call_and_control_flow_shapes_return_diagnostics() {
    let mut invalid = checked("Ok(1)");
    let ExprKind::Call { arguments, .. } = &mut expression(&mut invalid).kind else {
        unreachable!()
    };
    arguments.clear();
    fails(&invalid, "one payload");
    let mut invalid = checked("fn f(x:Int) {}\nf(1)");
    let ExprKind::Call { arguments, .. } = &mut expression(&mut invalid).kind else {
        unreachable!()
    };
    arguments[0].label = Some("absent".into());
    fails(&invalid, "argument label");
    let mut invalid = checked("fn f(x:Int) {}\nf(1)");
    let ExprKind::Call { arguments, .. } = &mut expression(&mut invalid).kind else {
        unreachable!()
    };
    arguments.push(arguments[0].clone());
    fails(&invalid, "too many arguments");
    let mut invalid = checked("1<2");
    expression(&mut invalid).kind = ExprKind::CompareChain {
        operands: vec![],
        operators: vec![],
    };
    fails(&invalid, "empty comparison");
    for source in ["1<2", r#""a"<"b""#] {
        let mut invalid = checked(source);
        let ExprKind::CompareChain { operators, .. } = &mut expression(&mut invalid).kind else {
            unreachable!()
        };
        operators[0] = "??".into();
        fails(&invalid, "unknown checked operator ??");
    }
    let mut invalid = checked("1");
    let original = expression(&mut invalid).clone();
    expression(&mut invalid).kind = ExprKind::Spawn(Box::new(original));
    fails(&invalid, "function call");
    let mut invalid = checked("fn f() {}\nf()");
    let original = expression(&mut invalid).clone();
    expression(&mut invalid).kind = ExprKind::Spawn(Box::new(original));
    fails(&invalid, "outside a task scope");
    let mut invalid = checked("1");
    invalid.entry.program.statements[0].kind = StmtKind::Break;
    fails(&invalid, "outside a loop");
}

#[test]
fn unlowered_views_in_stale_checked_programs_return_diagnostics() {
    let mut invalid = checked("log(1)");
    let call = expression(&mut invalid).clone();
    expression(&mut invalid).kind = ExprKind::ViewBlock(Block::default());
    fails(&invalid, "view block reached the backend before lowering");
    invalid.entry.program.statements[0].kind = StmtKind::Widget {
        call,
        children: Block::default(),
    };
    fails(
        &invalid,
        "view statement reached the backend before lowering",
    );
}

#[test]
fn stale_binding_and_ownership_shapes_cannot_lower_unsafe_writes() {
    let mut invalid = checked("let n=1");
    let StmtKind::Binding { pattern, .. } = &mut invalid.entry.program.statements[0].kind else {
        unreachable!()
    };
    pattern.kind = PatternKind::Literal(Literal::Int(1));
    fails(&invalid, "only names and tuples");
    let mut invalid = checked("var n=1\nn=2");
    let StmtKind::Assignment { target, .. } = &mut invalid.entry.program.statements[1].kind else {
        unreachable!()
    };
    target.kind = ExprKind::Literal(Literal::Int(1));
    fails(&invalid, "assignment target");
    let mut invalid = checked("fn f(mut x:Int) {x=2}");
    invalid.functions.get_mut("__main__.f").unwrap().parameters[0].mode = Ownership::Ref;
    fails(&invalid, "borrowed local");
    let mut invalid = checked("fn f(mut x:String) {x=\"changed\"}");
    invalid.functions.get_mut("__main__.f").unwrap().parameters[0].mode = Ownership::Ref;
    fails(&invalid, "cannot assign borrowed local x");

    let mut invalid = checked("struct Size(n:Int)\nlet s=Size(1) with {n:2}");
    let StmtKind::Binding { value, .. } = &mut invalid.entry.program.statements[1].kind else {
        unreachable!()
    };
    let ExprKind::With { fields, .. } = &mut value.kind else {
        unreachable!()
    };
    fields[0].0 = "absent".into();
    fails(&invalid, "invalid record field");

    let mut invalid = checked("struct Size(n:Int)\nprototype Size {fn width()->Int {n}}");
    for symbol in invalid.symbols.values_mut() {
        if symbol == "self.n" {
            *symbol = "self.absent".into();
        }
    }
    fails(&invalid, "missing record field absent");
}

#[test]
fn nested_lowering_propagates_missing_metadata_without_partial_code() {
    let cases = [
        "let x=[marker()]",
        "let x={marker():1}",
        "let x={1:marker()}",
        "let x=[marker().to_string()]",
        "let x=[marker().to_string().bytes()[0]]",
        "let x=[\"a\".bytes()[len([marker()])]]",
        "let x=[try Ok(marker())]",
        "log(-marker())",
        "log(marker()+1)",
        "log(1+marker())",
        "log(marker().to_string()+\"!\")",
        "log(\"!\"+marker().to_string())",
        "log((marker()>0) and true)",
        "log(true and (marker()>0))",
        "log(marker()<2<3)",
        "log(0<marker()<3)",
        "log(marker().to_string()==\"a\")",
        "log(\"a\"==marker().to_string())",
        "class Box {construct(value:Int) {}}\nlog(Box(marker()).value)",
        "class Box {construct(value:Int) {}\nfn read()->Int {value}}\nBox(marker()).read()",
        "log([marker()][0])",
        "log([1][marker()])",
        "log({\"x\":1}[marker().to_string()])",
        "[marker()][0]",
        "class Box {construct(value:Int) {}}\nlet x=Box(marker()) with {value:2}",
        "class Box {construct(value:Int) {}}\nlet x=Box(1) with {value:marker()}",
        "log(try Ok(marker()))",
        "let x=if marker()>0 {1}else{2}",
        "let x=if true {marker()}else{-2}",
        "let x=if true {-1}else{marker()}",
        "let x=if marker()>0 {\"a\"}else{\"b\"}",
        "let x=if true {marker().to_string()}else{\"b\"}",
        "let x=if true {\"a\"}else{marker().to_string()}",
        "if true {let x=marker()}",
        "var items={\"a\":1}\nlet x=Ok(take items[marker().to_string()])",
        "var items=[1]\nfn consume(take n:Nat) {}\nconsume(take items[len([marker()])])",
        "let x=marker()",
        "prototype x=marker()",
        "var x:Int=1\nx=marker()",
        "var x:Int=1\nx+=marker()",
        "fn f() {var x:Int=1\nx=marker()}",
        "var x=\"\"\nx+=marker().to_string()",
        "var x=[1]\nx[len([marker()])]=2",
        "var x={\"a\":1}\nx[marker().to_string()]=2",
        "var x=[1]\nx[len([marker()])]+=2",
        "var x={\"a\":\"\"}\nx[marker().to_string()]+=\"b\"",
        "fn caller()->Int {return marker()}\ncaller()",
        "fn caller()->Int {marker()}\ncaller()",
        "fn caller()->Int {await async marker()}",
        "log(await async Ok(marker()))",
        "scope {let job=spawn Ok(marker())\nlog(await job)}",
        "fn consume(take n:Int) {}\nasync consume(take marker())",
        "fn apply(f:fn()->Int) -> Int {f()}\nasync apply(marker)",
        "class Box {construct(value:String) {}}\nlog(Box(marker().to_string()).value)",
        "class Box {construct(value:String) {}}\nlet b=Box(\"a\") with {value:marker().to_string()}",
        "class Box {construct(value:String) {}}\nlet b=Box(marker().to_string()) with {value:\"b\"}",
        "struct Size(n:Int)\nfn width(s:Size=Size(marker())) -> Int {s.n}",
        "struct Size(n:Int)\nfn size()->Size {return if true {Size(marker())} else {Size(1)}}",
        "struct Size(n:Int)\nfn resize() {var s=Size(0)\ns=Size(marker())}",
        "struct Size(n:Int)\nfn sizes() {let items=[Size(marker())]\nlog(items[0].n)}",
        "struct Size(n:Int)\nfor item in [Size(marker())] {log(item.n)}",
        "struct Size(n:Int)\nlog(len([Size(marker())]))",
        "struct Size(n:Int)\nlog([Size(1)][len([marker()])].n)",
        "struct Size(n:Int)\nSize(marker())",
        "struct Size(n:Int)\nfn pick()->Int {Size(marker()).n}",
        "fn caller()->String {return marker().to_string()}",
        "if marker()>0 {log(1)}",
        "if true {log(marker())}",
        "if true {log(1)}else{log(marker())}",
        "repeat marker() {log(1)}",
        "repeat 1 {log(marker())}",
        "while marker()>0 {break}",
        "while true {log(marker())\nbreak}",
        "for x in [marker()] {log(x)}",
        "for x in [1] {log(marker())}",
        "import std.data\nfor x in data.range(0,marker()) {log(x)}",
        "scope {log(marker())}",
        "effect E {fn read()->Int}\nclass P {construct(i:Int) {}\nfn read()->Int {i}}\nprovide E=P(marker()) {log(E.read())}",
        "effect E {fn read()->Int}\nclass P {fn read()->Int {1}}\nprovide E=P() {log(marker())}",
        "log(match marker() {1=>2;_=>3})",
        "log(match 1 {x if marker()>0=>2;_=>3})",
        "log(match 1 {x=>marker()})",
        "log(match marker().to_string() {_=>1})",
        "log(match 1 {_=>marker().to_string()})",
        "log(match Ok(marker()) {Ok(x)=>x;Err(_)=>-1})",
        "fn f()->Nat {let x=if marker()>0 {Ok(1)}else{Err(2)}\nmatch x {Ok(n)=>n;Err(n)=>n}}",
        "fn choose(x:Int=marker())->Int {x}\nlog(choose())",
        "fn choose(x:String=marker().to_string()) {log(x)}\nchoose()",
        "class Box {var x:Int=marker()}\nBox()",
        "class Box {construct() {log(marker())}}\nBox()",
        "type Positive=Int{self>marker()}\nlog(Positive.check(2))",
        "state Machine {start A\nA on Next if marker()>0 -> A}",
        "state Machine {start A\nA on Next -> B(marker())}",
    ];
    for text in cases {
        let ty = if text.starts_with("repeat marker()") || text == "log([1][marker()])" {
            "Nat"
        } else {
            "Int"
        };
        let mut program = checked(&format!("fn marker()->{ty} {{1}}\n{text}"));
        program
            .symbols
            .retain(|_, symbol| symbol != "__main__.marker");
        fails(&program, "canonical symbol");
    }
}

#[test]
fn effect_boundaries_reject_unresolved_or_missing_cached_type_metadata() {
    use pear_core::types::Type;
    let source = "effect E {fn read()->Int}\nprovide E=Replay(\"unused.json\") {log(E.read())}";
    let original = checked(source);
    let StmtKind::Provide { body, .. } = &original.entry.program.statements.last().unwrap().kind
    else {
        unreachable!()
    };
    let StmtKind::Expression(Expr {
        kind: ExprKind::Call { arguments, .. },
        ..
    }) = &body.statements[0].kind
    else {
        unreachable!()
    };
    let id = arguments[0].value.id;
    let mut missing = original.clone();
    missing.types.remove(&id);
    fails(&missing, "no result type");
    for ty in [
        Type::Unknown,
        Type::Variable("T".into()),
        Type::State {
            machine: "__main__.S".into(),
            stage: None,
        },
        Type::State {
            machine: "__main__.S".into(),
            stage: Some("Missing".into()),
        },
        Type::Named("List".into(), vec![Type::Variable("T".into())]),
        Type::Named("Absent".into(), vec![]),
    ] {
        let mut missing = original.clone();
        missing.types.insert(id, ty);
        fails(&missing, "effect boundary");
    }
    let mut missing = original.clone();
    missing.types.insert(
        id,
        Type::State {
            machine: "__main__.S".into(),
            stage: Some("Ready".into()),
        },
    );
    missing.state_fields.insert(
        "__main__.S".into(),
        BTreeMap::from([("Ready".into(), vec![Type::Unknown])]),
    );
    fails(&missing, "concrete");
    let mut missing = checked(
        "class Box[T] {construct(item:T) {}}\neffect E {fn read()->Box[Int]}\nprovide E=Replay(\"unused.json\") {log(E.read())}",
    );
    missing
        .fields
        .get_mut("__main__.Box")
        .unwrap()
        .insert("item".into(), Type::Variable("Unbound".into()));
    fails(&missing, "concrete");
}
