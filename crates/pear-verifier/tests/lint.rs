mod common;
use common::*;
use pear_core::{Severity, Span, ast::*};
use pear_verifier::lint;

fn import(alias: Option<&str>, names: &[&str]) -> Stmt {
    stmt(StmtKind::Import(Import {
        module: "library".into(),
        runtime_binding: false,
        alias: alias.map(str::to_owned),
        names: names.iter().map(|name| (*name).into()).collect(),
    }))
}
fn warnings(statements: Vec<Stmt>) -> Vec<pear_core::Diagnostic> {
    lint(&unit(statements).program)
}

#[test]
fn alias_and_named_imports_have_independent_deterministic_warnings() {
    let mut import = import(Some("lib"), &[]);
    import.span = Span {
        file: "lint.pr".into(),
        start: pear_core::Position {
            offset: 0,
            line: 1,
            column: 1,
        },
        end: pear_core::Position {
            offset: 21,
            line: 1,
            column: 22,
        },
    };
    let warnings = warnings(vec![
        import.clone(),
        self::import(None, &["Used", "Unused"]),
        stmt(StmtKind::Expression(call("Used", vec![]))),
    ]);
    assert_eq!(
        warnings
            .iter()
            .map(|warning| warning.message.as_str())
            .collect::<Vec<_>>(),
        ["Unused import: lib.", "Unused import: Unused."]
    );
    assert_eq!(warnings[0].code, "P601");
    assert_eq!(warnings[0].severity, Severity::Warning);
    assert_eq!(
        warnings[0].to_json()["range"],
        serde_json::json!([1, 1, 1, 22])
    );
    assert!(
        self::warnings(vec![
            import,
            stmt(StmtKind::Expression(expr(ExprKind::Member {
                value: Box::new(name("lib")),
                name: "value".into()
            })))
        ])
        .is_empty()
    );
    assert!(
        self::warnings(vec![
            self::import(None, &[]),
            stmt(StmtKind::Expression(name("library.value")))
        ])
        .is_empty()
    );
}

#[test]
fn lexical_shadowing_and_initializer_use_are_not_confused() {
    let f = function("f", vec![parameter("item", "Int")], name("item"));
    let result = warnings(vec![import(None, &["item"]), stmt(StmtKind::Function(f))]);
    assert_eq!(result.len(), 1);
    let binding = stmt(StmtKind::Binding {
        pattern: pattern("item"),
        value: name("item"),
        annotation: None,
        mutable: false,
    });
    assert!(warnings(vec![import(None, &["item"]), binding]).is_empty());
    let shadow = stmt(StmtKind::Binding {
        pattern: pattern("item"),
        value: int(1),
        annotation: None,
        mutable: false,
    });
    assert_eq!(
        warnings(vec![
            import(None, &["item"]),
            shadow.clone(),
            stmt(StmtKind::Expression(name("item")))
        ])
        .len(),
        1
    );
    assert!(
        warnings(vec![
            import(None, &["item"]),
            stmt(StmtKind::Scope(Block {
                statements: vec![shadow],
                ..Block::default()
            })),
            stmt(StmtKind::Expression(name("item")))
        ])
        .is_empty()
    );
    assert_eq!(
        warnings(vec![
            import(None, &["item"]),
            stmt(StmtKind::For {
                pattern: pattern("item"),
                iterable: expr(ExprKind::List(vec![])),
                body: block(name("item"))
            })
        ])
        .len(),
        1
    );
}

#[test]
fn annotations_effects_patterns_and_model_bindings_are_traversed() {
    let mut f = function("f", vec![parameter("x", "Imported")], name("x"));
    f.uses = vec!["Effect.read".into()];
    f.fails = vec![TypeExpr::named("Error")];
    f.return_type = Some(TypeExpr::named("Imported"));
    f.parameters[0].default = Some(name("default"));
    assert!(
        warnings(vec![
            import(None, &["Imported", "Effect", "Error", "default"]),
            stmt(StmtKind::Function(f))
        ])
        .is_empty()
    );
    let mut p = quiz(80).entry.program;
    p.statements.insert(0, import(None, &["s"]));
    assert_eq!(lint(&p).len(), 1);
    let matched = expr(ExprKind::Match {
        value: Box::new(name("source")),
        arms: vec![MatchArm {
            pattern: Pattern {
                kind: PatternKind::Variant {
                    name: "Some".into(),
                    arguments: vec![pattern("source")],
                },
                span: Span::default(),
            },
            guard: Some(bool_(true)),
            body: block(name("source")),
            span: Span::default(),
        }],
    });
    assert!(
        warnings(vec![
            import(None, &["source", "Some"]),
            stmt(StmtKind::Expression(matched))
        ])
        .is_empty()
    );
}

#[test]
fn expressions_visit_imports_without_treating_member_names_as_bindings() {
    let expressions = vec![
        expr(ExprKind::Tuple(vec![name("x")])),
        expr(ExprKind::List(vec![name("x")])),
        expr(ExprKind::Set(vec![name("x")])),
        expr(ExprKind::Map(vec![(name("x"), name("x"))])),
        expr(ExprKind::Unary {
            operator: "not".into(),
            operand: Box::new(name("x")),
        }),
        expr(ExprKind::Try(Box::new(name("x")))),
        expr(ExprKind::Spawn(Box::new(name("x")))),
        expr(ExprKind::Await(Box::new(name("x")))),
        binary(name("x"), "+", int(1)),
        expr(ExprKind::CompareChain {
            operands: vec![int(0), name("x")],
            operators: vec!["<".into()],
        }),
        expr(ExprKind::Index {
            value: Box::new(name("x")),
            index: Box::new(int(0)),
        }),
        expr(ExprKind::With {
            value: Box::new(name("x")),
            fields: vec![("x".into(), name("x"))],
        }),
        expr(ExprKind::If {
            condition: Box::new(bool_(true)),
            then_block: block(name("x")),
            else_block: Some(block(name("x"))),
        }),
        expr(ExprKind::Lambda {
            parameters: vec![],
            body: block(name("x")),
            return_type: Some(TypeExpr::named("x")),
        }),
    ];
    for expression in expressions {
        assert!(
            warnings(vec![
                import(None, &["x"]),
                stmt(StmtKind::Expression(expression))
            ])
            .is_empty()
        );
    }

    let member = expr(ExprKind::Member {
        value: Box::new(name("object")),
        name: "x".into(),
    });
    assert_eq!(
        warnings(vec![
            import(None, &["x"]),
            stmt(StmtKind::Expression(member))
        ])
        .len(),
        1
    );
}

#[test]
fn nested_declarations_and_control_statements_keep_import_references() {
    let mut generic = function("generic", vec![], name("x"));
    generic.type_parameters = vec!["T".into()];
    let class = ClassDecl {
        name: "Holder".into(),
        is_struct: false,
        fields: vec![FieldDecl {
            name: "field".into(),
            annotation: TypeExpr::named("x"),
            default: Some(name("x")),
            mutable: false,
            span: Span::default(),
        }],
        methods: vec![generic.clone()],
        constructor: Some(function("construct", vec![], name("x"))),
        destructor: Some(function("destruct", vec![], name("x"))),
        exported: false,
        type_parameters: vec!["T".into()],
    };
    let statements = vec![
        StmtKind::Class(class),
        StmtKind::Effect(EffectDecl {
            name: "Effect".into(),
            operations: vec![generic.clone()],
            exported: false,
        }),
        StmtKind::ValuePrototype {
            name: "prototype".into(),
            value: name("x"),
            exported: false,
        },
        StmtKind::TypePrototype {
            target: TypeExpr::named("x"),
            methods: vec![generic],
            exported: false,
        },
        StmtKind::Type(TypeDecl {
            name: "Alias".into(),
            target: TypeExpr {
                arguments: vec![TypeExpr::named("x")],
                refinement: Some(Box::new(name("x"))),
                ..TypeExpr::named("List")
            },
            exported: false,
            type_parameters: vec!["T".into()],
        }),
        StmtKind::Binding {
            pattern: Pattern {
                kind: PatternKind::Tuple(vec![
                    pattern("local"),
                    Pattern {
                        kind: PatternKind::Wildcard,
                        span: Span::default(),
                    },
                ]),
                span: Span::default(),
            },
            value: name("x"),
            annotation: Some(TypeExpr::named("x")),
            mutable: false,
        },
        StmtKind::Assignment {
            target: name("x"),
            value: name("x"),
            operator: "=".into(),
        },
        StmtKind::Return(Some(name("x"))),
        StmtKind::If {
            condition: name("x"),
            then_block: block(name("x")),
            else_block: Some(block(name("x"))),
        },
        StmtKind::Repeat {
            count: name("x"),
            body: block(name("x")),
        },
        StmtKind::While {
            condition: name("x"),
            body: block(name("x")),
        },
        StmtKind::Provide {
            effect: "x".into(),
            provider: name("x"),
            body: block(name("x")),
        },
    ];
    for statement in statements {
        assert!(
            warnings(vec![
                import(None, &["x"]),
                stmt(statement),
                stmt(StmtKind::Break),
                stmt(StmtKind::Continue)
            ])
            .is_empty()
        );
    }
    let mut p = quiz(80).entry.program;
    p.statements.insert(0, import(None, &["x"]));
    if let StmtKind::State(state) = &mut p.statements[4].kind {
        state.start.arguments.push(name("x"));
    }
    if let StmtKind::Model(model) = &mut p.statements[5].kind {
        model.properties[0].predicate = expr(ExprKind::Unary {
            operator: "not".into(),
            operand: Box::new(call("Completed", vec![int(0)])),
        });
    }
    assert!(lint(&p).is_empty());
    let generic_call = expr(ExprKind::Call {
        callee: Box::new(name("fn")),
        arguments: vec![Argument {
            value: name("x"),
            mode: Ownership::Ref,
            label: None,
        }],
        type_arguments: vec![TypeExpr::named("x")],
    });
    assert!(
        warnings(vec![
            import(None, &["x"]),
            stmt(StmtKind::Expression(generic_call))
        ])
        .is_empty()
    );
}
