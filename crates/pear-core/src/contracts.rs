use crate::{
    Diagnostic, SourceFile,
    ast::{NodeId, Program, StmtKind},
    diagnostic::has_errors,
    types::{FunctionType, Refinement, Type},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModuleUnit {
    pub source: SourceFile,
    pub program: Program,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CheckedProgram {
    pub entry: ModuleUnit,
    pub modules: BTreeMap<String, ModuleUnit>,
    pub types: BTreeMap<NodeId, Type>,
    /// Concrete types that cannot be implicitly copied. The checker populates this.
    #[serde(default)]
    pub linear_types: BTreeSet<Type>,
    /// Canonical class names and resolved declaration field types. Generic
    /// variables require substitution from the concrete nominal type at use.
    #[serde(default)]
    pub fields: BTreeMap<String, BTreeMap<String, Type>>,
    /// Canonical state machine -> stage -> resolved payload element types.
    /// State schemas are separate from class fields to avoid namespace overlap.
    #[serde(default)]
    pub state_fields: BTreeMap<String, BTreeMap<String, Vec<Type>>>,
    pub functions: BTreeMap<String, FunctionType>,
    pub refinements: BTreeMap<String, Refinement>,
    /// Resolved canonical names. A Provide statement's own ID maps to its effect.
    pub symbols: BTreeMap<NodeId, String>,
    pub diagnostics: Vec<Diagnostic>,
    pub dependencies: BTreeMap<String, BTreeSet<String>>,
}

impl CheckedProgram {
    pub fn new(entry: ModuleUnit) -> Self {
        Self {
            entry,
            modules: BTreeMap::new(),
            types: BTreeMap::new(),
            linear_types: BTreeSet::new(),
            fields: BTreeMap::new(),
            state_fields: BTreeMap::new(),
            functions: BTreeMap::new(),
            refinements: BTreeMap::new(),
            symbols: BTreeMap::new(),
            diagnostics: vec![],
            dependencies: BTreeMap::new(),
        }
    }

    pub fn is_ok(&self) -> bool {
        !has_errors(&self.diagnostics)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProofStatus {
    Proved,
    Violation,
    Incomplete,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProofResult {
    pub name: String,
    pub status: ProofStatus,
    pub states: usize,
    pub reachable: BTreeMap<String, usize>,
    pub trace: Vec<String>,
    pub reason: String,
    pub required: bool,
    pub dependencies: Vec<String>,
}

impl ProofResult {
    pub fn blocks_execution(&self) -> bool {
        self.required && self.status != ProofStatus::Proved
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CheckResult {
    pub program: CheckedProgram,
    pub proofs: Vec<ProofResult>,
    pub diagnostics: Vec<Diagnostic>,
    pub reused: Vec<String>,
    pub repeated: Vec<String>,
}

impl CheckResult {
    pub fn is_ok(&self) -> bool {
        if !self.program.is_ok()
            || has_errors(&self.diagnostics)
            || self.proofs.iter().any(ProofResult::blocks_execution)
        {
            return false;
        }
        let proved: BTreeSet<_> = self
            .proofs
            .iter()
            .filter(|proof| proof.status == ProofStatus::Proved)
            .map(|proof| proof.name.as_str())
            .collect();
        std::iter::once(("__main__", &self.program.entry))
            .chain(
                self.program
                    .modules
                    .iter()
                    .map(|(name, unit)| (name.as_str(), unit)),
            )
            .all(|(fallback, unit)| {
                let module = unit.program.module.as_deref().unwrap_or(fallback);
                unit.program.statements.iter().all(|statement| {
                    let StmtKind::Model(model) = &statement.kind else {
                        return true;
                    };
                    !model.required || proved.contains(format!("{module}.{}", model.name).as_str())
                })
            })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    #[default]
    Native,
    Wasm,
    Jit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildOptions {
    pub target: Target,
    pub output: Option<PathBuf>,
    pub optimize: u8,
    pub debug: bool,
    pub cache_dir: PathBuf,
    pub record_path: Option<PathBuf>,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            target: Target::Native,
            output: None,
            optimize: 0,
            debug: false,
            cache_dir: ".pear-cache".into(),
            record_path: None,
        }
    }
}

impl BuildOptions {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.optimize > 3 {
            Err("optimization level must be from zero through three")
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildArtifact {
    pub path: PathBuf,
    pub target: Target,
    pub llvm_ir: Option<PathBuf>,
    pub generated_c: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunResult {
    pub exit_code: i32,
    /// An unhandled error, distinct from an intentional nonzero program status.
    pub runtime_failed: bool,
    pub stdout: String,
    pub stderr: String,
    pub startup_seconds: f64,
    pub execution_seconds: f64,
    pub compiled_functions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toolchain {
    pub clang: PathBuf,
    pub llvm_library: PathBuf,
    pub wasm_ld: Option<PathBuf>,
    pub wasi_sysroot: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckOptions {
    pub search_paths: Vec<PathBuf>,
    pub proof_limit: usize,
    pub cache_dir: Option<PathBuf>,
}

impl Default for CheckOptions {
    fn default() -> Self {
        Self {
            search_paths: vec![],
            proof_limit: 100_000,
            cache_dir: Some(".pear-cache".into()),
        }
    }
}

impl CheckOptions {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.proof_limit == 0 {
            Err("proof limit must be positive")
        } else {
            Ok(())
        }
    }
}
