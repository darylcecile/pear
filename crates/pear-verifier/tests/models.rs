mod common;
use common::*;
use pear_core::{Diagnostic, Span, ast::*, contracts::*, types::*};
use pear_verifier::verify;

fn proof(program: &CheckedProgram) -> ProofResult {
    verify(program, 100_000).remove(0)
}

#[test]
fn quiz_exhausts_all_scores_and_preserves_witnesses() {
    let good = proof(&quiz(80));
    assert_eq!(good.status, ProofStatus::Proved);
    assert_eq!(good.states, 123);
    assert_eq!(good.reachable["Scored"], 101);
    assert_eq!(good.reachable["Completed"], 21);
    assert!(good.dependencies.contains(&"body:__main__.passed".into()));
    let changed = proof(&quiz(79));
    assert_eq!(changed.status, ProofStatus::Violation);
    assert_eq!(
        changed.trace,
        [
            "Answering",
            "Submit(79) -> Scored(79)",
            "Continue() -> Completed(79)"
        ]
    );
    let mut unguarded = quiz(80);
    state(&mut unguarded).transitions[1].guard = None;
    assert_eq!(proof(&unguarded).status, ProofStatus::Violation);
    let mut blocked = quiz(80);
    state(&mut blocked).transitions[1].guard = Some(bool_(false));
    let blocked = proof(&blocked);
    assert_eq!(blocked.status, ProofStatus::Proved);
    assert_eq!(blocked.states, 102);
    assert_eq!(blocked.reachable["Completed"], 0);
    assert!(blocked.reason.contains("0 Completed (unreachable)"));
    assert!(blocked.reason.contains("does not prove liveness"));
}

#[test]
fn exhaustive_search_distinguishes_limits_unknowns_and_semantic_errors() {
    for limit in [0, 2, 122] {
        assert_eq!(verify(&quiz(80), limit)[0].status, ProofStatus::Incomplete);
    }
    assert_eq!(verify(&quiz(80), 123)[0].status, ProofStatus::Proved);
    let mut variants = vec![];
    let mut p = quiz(80);
    model(&mut p).properties.clear();
    variants.push(p);
    let mut p = quiz(80);
    model(&mut p).state = "Missing".into();
    variants.push(p);
    let mut p = quiz(80);
    model(&mut p).properties[0].kind = "eventually".into();
    variants.push(p);
    let mut p = quiz(80);
    p.diagnostics
        .push(Diagnostic::error("P100", "bad", Span::default()));
    variants.push(p);
    let mut p = quiz(80);
    state(&mut p).transitions[0].parameters[0].annotation = None;
    variants.push(p);
    let mut p = quiz(80);
    state(&mut p).transitions[0].parameters[0].annotation = Some(TypeExpr::named("Int"));
    variants.push(p);
    let mut p = quiz(80);
    p.refinements.get_mut("__main__.Score").unwrap().upper = None;
    variants.push(p);
    let mut p = quiz(80);
    p.refinements.get_mut("__main__.Score").unwrap().predicate = name("unknown");
    variants.push(p);
    let mut p = quiz(80);
    state(&mut p).transitions[1].guard = Some(int(0));
    variants.push(p);
    let mut p = quiz(80);
    state(&mut p).transitions[1].guard = Some(call("missing", vec![]));
    variants.push(p);
    let mut p = quiz(80);
    state(&mut p).transitions[1].source.bindings.clear();
    variants.push(p);
    let mut p = quiz(80);
    model(&mut p).properties[0].predicate =
        binary(call("Completed", vec![]), "implies", bool_(true));
    variants.push(p);
    let mut p = quiz(80);
    passed(&mut p).body = Some(block(call("passed", vec![name("score")])));
    variants.push(p);
    let mut p = quiz(80);
    passed(&mut p).uses.push("Files".into());
    variants.push(p);
    let mut p = quiz(80);
    passed(&mut p).fails.push(TypeExpr::named("Error"));
    variants.push(p);
    let mut p = quiz(80);
    passed(&mut p).body = None;
    variants.push(p);
    let mut p = quiz(80);
    passed(&mut p).parameters[0].mode = Ownership::Mut;
    variants.push(p);
    let mut p = quiz(80);
    state(&mut p).transitions[1].guard = Some(call("passed", vec![]));
    variants.push(p);
    for p in variants {
        let result = proof(&p);
        assert_eq!(result.status, ProofStatus::Incomplete, "{result:?}");
        assert!(!result.reason.is_empty());
        assert!(result.blocks_execution());
    }
}

#[test]
fn finite_aliases_predicates_and_cartesian_parameters_are_respected() {
    let mut p = quiz(80);
    p.refinements.get_mut("__main__.Score").unwrap().predicate = binary(
        binary(name("self"), ">=", int(80)),
        "and",
        binary(binary(name("self"), "%", int(2)), "==", int(0)),
    );
    assert_eq!(proof(&p).states, 23);
    p.refinements.insert(
        "__main__.Alias".into(),
        Refinement {
            name: "__main__.Alias".into(),
            base: Type::named("__main__.Score"),
            predicate: bool_(true),
            lower: None,
            upper: None,
        },
    );
    state(&mut p).transitions[0].parameters[0].annotation = Some(TypeExpr::named("Alias"));
    assert_eq!(proof(&p).states, 23);
    p.refinements.get_mut("__main__.Alias").unwrap().base = Type::named("__main__.Alias");
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    let mut p = quiz(80);
    state(&mut p).transitions[0]
        .parameters
        .push(parameter("flag", "Bool"));
    state(&mut p).transitions[0]
        .parameters
        .push(parameter("unit", "Unit"));
    state(&mut p).transitions[0].guard = Some(name("flag"));
    assert_eq!(proof(&p).states, 123);
    p.refinements.get_mut("__main__.Score").unwrap().lower = Some(200);
    let result = proof(&p);
    assert_eq!(result.states, 1);
    assert_eq!(result.status, ProofStatus::Proved);
}

#[test]
fn function_bodies_support_pure_bindings_conditionals_matches_and_returns() {
    let mut p = quiz(80);
    passed(&mut p).body = Some(Block {
        statements: vec![
            stmt(StmtKind::Binding {
                pattern: pattern("bound"),
                value: int(80),
                annotation: None,
                mutable: false,
            }),
            stmt(StmtKind::If {
                condition: binary(name("score"), ">=", name("bound")),
                then_block: Block {
                    statements: vec![stmt(StmtKind::Return(Some(bool_(true))))],
                    ..Block::default()
                },
                else_block: None,
            }),
            stmt(StmtKind::Return(Some(bool_(false)))),
        ],
        ..Block::default()
    });
    assert_eq!(proof(&p).states, 123);
    passed(&mut p).body = Some(block(expr(ExprKind::Match {
        value: Box::new(expr(ExprKind::Tuple(vec![name("score"), int(80)]))),
        arms: vec![MatchArm {
            pattern: Pattern {
                kind: PatternKind::Tuple(vec![pattern("s"), pattern("minimum")]),
                span: Span::default(),
            },
            guard: Some(bool_(true)),
            body: block(expr(ExprKind::If {
                condition: Box::new(binary(name("s"), ">=", name("minimum"))),
                then_block: block(bool_(true)),
                else_block: Some(block(bool_(false))),
            })),
            span: Span::default(),
        }],
    })));
    assert_eq!(proof(&p).states, 123);
}

#[test]
fn arithmetic_and_boolean_operations_are_evaluated_not_assumed() {
    let predicates = vec![
        binary(binary(int(3), "+", int(4)), "==", int(7)),
        binary(binary(int(3), "-", int(4)), "==", int(-1)),
        binary(binary(int(3), "*", int(4)), "==", int(12)),
        binary(binary(int(12), "/", int(4)), "==", int(3)),
        binary(binary(int(3), "**", int(4)), "==", int(81)),
        binary(int(3), "<", int(4)),
        binary(int(4), ">", int(3)),
        binary(int(3), "!=", int(4)),
        binary(bool_(false), "or", bool_(true)),
        binary(bool_(true), "&&", bool_(true)),
        binary(bool_(false), "implies", name("not_evaluated")),
        expr(ExprKind::Unary {
            operator: "not".into(),
            operand: Box::new(bool_(false)),
        }),
        binary(
            expr(ExprKind::Unary {
                operator: "-".into(),
                operand: Box::new(int(1)),
            }),
            "==",
            int(-1),
        ),
        binary(
            expr(ExprKind::Unary {
                operator: "+".into(),
                operand: Box::new(int(1)),
            }),
            "==",
            int(1),
        ),
        binary(expr(ExprKind::Literal(Literal::Nat(3))), "==", int(3)),
        binary(
            expr(ExprKind::Literal(Literal::String("x".into()))),
            "==",
            expr(ExprKind::Literal(Literal::String("x".into()))),
        ),
        binary(
            expr(ExprKind::Literal(Literal::Unit)),
            "==",
            expr(ExprKind::Literal(Literal::Unit)),
        ),
    ];
    for predicate in predicates {
        let mut p = quiz(80);
        state(&mut p).transitions[0].guard = Some(predicate);
        assert_eq!(proof(&p).states, 123);
    }
    let unsupported = vec![
        binary(int(i64::MAX), "+", int(1)),
        binary(int(1), "/", int(0)),
        binary(int(1), "**", int(-1)),
        binary(int(1), "unknown", int(2)),
        binary(bool_(true), "+", int(1)),
        expr(ExprKind::Literal(Literal::Float(1.0))),
        expr(ExprKind::Literal(Literal::Nat(u64::MAX))),
        expr(ExprKind::List(vec![])),
        expr(ExprKind::Unary {
            operator: "-".into(),
            operand: Box::new(int(i64::MIN)),
        }),
        expr(ExprKind::Unary {
            operator: "unknown".into(),
            operand: Box::new(int(1)),
        }),
        expr(ExprKind::CompareChain {
            operands: vec![int(1)],
            operators: vec!["<".into()],
        }),
    ];
    for expression in unsupported {
        let mut p = quiz(80);
        state(&mut p).transitions[0].guard = Some(expression);
        assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    }
}

#[test]
fn breadth_first_search_deduplicates_cycles_and_handles_multiple_models() {
    let mut p = quiz(80);
    let s = state(&mut p);
    s.transitions.push(Transition {
        source: StatePattern {
            name: "Completed".into(),
            bindings: vec!["s".into()],
        },
        event: "Again".into(),
        parameters: vec![],
        target: StateTarget {
            name: "Answering".into(),
            arguments: vec![],
        },
        guard: None,
        span: Span::default(),
    });
    let mut optional = model(&mut p).clone();
    optional.name = "Optional".into();
    optional.required = false;
    optional.properties[0].predicate = bool_(false);
    p.entry
        .program
        .statements
        .push(stmt(StmtKind::Model(optional)));
    let results = verify(&p, 1000);
    assert_eq!(results[0].status, ProofStatus::Violation);
    assert!(!results[0].blocks_execution());
    assert_eq!(results[1].states, 123);
}

#[test]
fn inline_refinements_intersect_bounds_then_filter_actual_predicates() {
    for (base, predicate, count) in [
        (
            "Int",
            expr(ExprKind::CompareChain {
                operands: vec![int(80), name("self"), int(100)],
                operators: vec!["<=".into(), "<=".into()],
            }),
            43,
        ),
        (
            "Int",
            binary(
                binary(name("self"), ">", int(79)),
                "and",
                binary(name("self"), "<", int(101)),
            ),
            43,
        ),
        ("Int", binary(name("self"), "==", int(80)), 3),
        ("Int", binary(int(80), "==", name("self")), 3),
        (
            "Int",
            binary(
                binary(int(101), ">", name("self")),
                "and",
                binary(int(79), "<", name("self")),
            ),
            43,
        ),
        (
            "Int",
            binary(
                binary(
                    name("self"),
                    ">=",
                    expr(ExprKind::Unary {
                        operator: "-".into(),
                        operand: Box::new(int(1)),
                    }),
                ),
                "and",
                binary(name("self"), "<=", int(1)),
            ),
            4,
        ),
        (
            "Nat",
            binary(name("self"), "<=", expr(ExprKind::Literal(Literal::Nat(2)))),
            4,
        ),
    ] {
        let mut p = quiz(80);
        state(&mut p).transitions[0].parameters[0].annotation = Some(TypeExpr {
            refinement: Some(Box::new(predicate)),
            ..TypeExpr::named(base)
        });
        assert_eq!(proof(&p).states, count);
    }
    for predicate in [
        binary(name("self"), "<=", name("self")),
        bool_(true),
        binary(name("self"), "!=", int(0)),
        binary(
            expr(ExprKind::Literal(Literal::String("x".into()))),
            "!=",
            name("self"),
        ),
    ] {
        let mut p = quiz(80);
        state(&mut p).transitions[0].parameters[0].annotation = Some(TypeExpr {
            refinement: Some(Box::new(predicate)),
            ..TypeExpr::named("Int")
        });
        assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    }
    let mut p = quiz(80);
    state(&mut p).transitions[0].parameters[0]
        .annotation
        .as_mut()
        .unwrap()
        .refinement = Some(Box::new(binary(name("self"), ">=", int(80))));
    assert_eq!(proof(&p).states, 43);
}

#[test]
fn property_patterns_handle_literals_wildcards_connectives_and_repeated_bindings() {
    let mut p = quiz(80);
    model(&mut p).properties[0].predicate = binary(
        binary(name("Answering"), "or", name("Scored")),
        "or",
        call("Completed", vec![name("_")]),
    );
    assert_eq!(proof(&p).status, ProofStatus::Proved);
    model(&mut p).properties[0].predicate = binary(
        expr(ExprKind::Unary {
            operator: "not".into(),
            operand: Box::new(call("Completed", vec![int(80)])),
        }),
        "or",
        binary(bool_(false), "and", name("not_evaluated")),
    );
    let result = proof(&p);
    assert_eq!(result.status, ProofStatus::Violation);
    assert!(result.trace.last().unwrap().contains("Completed(80)"));
    state(&mut p).start.arguments = vec![int(1), int(2)];
    state(&mut p).transitions.clear();
    model(&mut p).properties[0].predicate = call("Answering", vec![name("same"), name("same")]);
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
}

#[test]
fn pattern_selection_and_binding_failures_do_not_invent_values() {
    let pat = |kind| Pattern {
        kind,
        span: Span::default(),
    };
    let arm = |pattern, guard, value| MatchArm {
        pattern,
        guard,
        body: block(value),
        span: Span::default(),
    };
    let mut p = quiz(80);
    let selection = expr(ExprKind::Match {
        value: Box::new(expr(ExprKind::Tuple(vec![name("score"), int(80)]))),
        arms: vec![
            arm(
                pat(PatternKind::Literal(Literal::Int(1))),
                None,
                bool_(false),
            ),
            arm(pat(PatternKind::Tuple(vec![])), None, bool_(false)),
            arm(
                pat(PatternKind::Tuple(vec![
                    pat(PatternKind::Literal(Literal::Int(500))),
                    pattern("x"),
                ])),
                None,
                bool_(false),
            ),
            arm(pat(PatternKind::Wildcard), Some(bool_(false)), bool_(false)),
            arm(
                pat(PatternKind::Tuple(vec![
                    pattern("value"),
                    pattern("minimum"),
                ])),
                None,
                binary(name("value"), ">=", name("minimum")),
            ),
        ],
    });
    passed(&mut p).body = Some(block(selection));
    assert_eq!(proof(&p).states, 123);
    for pattern in [
        pat(PatternKind::Tuple(vec![])),
        pat(PatternKind::Literal(Literal::Int(9))),
        pat(PatternKind::Variant {
            name: "Some".into(),
            arguments: vec![],
        }),
    ] {
        passed(&mut p).body = Some(block(expr(ExprKind::Match {
            value: Box::new(int(0)),
            arms: vec![arm(pattern, None, bool_(true))],
        })));
        assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    }
    passed(&mut p).body = Some(Block {
        statements: vec![stmt(StmtKind::Binding {
            pattern: pat(PatternKind::Literal(Literal::Int(1))),
            value: int(2),
            annotation: None,
            mutable: false,
        })],
        ..Block::default()
    });
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    passed(&mut p).body = Some(Block {
        statements: vec![stmt(StmtKind::Return(None))],
        ..Block::default()
    });
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    passed(&mut p).body = Some(Block {
        statements: vec![stmt(StmtKind::While {
            condition: bool_(true),
            body: Block::default(),
        })],
        ..Block::default()
    });
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
}

#[test]
fn pure_control_flow_short_circuits_without_effects_and_keeps_block_scope() {
    let mut p = quiz(80);
    let expressions = [
        binary(bool_(false), "and", name("missing")),
        binary(bool_(true), "or", name("missing")),
        binary(bool_(true), "implies", bool_(true)),
        expr(ExprKind::CompareChain {
            operands: vec![int(2), int(1), name("missing")],
            operators: vec!["<".into(), "<".into()],
        }),
    ];
    for expression in expressions {
        passed(&mut p).body = Some(block(binary(
            expression,
            "and",
            binary(name("score"), ">=", int(80)),
        )));
        assert_eq!(proof(&p).status, ProofStatus::Proved);
    }
    passed(&mut p).body = Some(Block {
        statements: vec![
            stmt(StmtKind::If {
                condition: bool_(false),
                then_block: block(bool_(false)),
                else_block: Some(block(bool_(true))),
            }),
            stmt(StmtKind::If {
                condition: bool_(true),
                then_block: block(bool_(true)),
                else_block: None,
            }),
            stmt(StmtKind::Expression(binary(name("score"), ">=", int(80)))),
        ],
        ..Block::default()
    });
    assert_eq!(proof(&p).states, 123);
    passed(&mut p).body = Some(block(expr(ExprKind::If {
        condition: Box::new(bool_(false)),
        then_block: block(bool_(true)),
        else_block: None,
    })));
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
}

#[test]
fn non_integer_finite_domains_trace_values_and_budget_limits() {
    let mut p = quiz(80);
    state(&mut p).start.arguments = vec![
        expr(ExprKind::Literal(Literal::Unit)),
        bool_(true),
        expr(ExprKind::Literal(Literal::String("value".into()))),
        expr(ExprKind::Tuple(vec![int(1), bool_(false)])),
    ];
    state(&mut p).transitions.clear();
    model(&mut p).properties[0].predicate = bool_(false);
    assert_eq!(
        proof(&p).trace,
        ["Answering((), true, \"value\", (1, false))"]
    );
    let mut p = quiz(80);
    p.refinements.get_mut("__main__.Score").unwrap().base = Type::Bool;
    p.refinements.get_mut("__main__.Score").unwrap().predicate = name("self");
    state(&mut p).transitions[1].guard = Some(bool_(false));
    assert_eq!(proof(&p).states, 2);
    for base in [Type::String, Type::Named("Score".into(), vec![Type::Int])] {
        p.refinements.get_mut("__main__.Score").unwrap().base = base;
        assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    }
    let mut p = quiz(80);
    state(&mut p).transitions[0].parameters =
        vec![parameter("s", "Bool"), parameter("other", "Bool")];
    assert!(verify(&p, 3)[0].reason.contains("product"));
    state(&mut p).transitions.clear();
    model(&mut p).properties[0].predicate = call("passed", vec![int(80)]);
    passed(&mut p).body = Some(Block {
        statements: (0..1100)
            .map(|_| stmt(StmtKind::Expression(bool_(true))))
            .collect(),
        ..Block::default()
    });
    let result = verify(&p, 1).remove(0);
    assert_eq!(result.status, ProofStatus::Incomplete);
    assert!(result.reason.contains("work limit"));
}

#[test]
fn checked_symbols_purity_and_call_modes_are_authoritative() {
    let mut p = quiz(80);
    let mut guard = call("ignored_syntax_name", vec![name("s")]);
    let callee = match &guard.kind {
        ExprKind::Call { callee, .. } => callee.id,
        _ => unreachable!(),
    };
    p.symbols.insert(callee, "__main__.passed".into());
    state(&mut p).transitions[1].guard = Some(guard.clone());
    assert_eq!(proof(&p).states, 123);
    p.functions
        .get_mut("__main__.passed")
        .unwrap()
        .uses
        .insert("Files".into());
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    p.functions.get_mut("__main__.passed").unwrap().uses.clear();
    p.functions
        .get_mut("__main__.passed")
        .unwrap()
        .fails
        .push(Type::String);
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    p.functions
        .get_mut("__main__.passed")
        .unwrap()
        .fails
        .clear();
    if let ExprKind::Call { arguments, .. } = &mut guard.kind {
        arguments[0].mode = Ownership::Take;
    }
    state(&mut p).transitions[1].guard = Some(guard.clone());
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    if let ExprKind::Call { arguments, .. } = &mut guard.kind {
        arguments[0].mode = Ownership::Ref;
        arguments[0].label = Some("s".into());
    }
    state(&mut p).transitions[1].guard = Some(guard);
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    state(&mut p).transitions[1].guard = Some(expr(ExprKind::Call {
        callee: Box::new(int(0)),
        arguments: vec![],
        type_arguments: vec![],
    }));
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
}

#[test]
fn unknown_subexpressions_propagate_incomplete_from_each_pure_expression_form() {
    let expressions = vec![
        expr(ExprKind::Tuple(vec![name("missing")])),
        expr(ExprKind::Unary {
            operator: "not".into(),
            operand: Box::new(name("missing")),
        }),
        binary(name("missing"), "+", int(1)),
        binary(int(1), "+", name("missing")),
        binary(int(1), "and", bool_(true)),
        binary(int(1), "or", bool_(true)),
        binary(int(1), "implies", bool_(true)),
        binary(bool_(true), "and", int(1)),
        binary(bool_(false), "or", int(1)),
        binary(bool_(true), "implies", int(1)),
        expr(ExprKind::CompareChain {
            operands: vec![name("missing"), int(1)],
            operators: vec!["<".into()],
        }),
        expr(ExprKind::CompareChain {
            operands: vec![int(1), name("missing")],
            operators: vec!["<".into()],
        }),
        expr(ExprKind::CompareChain {
            operands: vec![int(1), int(1)],
            operators: vec!["+".into()],
        }),
        call("passed", vec![name("missing")]),
        expr(ExprKind::If {
            condition: Box::new(name("missing")),
            then_block: block(bool_(true)),
            else_block: None,
        }),
        expr(ExprKind::If {
            condition: Box::new(int(1)),
            then_block: block(bool_(true)),
            else_block: None,
        }),
        expr(ExprKind::Match {
            value: Box::new(name("missing")),
            arms: vec![],
        }),
        expr(ExprKind::Match {
            value: Box::new(int(1)),
            arms: vec![MatchArm {
                pattern: pattern("s"),
                guard: Some(int(1)),
                body: block(bool_(true)),
                span: Span::default(),
            }],
        }),
    ];
    for expression in expressions {
        let mut p = quiz(80);
        state(&mut p).transitions[0].guard = Some(expression);
        assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    }
    for statement in [
        StmtKind::Return(Some(name("missing"))),
        StmtKind::Binding {
            pattern: pattern("x"),
            value: name("missing"),
            annotation: None,
            mutable: false,
        },
        StmtKind::Binding {
            pattern: Pattern {
                kind: PatternKind::Variant {
                    name: "Some".into(),
                    arguments: vec![],
                },
                span: Span::default(),
            },
            value: int(1),
            annotation: None,
            mutable: false,
        },
        StmtKind::If {
            condition: int(1),
            then_block: Block::default(),
            else_block: None,
        },
        StmtKind::If {
            condition: bool_(true),
            then_block: block(name("missing")),
            else_block: None,
        },
    ] {
        let mut p = quiz(80);
        passed(&mut p).body = Some(Block {
            statements: vec![stmt(statement)],
            ..Block::default()
        });
        assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    }
}

#[test]
fn errors_in_states_properties_and_domain_filters_are_incomplete() {
    let mut p = quiz(80);
    state(&mut p).start.arguments = vec![name("missing")];
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    state(&mut p).start.arguments.clear();
    state(&mut p).transitions[0].target.arguments = vec![name("missing")];
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    let mut p = quiz(80);
    p.refinements.get_mut("__main__.Score").unwrap().predicate = int(1);
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    let mut p = quiz(80);
    state(&mut p).transitions[0].parameters[0]
        .annotation
        .as_mut()
        .unwrap()
        .refinement = Some(Box::new(int(1)));
    assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    let mut p = quiz(80);
    model(&mut p).properties[0].predicate =
        binary(call("Completed", vec![int(999)]), "implies", bool_(false));
    assert_eq!(proof(&p).status, ProofStatus::Proved);
    for property in [
        binary(int(1), "and", bool_(true)),
        expr(ExprKind::Unary {
            operator: "not".into(),
            operand: Box::new(int(1)),
        }),
        binary(call("Completed", vec![name("missing")]), "implies", int(1)),
    ] {
        model(&mut p).properties[0].predicate = property;
        assert_eq!(proof(&p).status, ProofStatus::Incomplete);
    }
}
