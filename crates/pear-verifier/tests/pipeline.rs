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
    let modules = pear_checker::load_modules(&entry, &[]).unwrap();
    let (previous, reusable) = cache.prepare(&entry, &modules).unwrap().unwrap();
    let changed = pear_checker::check_reusing(entry, modules, &previous, &reusable);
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
fn async_call_keeps_import_live_and_invalidates_spawn_body() {
    let text = "import std.files.{read}\nfn run() {scope {let job=spawn read(\"book\")\nlog(try await job)}}";
    let original = pear_checker::check(parse(text), BTreeMap::new());
    let changed = parse(&text.replace("spawn", "async"));
    assert!(pear_verifier::lint(&changed.program).is_empty());
    let directory = PathBuf::from(format!("target/verifier-async-{}", std::process::id()));
    let mut cache = IncrementalCache::new(directory.clone());
    cache.update(&original).unwrap();
    let (previous, reusable) = cache.prepare(&changed, &original.modules).unwrap().unwrap();
    assert!(!reusable.contains("body:__main__.run"));
    let updated =
        pear_checker::check_reusing(changed, original.modules.clone(), &previous, &reusable);
    assert!(updated.is_ok(), "{:?}", updated.diagnostics);
    let code = |p| IncrementalCache::fingerprints(p)["code:__main__.run:native"].clone();
    assert_ne!(code(&original), code(&updated));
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

#[test]
fn imported_struct_invalidates_class_cache_and_tracks_defaults() {
    let check = |decl: &str| {
        let entry = parse("import sizes.{Size}\nfn height() -> Nat { Size(80).rows }");
        let sizes = parse(&format!("module sizes\nexport {decl}"));
        let checked = pear_checker::check(entry, BTreeMap::from([("sizes".into(), sizes)]));
        assert!(checked.is_ok(), "{:?}", checked.diagnostics);
        checked
    };
    let class = check("class Size { construct(columns: Nat, rows: Nat = 24) }");
    let value = check("struct Size(columns: Nat, rows: Nat = 24)");
    let edited = check("struct Size(columns: Nat, rows: Nat = 32)");
    let directory = PathBuf::from(format!("target/verifier-struct-{}", std::process::id()));
    let mut cache = IncrementalCache::new(directory.clone());
    cache.update(&class).unwrap();
    assert!(
        cache
            .prepare(&class.entry, &class.modules)
            .unwrap()
            .is_some()
    );
    assert!(
        cache
            .prepare(&value.entry, &value.modules)
            .unwrap()
            .is_none()
    );
    fs::remove_dir_all(directory).unwrap();
    let caller = |p| IncrementalCache::fingerprints(p)["code:__main__.height:native"].clone();
    assert_ne!(caller(&class), caller(&value));
    assert_ne!(caller(&value), caller(&edited));
}

#[test]
fn prototype_cache_queries_follow_the_checked_target_and_its_callers() {
    let directory = PathBuf::from(format!("target/verifier-prototype-{}", std::process::id()));
    let entry =
        "import extensions as extensions\nfn caller(value: String) -> String { value.exclaim() }";
    let module =
        "module extensions\nexport prototype String { fn exclaim() -> String { self + \"!\" } }";
    let original = pear_checker::check(
        parse(entry),
        BTreeMap::from([("extensions".into(), parse(module))]),
    );
    assert!(original.is_ok(), "{:?}", original.diagnostics);
    let changed = pear_checker::check(
        parse(entry),
        BTreeMap::from([("extensions".into(), parse(&module.replace('!', "?")))]),
    );
    assert!(changed.is_ok(), "{:?}", changed.diagnostics);
    let before = IncrementalCache::fingerprints(&original);
    let after = IncrementalCache::fingerprints(&changed);
    for name in ["String.exclaim", "__main__.caller"] {
        assert_eq!(
            before[&format!("type:{name}")],
            after[&format!("type:{name}")]
        );
        assert_ne!(
            before[&format!("body:{name}")],
            after[&format!("body:{name}")]
        );
        assert_ne!(
            before[&format!("code:{name}:jit")],
            after[&format!("code:{name}:jit")]
        );
    }
    let mut cache = IncrementalCache::new(directory.clone());
    cache.verify(&original, 1000).unwrap();
    let fresh = pear_checker::check(
        parse(entry),
        BTreeMap::from([("extensions".into(), parse(module))]),
    );
    let (previous, reusable) = cache
        .prepare(&fresh.entry, &fresh.modules)
        .unwrap()
        .unwrap();
    assert!(reusable.contains("body:String.exclaim"));
    let reused = pear_checker::check_reusing(fresh.entry, fresh.modules, &previous, &reusable);
    assert!(reused.is_ok(), "{:?}", reused.diagnostics);
    assert!(reused.dependencies["cache:reused"].contains("body:String.exclaim"));
    fs::remove_dir_all(directory).unwrap();
}
