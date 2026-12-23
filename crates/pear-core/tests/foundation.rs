use pear_core::{
    ast::*,
    contracts::*,
    diagnostic::{Diagnostic, Severity, has_errors},
    source::{Position, SourceFile, Span},
    types::*,
};
use std::collections::{BTreeMap, BTreeSet};

fn literal(value: Literal) -> Expr {
    Expr::new(ExprKind::Literal(value), Span::default())
}

fn checked() -> CheckResult {
    CheckResult {
        program: CheckedProgram::new(ModuleUnit {
            source: SourceFile::new("main.pr", ""),
            program: Program::default(),
        }),
        proofs: vec![],
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    }
}

fn proof(status: ProofStatus, required: bool) -> ProofResult {
    ProofResult {
        name: "QuizCompletion".into(),
        status,
        states: 123,
        reachable: BTreeMap::from([("Completed".into(), 21)]),
        trace: vec![],
        reason: String::new(),
        required,
        dependencies: vec!["body:passed".into()],
    }
}

#[test]
fn utf8_source_ranges_use_bytes_for_slicing_and_code_points_for_columns() {
    let source = SourceFile::new("unicode.pr", "épear\r\npassed(raw)\n");
    assert_eq!(
        source.position(2).unwrap(),
        Position {
            line: 1,
            column: 2,
            offset: 2
        }
    );
    assert_eq!(source.span(15, 18).unwrap().range(), [2, 8, 2, 11]);
    assert_eq!(source.position(source.text.len()).unwrap().line, 3);
    assert_eq!(source.line(1), Some("épear"));
    assert_eq!(source.line(2), Some("passed(raw)"));
    assert_eq!(source.line(3), Some(""));
    assert_eq!(source.line(0), None);
    assert_eq!(source.line(4), None);
    assert!(source.position(1).is_err());
    assert!(source.position(99).is_err());
    assert!(source.span(8, 2).is_err());
    assert!(source.span(1, 2).is_err());
    assert!(source.span(0, 1).is_err());
    let restored: SourceFile =
        serde_json::from_str(&serde_json::to_string(&source).unwrap()).unwrap();
    assert_eq!(restored.span(15, 18).unwrap(), source.span(15, 18).unwrap());
    assert!(serde_json::from_str::<SourceFile>(r#"{"path":"x"}"#).is_err());
    assert_eq!(SourceFile::new("empty", "").line(1), Some(""));
    assert_eq!(SourceFile::new("last", "x").line(1), Some("x"));
}

#[test]
fn merge_spans_preserves_outer_exclusive_range() {
    let source = SourceFile::new("a.pr", "one two three");
    let a = source.span(0, 3).unwrap();
    let b = source.span(4, 13).unwrap();
    assert_eq!(a.merge(&b).unwrap(), source.span(0, 13).unwrap());
    assert_eq!(b.merge(&a).unwrap(), source.span(0, 13).unwrap());
    assert_eq!(a.merge(&a).unwrap(), a);
    assert!(
        a.merge(&SourceFile::new("b.pr", "").span(0, 0).unwrap())
            .is_err()
    );
}

#[test]
fn one_diagnostic_drives_the_readme_text_and_json_edit() {
    let source = SourceFile::new("quiz.pr", "passed(raw)");
    let mut diagnostic = Diagnostic::error(
        "P104",
        "Expected Score. Found Int.",
        source.span(7, 10).unwrap(),
    );
    diagnostic.edit = Some("try Score.check(raw)".into());
    diagnostic.review = true;
    diagnostic.notes.push("Rule: quiz.pr:3  (0 to 100)".into());
    let json = diagnostic.to_json();
    assert_eq!(json["range"], serde_json::json!([1, 8, 1, 11]));
    assert_eq!(json["edit"], "try Score.check(raw)");
    assert_eq!(json["review"], true);
    assert_eq!(json["notes"][0], "Rule: quiz.pr:3  (0 to 100)");
    let text = diagnostic.render(Some(&source));
    assert!(text.contains("passed(raw)\n       ^^^"));
    assert!(text.ends_with("Replace with:\ntry Score.check(raw)"));
    assert!(format!("{diagnostic}").starts_with("P104  quiz.pr:1:8"));
    let no_edit = Diagnostic::error("P100", "Invalid value.", source.span(0, 0).unwrap());
    assert!(no_edit.to_json().get("edit").is_none());
    assert!(no_edit.to_json().get("notes").is_none());
    assert!(no_edit.render(Some(&source)).contains("\n^\n"));
    assert_eq!(
        no_edit.render(Some(&SourceFile::new("other", "x"))),
        no_edit.render(None)
    );
    let mut warning = no_edit.clone();
    warning.severity = Severity::Warning;
    assert!(!has_errors(&[warning]));
    assert!(has_errors(&[no_edit]));
    assert!(!has_errors(&[]));
}

#[test]
fn multiline_diagnostic_marks_only_the_first_source_line() {
    let source = SourceFile::new("multi", "abc\ndef");
    let diagnostic = Diagnostic::error("P001", "Unclosed expression.", source.span(1, 7).unwrap());
    assert!(diagnostic.render(Some(&source)).contains("abc\n ^^\n"));
    let mut absent = diagnostic;
    absent.span.start.line = 20;
    assert!(
        absent
            .render(Some(&source))
            .contains("Unclosed expression.")
    );
}

#[test]
fn model_and_semantic_failures_gate_every_backend_input() {
    let mut result = checked();
    assert!(result.is_ok());
    for status in [
        ProofStatus::Proved,
        ProofStatus::Violation,
        ProofStatus::Incomplete,
    ] {
        for required in [false, true] {
            result.proofs = vec![proof(status, required)];
            assert_eq!(result.is_ok(), !required || status == ProofStatus::Proved);
        }
    }
    result.proofs = vec![];
    let error = Diagnostic::error("P104", "Bad score.", Span::default());
    result.program.diagnostics.push(error.clone());
    assert!(!result.is_ok());
    result.program.diagnostics.clear();
    result.diagnostics.push(error);
    assert!(!result.is_ok());
    let serialized = serde_json::to_value(proof(ProofStatus::Incomplete, true)).unwrap();
    assert_eq!(serialized["status"], "incomplete");
    assert_eq!(serialized["reachable"]["Completed"], 21);
}

fn model_statement(required: bool) -> Stmt {
    Stmt::new(
        StmtKind::Model(ModelDecl {
            name: "Safety".into(),
            state: "Machine".into(),
            properties: vec![ModelProperty {
                predicate: literal(Literal::Bool(true)),
                kind: "always".into(),
                span: Span::default(),
            }],
            required,
        }),
        Span::default(),
    )
}

#[test]
fn missing_required_proof_blocks_execution_but_optional_models_do_not() {
    let mut result = checked();
    result.program.entry.program.statements = vec![
        Stmt::new(
            StmtKind::Expression(literal(Literal::Unit)),
            Span::default(),
        ),
        model_statement(false),
    ];
    assert!(result.is_ok());
    result.program.entry.program.statements[1] = model_statement(true);
    assert!(!result.is_ok());
    let mut record = proof(ProofStatus::Proved, true);
    record.name = "__main__.Safety".into();
    result.proofs.push(record);
    assert!(result.is_ok());
    result.proofs[0].status = ProofStatus::Incomplete;
    result.proofs[0].required = false;
    assert!(!result.is_ok());
}

#[test]
fn each_module_requires_its_own_canonically_named_proof() {
    let mut result = checked();
    result.program.entry.program.module = Some("app".into());
    result.program.entry.program.statements = vec![model_statement(true)];
    for (key, declared) in [("import_alias", Some("library")), ("support", None)] {
        result.program.modules.insert(
            key.into(),
            ModuleUnit {
                source: SourceFile::new(format!("{key}.pr"), ""),
                program: Program {
                    module: declared.map(str::to_owned),
                    statements: vec![model_statement(true)],
                    span: Span::default(),
                },
            },
        );
    }
    for name in [
        "Safety",
        "app.Safety",
        "import_alias.Safety",
        "support.Safety",
    ] {
        let mut record = proof(ProofStatus::Proved, true);
        record.name = name.into();
        result.proofs.push(record);
    }
    assert!(
        !result.is_ok(),
        "an import alias cannot prove library.Safety"
    );
    result.proofs[2].name = "library.Safety".into();
    assert!(result.is_ok());
    result.proofs.remove(3);
    assert!(
        !result.is_ok(),
        "support.Safety still requires its own proof"
    );
}

#[test]
fn checked_linear_metadata_survives_cache_roundtrips_and_legacy_records_load() {
    let mut program = checked().program;
    let label = Type::Named("orchard.Label".into(), vec![]);
    program.linear_types.insert(label.clone());
    program.linear_types.insert(Type::Result(
        Box::new(label),
        Box::new(Type::Named("orchard.Problem".into(), vec![])),
    ));
    program.fields.insert(
        "orchard.Box".into(),
        BTreeMap::from([
            ("item".into(), Type::Variable("T".into())),
            ("label".into(), Type::Named("orchard.Label".into(), vec![])),
        ]),
    );
    program.state_fields.insert(
        "orchard.Quiz".into(),
        BTreeMap::from([
            ("Answering".into(), vec![]),
            (
                "Scored".into(),
                vec![Type::Named("orchard.Score".into(), vec![])],
            ),
        ]),
    );
    let mut encoded = serde_json::to_value(&program).unwrap();
    let restored: CheckedProgram = serde_json::from_value(encoded.clone()).unwrap();
    assert_eq!(restored.linear_types, program.linear_types);
    assert_eq!(restored.fields, program.fields);
    assert_eq!(restored.state_fields, program.state_fields);
    encoded.as_object_mut().unwrap().remove("linear_types");
    encoded.as_object_mut().unwrap().remove("fields");
    encoded.as_object_mut().unwrap().remove("state_fields");
    let legacy: CheckedProgram = serde_json::from_value(encoded).unwrap();
    assert!(legacy.linear_types.is_empty());
    assert!(legacy.fields.is_empty());
    assert!(legacy.state_fields.is_empty());
}

#[test]
fn internal_error_union_cannot_alias_a_user_class_named_union() {
    let user_union = Type::Named("orchard.Union".into(), vec![]);
    let errors = Type::Named(
        ERROR_UNION_NAME.into(),
        vec![
            user_union.clone(),
            Type::Named("std.files.FileError".into(), vec![]),
        ],
    );
    assert_eq!(user_union.to_string(), "orchard.Union");
    assert_eq!(
        errors.to_string(),
        "Union[orchard.Union, std.files.FileError]"
    );
    let encoded =
        serde_json::to_string(&Type::Result(Box::new(Type::Unit), Box::new(errors))).unwrap();
    let restored: Type = serde_json::from_str(&encoded).unwrap();
    let Type::Result(_, error) = restored else {
        panic!("expected Result")
    };
    let Type::Named(name, members) = *error else {
        panic!("expected internal error union")
    };
    assert_eq!(name, ERROR_UNION_NAME);
    assert_eq!(members[0], user_union);
}

#[test]
fn finite_domains_do_not_overflow_or_claim_unbounded_refinements() {
    let mut refinement = Refinement {
        name: "Score".into(),
        base: Type::Int,
        predicate: literal(Literal::Bool(true)),
        lower: Some(0),
        upper: Some(100),
    };
    assert_eq!(refinement.finite_values(101).unwrap().count(), 101);
    assert!(refinement.finite_values(100).is_none());
    refinement.lower = Some(i64::MIN);
    refinement.upper = Some(i64::MAX);
    assert!(refinement.finite_values(100_000).is_none());
    refinement.lower = Some(3);
    refinement.upper = Some(1);
    assert_eq!(refinement.finite_values(1).unwrap().count(), 0);
    refinement.lower = None;
    assert!(refinement.finite_values(100).is_none());
    refinement.lower = Some(0);
    refinement.upper = None;
    assert!(refinement.finite_values(100).is_none());
    refinement.base = Type::String;
    assert!(refinement.finite_values(100).is_none());
    refinement.base = Type::Nat;
    refinement.lower = Some(-2);
    refinement.upper = Some(2);
    assert_eq!(
        refinement.finite_values(3).unwrap().collect::<Vec<_>>(),
        [0, 1, 2]
    );
}

#[test]
fn ownership_abi_is_usable_from_c_and_cpp() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let include = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime");
    let source = b"#include \"pear_runtime.h\"\n\
        int main(void) {\n\
          PearValue *(*call)(PearContext *, const char *, size_t, PearValue *const *) = pear_call;\n\
          const PearValue *(*borrow)(PearContext *, const PearValue *, const char *) = pear_field;\n\
          void (*assign)(PearContext *, PearValue *, const PearValue *) = pear_assign;\n\
          void (*store)(PearContext *, const char *, PearValue *) = pear_global_set;\n\
          void (*alias)(PearContext *, const char *, PearValue *) = pear_global_borrow;\n\
          PearValue *(*global)(PearContext *, const char *) = pear_global;\n\
          PearValue *(*take)(PearContext *, const char *) = pear_global_take;\n\
          PearValue *(*spawn)(PearContext *, PearTaskGroup *, const PearValue *, size_t, PearValue *const *) = pear_spawn_invoke;\n\
          void (*output)(PearContext *, const char *, const char *) = pear_set_output;\n\
          void (*error)(PearContext *, const PearValue *) = pear_report_error;\n\
          PearValue *(*extract)(PearContext *, PearValue *) = pear_result_take;\n\
          PearValue *(*await_move)(PearContext *, PearValue *) = pear_await_take;\n\
          void (*fail_scope)(PearContext *, PearTaskGroup *, PearValue *) = pear_scope_fail;\n\
          PearValue *(*owned_object)(PearContext *, const char *, size_t, const char *const *, PearValue *const *, PearDestructor) = pear_object_owned;\n\
          PearValue *(*owned_sequence)(PearContext *, PearTag, size_t, PearValue *const *) = pear_sequence_owned;\n\
          PearValue *(*owned_map)(PearContext *, size_t, PearValue *const *, PearValue *const *) = pear_map_owned;\n\
          void (*owned_assign)(PearContext *, PearValue *, PearValue *) = pear_assign_owned;\n\
          void (*owned_field)(PearContext *, PearValue *, const char *, PearValue *) = pear_set_field_owned;\n\
          void (*owned_index)(PearContext *, PearValue *, const PearValue *, PearValue *) = pear_set_index_owned;\n\
          PearValue *(*take_field)(PearContext *, PearValue *, const char *) = pear_field_take;\n\
          PearValue *(*take_index)(PearContext *, PearValue *, const PearValue *) = pear_index_take;\n\
          PearValue *(*loan_capture)(PearContext *, const char *, size_t, PearValue *const *) = pear_function_borrowed;\n\
          int (*copyable)(const PearValue *) = pear_is_copyable;\n\
          void (*record_begin)(PearContext *, const char *) = pear_record_begin;\n\
          void (*record_end)(PearContext *) = pear_record_end;\n\
          PearValue *(*typed_effect)(PearContext *, const char *, const char *, size_t, PearValue *const *, const PearType *) = pear_effect_call_typed;\n\
          const PearType nat_type = { PEAR_TYPE_NAT, 0, 0, 0, 0, 0, 0 };\n\
          const PearType *children[] = { &nat_type };\n\
          const char *names[] = { \"score\" };\n\
          const PearType class_type = { PEAR_TYPE_OBJECT, \"quiz.Attempt\", 1, children, names, 0, 0 };\n\
          (void)call; (void)borrow; (void)assign; (void)store; (void)alias; (void)global; (void)take; (void)spawn; (void)output; (void)error;\n\
          (void)extract; (void)await_move; (void)fail_scope; (void)owned_object; (void)owned_sequence; (void)owned_map;\n\
          (void)owned_assign; (void)owned_field; (void)owned_index; (void)take_field; (void)take_index; (void)loan_capture;\n\
          (void)copyable; (void)record_begin; (void)record_end; (void)typed_effect; (void)class_type; return 0;\n\
        }\n";
    for (compiler, language, standard) in [("cc", "c", "c11"), ("c++", "c++", "c++17")] {
        let mut child = Command::new(compiler)
            .args([
                "-x",
                language,
                &format!("-std={standard}"),
                "-Wall",
                "-Wextra",
                "-Werror",
                "-fsyntax-only",
                "-I",
            ])
            .arg(&include)
            .arg("-")
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(source).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{compiler}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn type_formatting_keeps_nested_types_and_text_aliases_consistent() {
    let builtins = [
        ("Unit", Type::Unit),
        ("Bool", Type::Bool),
        ("Int", Type::Int),
        ("Nat", Type::Nat),
        ("Float", Type::Float),
        ("String", Type::String),
        ("Text", Type::String),
        ("Bytes", Type::Bytes),
        ("Never", Type::Never),
    ];
    for (name, expected) in builtins {
        assert_eq!(Type::named(name), expected);
    }
    assert_eq!(Type::named("Score").to_string(), "Score");
    assert_eq!(
        Type::Named("List".into(), vec![Type::Int]).to_string(),
        "List[Int]"
    );
    assert_eq!(
        Type::Tuple(vec![Type::Int, Type::Bool]).to_string(),
        "Tuple[Int, Bool]"
    );
    assert_eq!(
        Type::Result(Box::new(Type::Int), Box::new(Type::String)).to_string(),
        "Result[Int, String]"
    );
    assert_eq!(Type::Task(Box::new(Type::Bool)).to_string(), "Task[Bool]");
    assert_eq!(Type::Variable("T".into()).to_string(), "T");
    assert_eq!(
        Type::State {
            machine: "Quiz".into(),
            stage: Some("Scored".into())
        }
        .to_string(),
        "Quiz.Scored"
    );
    assert_eq!(
        Type::State {
            machine: "Quiz".into(),
            stage: None
        }
        .to_string(),
        "Quiz"
    );
    assert_eq!(Type::Unknown.to_string(), "<unknown>");
    let function = Type::Function(Box::new(FunctionType {
        parameters: vec![
            ParameterType {
                name: "x".into(),
                ty: Type::Int,
                mode: Ownership::Ref,
            },
            ParameterType {
                name: "y".into(),
                ty: Type::Bool,
                mode: Ownership::Take,
            },
        ],
        returns: Type::Nat,
        uses: BTreeSet::new(),
        fails: vec![],
        type_parameters: vec![],
        call_contracts: BTreeSet::new(),
    }));
    assert_eq!(function.to_string(), "fn(Ref Int, Take Bool) -> Nat");
    assert!(Type::Int.is_numeric() && Type::Nat.is_numeric() && Type::Float.is_numeric());
    assert!(!Type::Bool.is_numeric());
}

#[test]
fn invalid_tool_limits_fail_before_any_work() {
    let mut build = BuildOptions::default();
    assert!(build.validate().is_ok());
    build.optimize = 4;
    assert!(build.validate().is_err());
    let mut check = CheckOptions::default();
    assert!(check.validate().is_ok());
    check.proof_limit = 0;
    assert!(check.validate().is_err());
}

#[test]
fn syntax_roundtrip_preserves_owned_event_calls_and_model_guards() {
    let score = TypeExpr::named("Score");
    let event = Expr::new(
        ExprKind::Call {
            callee: Box::new(Expr::new(
                ExprKind::Name("Continue".into()),
                Span::default(),
            )),
            arguments: vec![Argument {
                value: Expr::new(ExprKind::Name("attempt".into()), Span::default()),
                mode: Ownership::Take,
                label: None,
            }],
            type_arguments: vec![],
        },
        Span::default(),
    );
    let state = Stmt::new(
        StmtKind::State(StateDecl {
            name: "QuizAttempt".into(),
            start: StateTarget {
                name: "Answering".into(),
                arguments: vec![],
            },
            transitions: vec![Transition {
                source: StatePattern {
                    name: "Answering".into(),
                    bindings: vec![],
                },
                event: "Submit".into(),
                parameters: vec![Parameter {
                    name: "s".into(),
                    annotation: Some(score),
                    mode: Ownership::Ref,
                    default: None,
                    span: Span::default(),
                }],
                target: StateTarget {
                    name: "Scored".into(),
                    arguments: vec![literal(Literal::Nat(86))],
                },
                guard: Some(literal(Literal::Bool(true))),
                span: Span::default(),
            }],
            exported: false,
        }),
        Span::default(),
    );
    let event_id = event.id;
    let program = Program {
        module: Some("learning.quiz".into()),
        statements: vec![
            state,
            Stmt::new(StmtKind::Expression(event), Span::default()),
        ],
        span: Span::default(),
    };
    let restored: Program =
        serde_json::from_str(&serde_json::to_string(&program).unwrap()).unwrap();
    assert_eq!(restored, program);
    let mut result = checked();
    result.program.entry.program = restored;
    result.program.types.insert(
        event_id,
        Type::Result(Box::new(Type::Unit), Box::new(Type::named("Score"))),
    );
    result
        .program
        .symbols
        .insert(event_id, "learning.quiz.QuizAttempt.Continue".into());
    let restored: CheckResult =
        serde_json::from_str(&serde_json::to_string(&result).unwrap()).unwrap();
    assert_eq!(
        restored.program.symbols[&event_id],
        "learning.quiz.QuizAttempt.Continue"
    );
    assert_ne!(NodeId::fresh(), event_id);
    assert_eq!(Ownership::default(), Ownership::Ref);
    let signature = FunctionType {
        parameters: vec![ParameterType {
            name: "path".into(),
            ty: Type::String,
            mode: Ownership::Ref,
        }],
        returns: Type::String,
        uses: BTreeSet::from(["std.files.Files".into()]),
        fails: vec![Type::named("FileError")],
        type_parameters: vec![],
        call_contracts: BTreeSet::new(),
    };
    assert_eq!(
        serde_json::from_value::<FunctionType>(serde_json::to_value(&signature).unwrap()).unwrap(),
        signature
    );
}

#[test]
fn callable_contracts_survive_first_class_field_serialization() {
    let bounded = FunctionType {
        parameters: vec![ParameterType {
            name: "value".into(),
            ty: Type::Variable("T".into()),
            mode: Ownership::Ref,
        }],
        returns: Type::Variable("T".into()),
        uses: BTreeSet::new(),
        fails: vec![],
        type_parameters: vec!["T".into()],
        call_contracts: BTreeSet::from(["std.maths.abs".into()]),
    };
    let mut program = checked().program;
    program.fields.insert(
        "app.Operation".into(),
        BTreeMap::from([("run".into(), Type::Function(Box::new(bounded.clone())))]),
    );
    let restored: CheckedProgram =
        serde_json::from_value(serde_json::to_value(&program).unwrap()).unwrap();
    let Type::Function(function) = &restored.fields["app.Operation"]["run"] else {
        panic!("expected callable field");
    };
    assert_eq!(function.call_contracts, bounded.call_contracts);
    let mut legacy = serde_json::to_value(&bounded).unwrap();
    legacy.as_object_mut().unwrap().remove("call_contracts");
    let unconstrained: FunctionType = serde_json::from_value(legacy).unwrap();
    assert!(unconstrained.call_contracts.is_empty());
    assert_ne!(unconstrained, bounded);
}
