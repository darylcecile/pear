mod common;
use common::*;
use pear_core::{ast::*, contracts::ProofStatus, types::Type};
use pear_verifier::verify;

fn nat(value: u64) -> Expr {
    expr(ExprKind::Literal(Literal::Nat(value)))
}

#[test]
fn natural_domains_and_arithmetic_preserve_unsigned_overflow_rules() {
    let mut program = quiz(80);
    program.refinements.get_mut("__main__.Score").unwrap().base = Type::Nat;
    assert_eq!(verify(&program, 1000)[0].states, 123);
    for (left, operator, right, expected) in [
        (3, "+", 4, 7),
        (4, "-", 3, 1),
        (3, "*", 4, 12),
        (12, "/", 4, 3),
        (5, "%", 3, 2),
        (3, "**", 4, 81),
    ] {
        state(&mut program).transitions[0].guard = Some(binary(
            binary(nat(left), operator, nat(right)),
            "==",
            nat(expected),
        ));
        assert_eq!(verify(&program, 1000)[0].status, ProofStatus::Proved);
    }
    state(&mut program).transitions[0].guard = Some(binary(
        expr(ExprKind::Unary {
            operator: "+".into(),
            operand: Box::new(nat(1)),
        }),
        "==",
        nat(1),
    ));
    assert_eq!(verify(&program, 1000)[0].states, 123);
    for (left, operator, right) in [
        (0, "-", 1),
        (u64::MAX, "+", 1),
        (1, "/", 0),
        (1, "**", u64::MAX),
        (1, "unknown", 2),
    ] {
        state(&mut program).transitions[0].guard = Some(binary(
            binary(nat(left), operator, nat(right)),
            "==",
            nat(0),
        ));
        assert_eq!(verify(&program, 1000)[0].status, ProofStatus::Incomplete);
    }
}
