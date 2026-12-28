mod common;
use common::*;
use pear_core::{ast::*, contracts::ProofStatus};
use pear_verifier::{IncrementalCache, verify};

#[test]
fn associated_helpers_use_their_module_for_calls_and_type_dependencies() {
    for associated in ["Rules.check", "Int.check"] {
        let mut program = quiz(80);
        let method = function(
            "check",
            vec![parameter("s", "Score")],
            call("passed", vec![name("s")]),
        );
        program
            .entry
            .program
            .statements
            .push(stmt(if associated.starts_with("Rules") {
                StmtKind::Class(ClassDecl {
                    name: "Rules".into(),
                    is_struct: false,
                    fields: vec![],
                    methods: vec![method],
                    constructor: None,
                    destructor: None,
                    exported: false,
                    type_parameters: vec![],
                })
            } else {
                StmtKind::TypePrototype {
                    target: TypeExpr::named("Int"),
                    methods: vec![method],
                    exported: false,
                }
            }));
        state(&mut program).transitions[1].guard = Some(call(associated, vec![name("s")]));
        let proof = verify(&program, 1000).remove(0);
        assert_eq!(proof.status, ProofStatus::Proved, "{proof:?}");
        assert_eq!(proof.states, 123);
        let before = IncrementalCache::fingerprints(&program);
        program.refinements.get_mut("__main__.Score").unwrap().upper = Some(99);
        let after = IncrementalCache::fingerprints(&program);
        assert_ne!(
            before[&format!("type:__main__.{associated}")],
            after[&format!("type:__main__.{associated}")]
        );
    }
}
