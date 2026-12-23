use pear_core::{SourceFile, contracts::*};
use pear_verifier::IncrementalCache;
use std::{collections::BTreeMap, fs, path::PathBuf};

const QUIZ: &str = r#"
type Score = Int{ 0 <= self <= 100 }
fn passed(s: Score) -> Bool { s >= 80 }
fn caller(s: Score) -> Bool { passed(s) }
state QuizAttempt {
  start Answering
  Answering on Submit(s: Score) -> Scored(s)
  Scored(s) on Continue if passed(s) -> Completed(s)
}
model QuizCompletion for QuizAttempt {
  always Completed(s) implies s >= 80
}
"#;

fn parse(text: &str) -> ModuleUnit {
    let source = SourceFile::new("pipeline-quiz.pr", text);
    let program = pear_parser::parse(&source).unwrap();
    ModuleUnit { source, program }
}

#[test]
fn real_checker_skips_unchanged_caller_but_proof_rechecks_changed_callee() {
    let directory = PathBuf::from(format!("target/verifier-pipeline-{}", std::process::id()));
    let mut cache = IncrementalCache::new(directory.clone());
    let original = pear_checker::check(parse(QUIZ), BTreeMap::new());
    assert!(original.is_ok(), "{:?}", original.diagnostics);
    let (proofs, _, _) = cache.verify(&original, 1000).unwrap();
    assert_eq!(proofs[0].status, ProofStatus::Proved, "{proofs:?}");
    assert_eq!(proofs[0].states, 123);
    let entry = parse(&QUIZ.replacen("s >= 80", "s >= 79", 1));
    let (previous, reusable) = cache.prepare(&entry, &BTreeMap::new()).unwrap().unwrap();
    let changed = pear_checker::check_reusing(entry, BTreeMap::new(), &previous, &reusable);
    assert!(changed.is_ok(), "{:?}", changed.diagnostics);
    assert!(changed.dependencies["cache:reused"].contains("type:__main__.caller"));
    assert!(!changed.dependencies["cache:reused"].contains("type:__main__.passed"));
    let (proofs, reused, repeated) = cache.verify(&changed, 1000).unwrap();
    assert_eq!(proofs[0].status, ProofStatus::Violation);
    assert!(proofs[0].trace.last().unwrap().contains("Completed(79)"));
    assert!(reused.contains(&"type:__main__.caller".into()));
    assert!(repeated.contains(&"proof:__main__.QuizCompletion".into()));
    let entry = parse(QUIZ);
    let (_, _, repeated) = cache
        .verify(&pear_checker::check(entry, BTreeMap::new()), 1000)
        .unwrap();
    assert!(repeated.contains(&"proof:__main__.QuizCompletion".into()));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn parsed_import_warning_does_not_count_a_shadowed_parameter_use() {
    let source = SourceFile::new(
        "imports.pr",
        "import tools as tools\nimport models.{Used, Hidden}\nfn f(Hidden: Int) -> Used { tools.make(Hidden) }\n",
    );
    let program = pear_parser::parse(&source).unwrap();
    let warnings = pear_verifier::lint(&program);
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].message, "Unused import: Hidden.");
    assert_eq!(warnings[0].span.start.line, 2);
}
