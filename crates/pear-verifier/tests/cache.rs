mod common;
use common::*;
use pear_core::{ast::*, contracts::*, types::Type};
use pear_verifier::IncrementalCache;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct CacheDirectory(PathBuf);
impl CacheDirectory {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = PathBuf::from(format!(
            "target/verifier-cache-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn cache(&self) -> IncrementalCache {
        IncrementalCache::new(self.0.clone())
    }
}
impl Drop for CacheDirectory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn proof_results_persist_and_body_edits_invalidate_transitive_proofs_not_signatures() {
    let directory = CacheDirectory::new();
    let mut original = quiz(80);
    state(&mut original).transitions[1].guard = Some(call("caller", vec![name("s")]));
    let mut cache = directory.cache();
    let (proofs, reused, repeated) = cache.verify(&original, 1000).unwrap();
    assert_eq!(proofs[0].status, ProofStatus::Proved);
    assert!(reused.is_empty());
    assert!(repeated.contains(&"proof:__main__.QuizCompletion".into()));
    let (again, reused, repeated) = directory.cache().verify(&original, 1000).unwrap();
    assert_eq!(proofs, again);
    assert_eq!(reused, ["proof:__main__.QuizCompletion"]);
    assert!(repeated.contains(&"body:__main__.caller".into()));
    let original_fingerprints = IncrementalCache::fingerprints(&original);
    let mut changed = quiz(79);
    state(&mut changed).transitions[1].guard = Some(call("caller", vec![name("s")]));
    let changed_fingerprints = IncrementalCache::fingerprints(&changed);
    assert_eq!(
        original_fingerprints["type:__main__.caller"],
        changed_fingerprints["type:__main__.caller"]
    );
    assert_ne!(
        original_fingerprints["body:__main__.caller"],
        changed_fingerprints["body:__main__.caller"]
    );
    assert_ne!(
        original_fingerprints["code:__main__.caller:native"],
        changed_fingerprints["code:__main__.caller:native"]
    );
    assert_ne!(
        changed_fingerprints["code:__main__.caller:native"],
        changed_fingerprints["code:__main__.caller:wasm"]
    );
    let (proofs, reused, repeated) = cache.verify(&changed, 1000).unwrap();
    assert_eq!(proofs[0].status, ProofStatus::Violation);
    assert!(proofs[0].trace.last().unwrap().contains("Completed(79)"));
    assert!(reused.is_empty());
    assert!(repeated.contains(&"proof:__main__.QuizCompletion".into()));
    let (proofs, reused, _) = cache.verify(&changed, 2).unwrap();
    assert!(reused.is_empty());
    assert_eq!(proofs[0].status, ProofStatus::Incomplete);
}

#[test]
fn prepare_rekeys_unchanged_outputs_and_never_claims_checker_work_it_did_not_skip() {
    let directory = CacheDirectory::new();
    let mut old = quiz(80);
    let expression = match &caller(&old).body.as_ref().unwrap().statements[0].kind {
        StmtKind::Expression(expression) => expression,
        _ => unreachable!(),
    };
    let old_id = expression.id;
    old.types.insert(old_id, Type::Bool);
    old.symbols.insert(old_id, "__main__.passed".into());
    assert!(
        directory
            .cache()
            .prepare(&old.entry, &old.modules)
            .unwrap()
            .is_none()
    );
    directory.cache().verify(&old, 1000).unwrap();
    let mut current = quiz(79);
    let (previous, reusable) = directory
        .cache()
        .prepare(&current.entry, &current.modules)
        .unwrap()
        .unwrap();
    let expression = match &caller(&current).body.as_ref().unwrap().statements[0].kind {
        StmtKind::Expression(expression) => expression,
        _ => unreachable!(),
    };
    assert_ne!(old_id, expression.id);
    assert_eq!(previous.types.get(&expression.id), Some(&Type::Bool));
    assert_eq!(
        previous.symbols.get(&expression.id).map(String::as_str),
        Some("__main__.passed")
    );
    assert_eq!(reusable, BTreeSet::from(["body:__main__.caller".into()]));
    current.dependencies.insert(
        "cache:reused".into(),
        BTreeSet::from(["type:__main__.caller".into(), "body:__main__.caller".into()]),
    );
    let (_, reused, repeated) = directory.cache().verify(&current, 1000).unwrap();
    assert!(reused.contains(&"type:__main__.caller".into()));
    assert!(!repeated.contains(&"body:__main__.caller".into()));
    passed(&mut current).return_type = Some(TypeExpr::named("Int"));
    assert!(
        directory
            .cache()
            .prepare(&current.entry, &current.modules)
            .unwrap()
            .is_none()
    );
}

#[test]
fn fingerprints_ignore_ids_positions_and_include_refinement_and_import_dependencies() {
    let first = quiz(80);
    let mut fresh = quiz(80);
    fresh.entry.program.statements[1].span.start.line = 200;
    assert_eq!(
        IncrementalCache::fingerprints(&first),
        IncrementalCache::fingerprints(&fresh)
    );
    fresh.refinements.get_mut("__main__.Score").unwrap().upper = Some(99);
    assert_ne!(
        IncrementalCache::fingerprints(&first)["proof:__main__.QuizCompletion"],
        IncrementalCache::fingerprints(&fresh)["proof:__main__.QuizCompletion"]
    );
    let mut imported = quiz(80);
    let mut module = unit(vec![stmt(StmtKind::Function(function(
        "passed",
        vec![parameter("s", "Score")],
        binary(name("s"), ">=", int(80)),
    )))]);
    module.program.module = Some("rules".into());
    imported.modules.insert("rules".into(), module);
    imported.entry.program.statements.insert(
        0,
        stmt(StmtKind::Import(Import {
            module: "rules".into(),
            runtime_binding: false,
            alias: Some("r".into()),
            names: vec![],
        })),
    );
    state(&mut imported).transitions[1].guard = Some(call("r.passed", vec![name("s")]));
    let before = IncrementalCache::fingerprints(&imported);
    if let StmtKind::Function(function) = &mut imported
        .modules
        .get_mut("rules")
        .unwrap()
        .program
        .statements[0]
        .kind
    {
        function.body = Some(block(binary(name("s"), ">=", int(79))));
    }
    assert_ne!(
        before["proof:__main__.QuizCompletion"],
        IncrementalCache::fingerprints(&imported)["proof:__main__.QuizCompletion"]
    );
}

#[test]
fn malformed_versioned_payloads_and_io_errors_are_diagnostics() {
    let directory = CacheDirectory::new();
    fs::write(directory.0.join("queries.json"), "not json").unwrap();
    assert_eq!(
        directory.cache().update(&quiz(80)).unwrap_err()[0].code,
        "P501"
    );
    fs::remove_file(directory.0.join("queries.json")).unwrap();
    directory.cache().update(&quiz(80)).unwrap();
    let mut envelope: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.0.join("queries.json")).unwrap()).unwrap();
    let version = envelope["version"].clone();
    envelope["version"] = 999.into();
    fs::write(
        directory.0.join("queries.json"),
        serde_json::to_vec(&envelope).unwrap(),
    )
    .unwrap();
    assert!(directory.cache().update(&quiz(80)).is_err());
    envelope["version"] = version;
    envelope["payload"] = "{}".into();
    fs::write(
        directory.0.join("queries.json"),
        serde_json::to_vec(&envelope).unwrap(),
    )
    .unwrap();
    assert!(directory.cache().update(&quiz(80)).is_err());
    let file = directory.0.join("not-a-directory");
    fs::write(&file, "").unwrap();
    assert!(IncrementalCache::new(file).update(&quiz(80)).is_err());
    fs::remove_file(directory.0.join("queries.json")).unwrap();
    fs::create_dir(directory.0.join("queries.json")).unwrap();
    assert!(directory.cache().update(&quiz(80)).is_err());
}

#[test]
fn separate_sources_errors_and_removed_models_are_not_reused() {
    let directory = CacheDirectory::new();
    let mut p = quiz(80);
    directory.cache().update(&p).unwrap();
    let mut entry = p.entry.clone();
    entry.source.path = "other.pr".into();
    assert!(
        directory
            .cache()
            .prepare(&entry, &BTreeMap::new())
            .unwrap()
            .is_none()
    );
    p.diagnostics.push(pear_core::Diagnostic::error(
        "P100",
        "bad",
        Default::default(),
    ));
    let (proofs, reused, _) = directory.cache().verify(&p, 100_000).unwrap();
    assert_eq!(proofs[0].status, ProofStatus::Incomplete);
    assert!(reused.is_empty());
    assert!(
        directory
            .cache()
            .prepare(&p.entry, &p.modules)
            .unwrap()
            .is_none()
    );
    p.diagnostics.clear();
    p.entry
        .program
        .statements
        .retain(|statement| !matches!(statement.kind, StmtKind::Model(_)));
    assert!(directory.cache().verify(&p, 1000).unwrap().0.is_empty());
}

#[test]
fn refinement_alias_dependencies_and_associated_function_keys_are_transitive() {
    let mut p = quiz(80);
    p.refinements.insert(
        "__main__.Alias".into(),
        pear_core::types::Refinement {
            name: "__main__.Alias".into(),
            base: Type::named("Score"),
            predicate: bool_(true),
            lower: None,
            upper: None,
        },
    );
    state(&mut p).transitions[0].parameters[0].annotation = Some(TypeExpr::named("Alias"));
    let before = IncrementalCache::fingerprints(&p);
    p.refinements.get_mut("__main__.Score").unwrap().upper = Some(99);
    let after = IncrementalCache::fingerprints(&p);
    assert_ne!(
        before["type:__main__.passed"],
        after["type:__main__.passed"]
    );
    assert_ne!(
        before["proof:__main__.QuizCompletion"],
        after["proof:__main__.QuizCompletion"]
    );
    let class = ClassDecl {
        name: "Rules".into(),
        is_struct: false,
        fields: vec![],
        methods: vec![function("check", vec![], bool_(true))],
        constructor: Some(function("construct", vec![], bool_(true))),
        destructor: Some(function("destruct", vec![], bool_(true))),
        exported: false,
        type_parameters: vec![],
    };
    p.entry
        .program
        .statements
        .push(stmt(StmtKind::Class(class)));
    p.entry
        .program
        .statements
        .push(stmt(StmtKind::TypePrototype {
            target: TypeExpr::named("Int"),
            methods: vec![function("positive", vec![], bool_(true))],
            exported: false,
        }));
    let fingerprints = IncrementalCache::fingerprints(&p);
    for name in [
        "Rules.check",
        "Rules.construct",
        "Rules.destruct",
        "Int.positive",
    ] {
        assert!(fingerprints.contains_key(&format!("code:__main__.{name}:jit")));
    }
}

#[test]
fn named_and_default_imports_resolve_actual_foreign_bodies() {
    let mut p = quiz(80);
    let mut foreign = unit(vec![stmt(StmtKind::Function(function(
        "accept",
        vec![parameter("s", "Int")],
        binary(name("s"), ">=", int(80)),
    )))]);
    foreign.program.module = Some("rules.nested".into());
    p.modules.insert("rules.nested".into(), foreign);
    p.entry.program.statements.insert(
        0,
        stmt(StmtKind::Import(Import {
            module: "rules.nested".into(),
            alias: None,
            runtime_binding: false,
            names: vec![],
        })),
    );
    p.entry.program.statements.insert(
        0,
        stmt(StmtKind::Import(Import {
            module: "rules.nested".into(),
            alias: None,
            runtime_binding: false,
            names: vec!["accept".into()],
        })),
    );
    let directory = CacheDirectory::new();
    for guard in [
        call("accept", vec![name("s")]),
        expr(ExprKind::Call {
            callee: Box::new(expr(ExprKind::Member {
                value: Box::new(name("rules.nested")),
                name: "accept".into(),
            })),
            arguments: vec![Argument {
                value: name("s"),
                mode: Ownership::Ref,
                label: None,
            }],
            type_arguments: vec![],
        }),
    ] {
        state(&mut p).transitions[1].guard = Some(guard);
        let (proofs, _, _) = directory.cache().verify(&p, 1000).unwrap();
        assert_eq!(proofs[0].states, 123);
        assert!(
            proofs[0]
                .dependencies
                .contains(&"body:rules.nested.accept".into())
        );
    }
}

#[test]
fn cache_write_failure_is_reported_and_external_dependency_cycles_terminate() {
    let directory = CacheDirectory::new();
    fs::create_dir(
        directory
            .0
            .join(format!("queries.{}.pending", std::process::id())),
    )
    .unwrap();
    assert_eq!(
        directory.cache().update(&quiz(80)).unwrap_err()[0].code,
        "P501"
    );
    let mut p = quiz(80);
    p.dependencies.insert(
        "body:__main__.passed".into(),
        BTreeSet::from(["external:rules".into(), "body:__main__.caller".into()]),
    );
    p.dependencies.insert(
        "body:__main__.caller".into(),
        BTreeSet::from(["body:__main__.passed".into()]),
    );
    assert!(IncrementalCache::fingerprints(&p).contains_key("proof:__main__.QuizCompletion"));
    let refinement = p.refinements.remove("__main__.Score").unwrap();
    p.refinements.insert("Score".into(), refinement);
    assert!(IncrementalCache::fingerprints(&p).contains_key("type:Score"));
}
