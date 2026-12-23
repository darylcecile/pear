mod common;
use common::*;
use pear_core::{Span, ast::*, contracts::ProofStatus};
use pear_verifier::verify;

#[test]
fn returns_inside_value_expressions_are_not_mistaken_for_local_values() {
    let returning = Block {
        statements: vec![stmt(StmtKind::Return(Some(bool_(false))))],
        ..Block::default()
    };
    for expression in [
        expr(ExprKind::If {
            condition: Box::new(bool_(true)),
            then_block: returning.clone(),
            else_block: None,
        }),
        expr(ExprKind::Match {
            value: Box::new(int(1)),
            arms: vec![MatchArm {
                pattern: pattern("s"),
                body: returning,
                guard: None,
                span: Span::default(),
            }],
        }),
    ] {
        let mut program = quiz(80);
        passed(&mut program).body = Some(Block {
            statements: vec![
                stmt(StmtKind::Binding {
                    pattern: pattern("value"),
                    value: expression,
                    annotation: None,
                    mutable: false,
                }),
                stmt(StmtKind::Expression(bool_(true))),
            ],
            ..Block::default()
        });
        let proof = verify(&program, 1000).remove(0);
        assert_eq!(proof.status, ProofStatus::Incomplete);
        assert!(proof.reason.contains("nonlocal return"));
    }
}
