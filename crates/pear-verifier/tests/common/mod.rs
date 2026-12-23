#![allow(dead_code)]
use pear_core::{SourceFile, Span, ast::*, contracts::*, types::*};
use std::collections::BTreeMap;

pub fn expr(kind: ExprKind) -> Expr {
    Expr::new(kind, Span::default())
}
pub fn stmt(kind: StmtKind) -> Stmt {
    Stmt::new(kind, Span::default())
}
pub fn int(value: i64) -> Expr {
    expr(ExprKind::Literal(Literal::Int(value)))
}
pub fn bool_(value: bool) -> Expr {
    expr(ExprKind::Literal(Literal::Bool(value)))
}
pub fn name(value: &str) -> Expr {
    expr(ExprKind::Name(value.into()))
}
pub fn binary(left: Expr, operator: &str, right: Expr) -> Expr {
    expr(ExprKind::Binary {
        left: Box::new(left),
        operator: operator.into(),
        right: Box::new(right),
    })
}
pub fn call(function: &str, values: Vec<Expr>) -> Expr {
    expr(ExprKind::Call {
        callee: Box::new(name(function)),
        arguments: values
            .into_iter()
            .map(|value| Argument {
                value,
                mode: Ownership::Ref,
                label: None,
            })
            .collect(),
        type_arguments: vec![],
    })
}
pub fn block(value: Expr) -> Block {
    Block {
        statements: vec![stmt(StmtKind::Expression(value))],
        span: Span::default(),
    }
}
pub fn parameter(name: &str, annotation: &str) -> Parameter {
    Parameter {
        name: name.into(),
        annotation: Some(TypeExpr::named(annotation)),
        mode: Ownership::Ref,
        default: None,
        span: Span::default(),
    }
}
pub fn function(name: &str, parameters: Vec<Parameter>, value: Expr) -> FunctionDecl {
    FunctionDecl {
        name: name.into(),
        parameters,
        body: Some(block(value)),
        return_type: Some(TypeExpr::named("Bool")),
        uses: vec![],
        fails: vec![],
        exported: false,
        type_parameters: vec![],
        span: Span::default(),
    }
}
pub fn pattern(value: &str) -> Pattern {
    Pattern {
        kind: PatternKind::Name(value.into()),
        span: Span::default(),
    }
}
pub fn unit(statements: Vec<Stmt>) -> ModuleUnit {
    ModuleUnit {
        source: SourceFile::new("quiz.pr", ""),
        program: Program {
            statements,
            ..Program::default()
        },
    }
}
pub fn quiz(threshold: i64) -> CheckedProgram {
    let predicate = expr(ExprKind::CompareChain {
        operands: vec![int(0), name("self"), int(100)],
        operators: vec!["<=".into(), "<=".into()],
    });
    let state = StateDecl {
        name: "QuizAttempt".into(),
        start: StateTarget {
            name: "Answering".into(),
            arguments: vec![],
        },
        exported: false,
        transitions: vec![
            Transition {
                source: StatePattern {
                    name: "Answering".into(),
                    bindings: vec![],
                },
                event: "Submit".into(),
                parameters: vec![parameter("s", "Score")],
                target: StateTarget {
                    name: "Scored".into(),
                    arguments: vec![name("s")],
                },
                guard: None,
                span: Span::default(),
            },
            Transition {
                source: StatePattern {
                    name: "Scored".into(),
                    bindings: vec!["s".into()],
                },
                event: "Continue".into(),
                parameters: vec![],
                target: StateTarget {
                    name: "Completed".into(),
                    arguments: vec![name("s")],
                },
                guard: Some(call("passed", vec![name("s")])),
                span: Span::default(),
            },
        ],
    };
    let model = ModelDecl {
        name: "QuizCompletion".into(),
        state: "QuizAttempt".into(),
        required: true,
        properties: vec![ModelProperty {
            predicate: binary(
                call("Completed", vec![name("s")]),
                "implies",
                binary(name("s"), ">=", int(80)),
            ),
            kind: "always".into(),
            span: Span::default(),
        }],
    };
    let mut program = CheckedProgram::new(unit(vec![
        stmt(StmtKind::Type(TypeDecl {
            name: "Score".into(),
            target: TypeExpr {
                refinement: Some(Box::new(predicate.clone())),
                ..TypeExpr::named("Int")
            },
            exported: false,
            type_parameters: vec![],
        })),
        stmt(StmtKind::Function(function(
            "passed",
            vec![parameter("score", "Score")],
            binary(name("score"), ">=", int(threshold)),
        ))),
        stmt(StmtKind::Function(function(
            "caller",
            vec![parameter("s", "Score")],
            call("passed", vec![name("s")]),
        ))),
        stmt(StmtKind::State(state)),
        stmt(StmtKind::Model(model)),
    ]));
    program.refinements.insert(
        "__main__.Score".into(),
        Refinement {
            name: "__main__.Score".into(),
            base: Type::Int,
            predicate,
            lower: Some(0),
            upper: Some(100),
        },
    );
    for name in ["passed", "caller"] {
        program.functions.insert(
            format!("__main__.{name}"),
            FunctionType {
                parameters: vec![ParameterType {
                    name: if name == "passed" { "score" } else { "s" }.into(),
                    ty: Type::named("__main__.Score"),
                    mode: Ownership::Ref,
                }],
                returns: Type::Bool,
                uses: Default::default(),
                call_contracts: Default::default(),
                fails: vec![],
                type_parameters: vec![],
            },
        );
    }
    program
}
pub fn state(program: &mut CheckedProgram) -> &mut StateDecl {
    program
        .entry
        .program
        .statements
        .iter_mut()
        .find_map(|statement| {
            if let StmtKind::State(state) = &mut statement.kind {
                Some(state)
            } else {
                None
            }
        })
        .unwrap()
}
pub fn model(program: &mut CheckedProgram) -> &mut ModelDecl {
    program
        .entry
        .program
        .statements
        .iter_mut()
        .find_map(|statement| {
            if let StmtKind::Model(model) = &mut statement.kind {
                Some(model)
            } else {
                None
            }
        })
        .unwrap()
}
pub fn passed(program: &mut CheckedProgram) -> &mut FunctionDecl {
    program
        .entry
        .program
        .statements
        .iter_mut()
        .find_map(|statement| {
            if let StmtKind::Function(function) = &mut statement.kind {
                (function.name == "passed").then_some(function)
            } else {
                None
            }
        })
        .unwrap()
}
pub fn caller(program: &CheckedProgram) -> &FunctionDecl {
    program
        .entry
        .program
        .statements
        .iter()
        .find_map(|statement| {
            if let StmtKind::Function(function) = &statement.kind {
                (function.name == "caller").then_some(function)
            } else {
                None
            }
        })
        .unwrap()
}
pub fn ids(expression: &Expr) -> BTreeMap<NodeId, Type> {
    BTreeMap::from([(expression.id, Type::Bool)])
}
