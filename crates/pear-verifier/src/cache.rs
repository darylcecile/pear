use crate::{
    model::verify_model,
    syntax::{Declarations, expression_name, fingerprint},
};
use pear_core::{Diagnostic, Span, ast::*, contracts::*};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

#[derive(Serialize, Deserialize, Default)]
struct Snapshot {
    checked: Option<CheckedProgram>,
    proofs: BTreeMap<String, CachedProof>,
}

#[derive(Serialize, Deserialize)]
struct CachedProof {
    fingerprint: String,
    limit: usize,
    result: ProofResult,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    version: u32,
    checksum: String,
    payload: String,
}

const CACHE_VERSION: u32 = 3;

/// A versioned on-disk store of checked outputs and completed model queries.
pub struct IncrementalCache {
    directory: PathBuf,
}

/// Proof outputs, actually reused query keys, and repeated query keys.
pub type CachedVerification = (Vec<ProofResult>, Vec<String>, Vec<String>);

fn failure(message: impl std::fmt::Display) -> Vec<Diagnostic> {
    vec![Diagnostic::error(
        "P501",
        format!("Incremental cache: {message}"),
        Span::default(),
    )]
}

fn checksum(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}

impl IncrementalCache {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    fn load(&self) -> Result<Snapshot, Vec<Diagnostic>> {
        let bytes = match fs::read(self.directory.join("queries.json")) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Snapshot::default());
            }
            Err(error) => return Err(failure(error)),
        };
        let envelope: Envelope = serde_json::from_slice(&bytes).map_err(failure)?;
        if envelope.version != CACHE_VERSION
            || checksum(envelope.payload.as_bytes()) != envelope.checksum
        {
            return Err(failure(
                "unsupported version or damaged payload; remove this cache directory and retry.",
            ));
        }
        serde_json::from_str(&envelope.payload).map_err(failure)
    }

    fn save(&self, snapshot: &Snapshot) -> Result<(), Vec<Diagnostic>> {
        fs::create_dir_all(&self.directory).map_err(failure)?;
        let payload = serde_json::to_string(snapshot).map_err(failure)?;
        let envelope = Envelope {
            version: CACHE_VERSION,
            checksum: checksum(payload.as_bytes()),
            payload,
        };
        let bytes = serde_json::to_vec(&envelope).map_err(failure)?;
        let pending = self
            .directory
            .join(format!("queries.{}.pending", std::process::id()));
        fs::write(&pending, bytes).map_err(failure)?;
        let result = fs::rename(&pending, self.directory.join("queries.json")).map_err(failure);
        if result.is_err() {
            let _ = fs::remove_file(pending);
        }
        result
    }

    /// Prepare real checker reuse. The checker must validate inferred contracts before skipping.
    /// Cached NodeId outputs are remapped to the current unchanged function syntax.
    pub fn prepare(
        &self,
        entry: &ModuleUnit,
        modules: &BTreeMap<String, ModuleUnit>,
    ) -> Result<Option<(CheckedProgram, BTreeSet<String>)>, Vec<Diagnostic>> {
        let Some(mut previous) = self.load()?.checked else {
            return Ok(None);
        };
        if !previous.diagnostics.is_empty() || previous.entry.source.path != entry.source.path {
            return Ok(None);
        }
        let mut current = CheckedProgram::new(entry.clone());
        current.modules = modules.clone();
        if typing_context(&previous) != typing_context(&current) {
            return Ok(None);
        }
        let old = Declarations::new(&previous);
        let new = Declarations::new(&current);
        let mut reusable = BTreeSet::new();
        let mut ids = BTreeMap::new();
        for (name, function) in &new.functions {
            if let Some(previous_function) = old.functions.get(name)
                && fingerprint(function) == fingerprint(previous_function)
            {
                reusable.insert(format!("body:{}", old.function_name(name)));
                rekey(
                    &serde_json::to_value(previous_function).expect("syntax"),
                    &serde_json::to_value(function).expect("syntax"),
                    &mut ids,
                );
            }
        }
        previous.types = previous
            .types
            .into_iter()
            .filter_map(|(id, value)| ids.get(&id).map(|new| (*new, value)))
            .collect();
        previous.symbols = previous
            .symbols
            .into_iter()
            .filter_map(|(id, value)| ids.get(&id).map(|new| (*new, value)))
            .collect();
        previous.entry = entry.clone();
        previous.modules = modules.clone();
        Ok(Some((previous, reusable)))
    }

    /// Persist and reuse proofs. Reuse lists name only actual cached results or checker skips.
    pub fn verify(
        &mut self,
        program: &CheckedProgram,
        limit: usize,
    ) -> Result<CachedVerification, Vec<Diagnostic>> {
        let mut snapshot = self.load()?;
        let fingerprints = Self::fingerprints(program);
        let declarations = Declarations::new(program);
        let mut reused = program
            .dependencies
            .get("cache:reused")
            .cloned()
            .unwrap_or_default();
        let mut repeated = BTreeSet::new();
        for name in declarations.functions.keys() {
            let name = declarations.function_name(name);
            for prefix in ["type", "body"] {
                let key = format!("{prefix}:{name}");
                if !reused.contains(&key) {
                    repeated.insert(key);
                }
            }
        }
        let mut proofs = vec![];
        let mut cached = BTreeMap::new();
        for (name, model) in &declarations.models {
            let key = format!("proof:{name}");
            let fingerprint = fingerprints[&key].clone();
            let proof = if let Some(previous) = snapshot.proofs.remove(&key)
                && previous.fingerprint == fingerprint
                && previous.limit == limit
                && program.is_ok()
            {
                reused.insert(key.clone());
                previous.result
            } else {
                repeated.insert(key.clone());
                verify_model(program, &declarations, name, model, limit)
            };
            cached.insert(
                key,
                CachedProof {
                    fingerprint,
                    limit,
                    result: proof.clone(),
                },
            );
            proofs.push(proof);
        }
        snapshot.proofs = cached;
        snapshot.checked = Some(program.clone());
        self.save(&snapshot)?;
        Ok((
            proofs,
            reused.into_iter().collect(),
            repeated.into_iter().collect(),
        ))
    }

    /// Compatibility entry point. It executes or reuses proofs with the standard limit.
    pub fn update(
        &mut self,
        program: &CheckedProgram,
    ) -> Result<(Vec<String>, Vec<String>), Vec<Diagnostic>> {
        let (_, reused, repeated) = self.verify(program, 100_000)?;
        Ok((reused, repeated))
    }

    /// Stable query inputs for clients that cache their own actual compiled artifacts.
    /// This method alone never reports any query as reused.
    /// Artifact keys also need generated code, options, toolchain, and runtime ABI identity.
    pub fn fingerprints(program: &CheckedProgram) -> BTreeMap<String, String> {
        let declarations = Declarations::new(program);
        let mut inputs = BTreeMap::new();
        let mut dependencies: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (name, refinement) in &program.refinements {
            inputs.insert(format!("type:{name}"), fingerprint(refinement));
            let mut references = references(&refinement.predicate, program, &declarations, name);
            if let pear_core::types::Type::Named(base, _) = &refinement.base {
                let module = declarations.module_of(name);
                let base = if program.refinements.contains_key(base) {
                    base.clone()
                } else {
                    declarations.resolve(module, base)
                };
                references.insert(format!("type:{base}"));
            }
            dependencies.insert(format!("type:{name}"), references);
        }
        for (name, function) in &declarations.functions {
            let name = declarations.function_name(name);
            let mut signature = (*function).clone();
            signature.body = None;
            inputs.insert(
                format!("type:{name}"),
                fingerprint(&(&signature, program.functions.get(name))),
            );
            dependencies.insert(
                format!("type:{name}"),
                references(&signature, program, &declarations, name)
                    .into_iter()
                    .filter(|key| key.starts_with("type:"))
                    .collect(),
            );
            inputs.insert(format!("body:{name}"), fingerprint(function));
            let mut references = references(function, program, &declarations, name);
            references.insert(format!("type:{name}"));
            dependencies.insert(format!("body:{name}"), references);
            for target in ["native", "wasm", "jit"] {
                let key = format!("code:{name}:{target}");
                inputs.insert(
                    key.clone(),
                    fingerprint(&(target, env!("CARGO_PKG_VERSION"))),
                );
                dependencies.insert(key, BTreeSet::from([format!("body:{name}")]));
            }
        }
        for (name, state) in &declarations.states {
            inputs.insert(format!("body:{name}"), fingerprint(state));
            dependencies.insert(
                format!("body:{name}"),
                references(state, program, &declarations, name),
            );
        }
        for (name, model) in &declarations.models {
            let key = format!("proof:{name}");
            inputs.insert(
                key.clone(),
                fingerprint(&(model, env!("CARGO_PKG_VERSION"), program.is_ok())),
            );
            let mut references = references(model, program, &declarations, name);
            let module = declarations.module_of(name);
            references.insert(format!(
                "body:{}",
                declarations.resolve(module, &model.state)
            ));
            dependencies.insert(key, references);
        }
        for (key, values) in &program.dependencies {
            if key != "cache:reused" {
                dependencies
                    .entry(key.clone())
                    .or_default()
                    .extend(values.iter().cloned());
            }
        }
        let mut fingerprints = BTreeMap::new();
        for key in inputs.keys() {
            let mut closure = BTreeMap::new();
            let mut pending = vec![key.clone()];
            while let Some(dependency) = pending.pop() {
                if closure.contains_key(&dependency) {
                    continue;
                }
                closure.insert(
                    dependency.clone(),
                    inputs
                        .get(&dependency)
                        .cloned()
                        .unwrap_or_else(|| "unresolved".into()),
                );
                if let Some(children) = dependencies.get(&dependency) {
                    pending.extend(children.iter().cloned());
                }
            }
            fingerprints.insert(key.clone(), fingerprint(&closure));
        }
        fingerprints
    }
}

fn typing_context(program: &CheckedProgram) -> String {
    let declarations = Declarations::new(program);
    let signatures: BTreeMap<_, _> = declarations
        .functions
        .iter()
        .map(|(name, function)| {
            let mut signature = (*function).clone();
            signature.body = None;
            (name, signature)
        })
        .collect();
    let declarations: Vec<_> = std::iter::once(&program.entry)
        .chain(program.modules.values())
        .map(|unit| {
            let statements: Vec<_> = unit
                .program
                .statements
                .iter()
                .filter(|statement| {
                    !matches!(statement.kind, StmtKind::Function(_) | StmtKind::Model(_))
                })
                .collect();
            (&unit.program.module, &unit.source.path, statements)
        })
        .collect();
    fingerprint(&(signatures, declarations))
}

fn rekey(old: &Value, new: &Value, ids: &mut BTreeMap<NodeId, NodeId>) {
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => {
            if let (Some(old), Some(new)) = (
                old.get("id").and_then(Value::as_u64),
                new.get("id").and_then(Value::as_u64),
            ) {
                ids.insert(NodeId(old), NodeId(new));
            }
            for (key, old) in old {
                if let Some(new) = new.get(key) {
                    rekey(old, new, ids);
                }
            }
        }
        (Value::Array(old), Value::Array(new)) => {
            for (old, new) in old.iter().zip(new) {
                rekey(old, new, ids);
            }
        }
        _ => {}
    }
}

fn references(
    value: &impl Serialize,
    program: &CheckedProgram,
    declarations: &Declarations<'_>,
    canonical: &str,
) -> BTreeSet<String> {
    fn visit(value: &Value, names: &mut Vec<(String, Option<NodeId>)>) {
        match value {
            Value::Object(fields) => {
                if fields.contains_key("kind")
                    && fields.contains_key("id")
                    && let Ok(expression) = serde_json::from_value::<Expr>(value.clone())
                    && let Some(name) = expression_name(&expression)
                {
                    names.push((name, Some(expression.id)));
                }
                if fields.contains_key("refinement")
                    && let Some(name) = fields.get("name").and_then(Value::as_str)
                {
                    names.push((name.into(), None));
                }
                fields.values().for_each(|child| visit(child, names));
            }
            Value::Array(values) => values.iter().for_each(|child| visit(child, names)),
            _ => {}
        }
    }
    let mut names = vec![];
    visit(
        &serde_json::to_value(value).expect("compiler syntax"),
        &mut names,
    );
    let module = declarations.module_of(canonical);
    let mut result = BTreeSet::new();
    for (name, id) in names {
        let resolved = id
            .and_then(|id| program.symbols.get(&id).cloned())
            .unwrap_or_else(|| declarations.resolve(module, &name));
        if declarations.has_function(&resolved) {
            result.insert(format!("body:{}", declarations.function_name(&resolved)));
        }
        if program.refinements.contains_key(&resolved) {
            result.insert(format!("type:{resolved}"));
        }
        if program.refinements.contains_key(&name) {
            result.insert(format!("type:{name}"));
        }
    }
    result
}
