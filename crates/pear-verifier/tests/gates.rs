mod common;
use common::*;
use pear_core::{Span, ast::*, contracts::*};
use pear_verifier::{IncrementalCache, verify};
use std::{collections::BTreeMap, fs, path::PathBuf};

fn checked_result(program: CheckedProgram, proofs: Vec<ProofResult>) -> CheckResult {
    CheckResult {
        program,
        proofs,
        diagnostics: vec![],
        reused: vec![],
        repeated: vec![],
    }
}

#[test]
fn required_models_need_matching_proved_records_but_optional_models_do_not() {
    let program = quiz(80);
    let proofs = verify(&program, 1000);
    assert_eq!(proofs[0].name, "__main__.QuizCompletion");
    assert!(checked_result(program.clone(), proofs.clone()).is_ok());
    assert!(!checked_result(program.clone(), vec![]).is_ok());
    let mut wrong_name = proofs.clone();
    wrong_name[0].name = "QuizCompletion".into();
    assert!(!checked_result(program.clone(), wrong_name).is_ok());
    for status in [ProofStatus::Incomplete, ProofStatus::Violation] {
        let mut failed = proofs.clone();
        failed[0].status = status;
        failed[0].required = false;
        assert!(!checked_result(program.clone(), failed).is_ok());
    }
    let mut optional = program;
    model(&mut optional).required = false;
    assert!(checked_result(optional, vec![]).is_ok());
    assert!(checked_result(CheckedProgram::new(unit(vec![])), vec![]).is_ok());
}

fn model_unit(module: Option<&str>) -> ModuleUnit {
    let mut unit = unit(vec![
        stmt(StmtKind::State(StateDecl {
            name: "Machine".into(),
            start: StateTarget {
                name: "Idle".into(),
                arguments: vec![],
            },
            transitions: vec![],
            exported: true,
        })),
        stmt(StmtKind::Model(ModelDecl {
            name: "Safety".into(),
            state: "Machine".into(),
            properties: vec![ModelProperty {
                predicate: bool_(true),
                kind: "always".into(),
                span: Span::default(),
            }],
            required: true,
        })),
    ]);
    unit.program.module = module.map(str::to_owned);
    unit
}

#[test]
fn entry_and_imported_model_identities_survive_persistent_cache_hits() {
    let mut program = CheckedProgram::new(model_unit(Some("application")));
    program.modules = BTreeMap::from([
        ("import_alias".into(), model_unit(Some("library"))),
        ("fallback".into(), model_unit(None)),
    ]);
    let directory = PathBuf::from(format!(
        "target/verifier-model-identities-{}",
        std::process::id()
    ));
    let (proofs, _, _) = IncrementalCache::new(directory.clone())
        .verify(&program, 10)
        .unwrap();
    assert_eq!(
        proofs
            .iter()
            .map(|proof| proof.name.as_str())
            .collect::<Vec<_>>(),
        ["application.Safety", "fallback.Safety", "library.Safety",]
    );
    assert!(checked_result(program.clone(), proofs.clone()).is_ok());
    let (cached, reused, _) = IncrementalCache::new(directory.clone())
        .verify(&program, 10)
        .unwrap();
    assert_eq!(cached, proofs);
    assert_eq!(
        reused,
        [
            "proof:application.Safety",
            "proof:fallback.Safety",
            "proof:library.Safety"
        ]
    );
    assert!(checked_result(program.clone(), cached).is_ok());
    assert!(!checked_result(program, proofs[..2].to_vec()).is_ok());
    fs::remove_dir_all(directory).unwrap();
}
