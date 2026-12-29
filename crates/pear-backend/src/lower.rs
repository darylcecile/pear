mod analysis;
mod boundary;
mod emit;
mod facts;
mod reach;

#[cfg(test)]
#[path = "../tests/support/lookup.rs"]
mod lookup_tests;

use crate::{Result, error};
use pear_core::{ast::*, contracts::CheckedProgram};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

mod check;
mod ir;
mod llvm;
mod pauses;

use ir::{Arg, Code};
pub(crate) fn symbol(name: &str) -> String {
    let mut result = String::from("pear_fn_");
    for byte in name.bytes() {
        result.push_str(&format!("{byte:02x}"));
    }
    result
}

#[derive(Clone)]
enum Body {
    Function(FunctionDecl),
    Lambda(FunctionDecl, NodeId),
    Script(Block, Vec<String>),
    Constructor(std::rc::Rc<ClassDecl>),
    Refinement(Expr),
    State(StateDecl),
    Event(StateDecl, String),
    Effect(String, pear_core::types::Type),
    Primitive(String),
    Result(bool),
}

#[derive(Clone)]
struct Definition {
    name: String,
    module: String,
    parameters: Vec<Parameter>,
    fields: Vec<String>,
    body: Body,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Full,
    Direct,
    Wrapper,
}

pub(crate) struct Function {
    pub name: String,
    pub symbol: String,
    pub modes: String,
    infallible: bool,
    direct: Code,
    wrapper: Code,
    descriptors: boundary::Descriptors,
    resume: Option<Code>,
}

impl Function {
    pub fn infallible(&self) -> bool {
        self.infallible
    }

    pub fn resumable(&self) -> bool {
        self.resume.is_some()
    }
    pub fn fingerprint(&self, debug: bool) -> String {
        let mut key = format!(
            "{}:{}:{:?}",
            self.modes, self.infallible, self.descriptors.definitions
        );
        self.direct.write_key(&mut key, debug);
        self.wrapper.write_key(&mut key, debug);
        if let Some(body) = &self.resume {
            key.push_str("resume");
            body.write_key(&mut key, debug);
        }
        for (name, helper) in &self.descriptors.helpers {
            write!(key, "helper:{name:?}").unwrap();
            helper.write_key(&mut key, debug);
        }
        key
    }
}

pub(crate) struct Lowered {
    pub functions: BTreeMap<String, Function>,
    pub dependencies: BTreeMap<String, String>,
}

impl Lowered {
    pub fn uses_scheduler(&self) -> bool {
        self.functions.values().any(|f| {
            f.direct
                .calls()
                .any(|(name, _)| matches!(name, "pear_async" | "pear_async_invoke"))
        })
    }
}

struct Catalog<'a> {
    checked: &'a CheckedProgram,
    definitions: BTreeMap<String, Definition>,
    lambdas: BTreeMap<String, BTreeMap<NodeId, usize>>,
    layouts: BTreeMap<String, facts::Layout>,
    globals: BTreeSet<String>,
    mutable_globals: bool,
    effects: BTreeSet<String>,
}

fn parameter(name: &str, mode: Ownership) -> Parameter {
    Parameter {
        name: name.into(),
        mode,
        annotation: None,
        default: None,
        span: Default::default(),
    }
}

fn pattern_names(pattern: &Pattern, names: &mut Vec<String>) {
    match &pattern.kind {
        PatternKind::Name(name) => names.push(name.clone()),
        PatternKind::Tuple(patterns)
        | PatternKind::Variant {
            arguments: patterns,
            ..
        } => {
            for pattern in patterns {
                pattern_names(pattern, names);
            }
        }
        _ => {}
    }
}

impl Catalog<'_> {
    fn effect_operation(&self, name: &str) -> Option<(String, String)> {
        if self.definitions.contains_key(name) {
            return None;
        }
        let (effect, operation) = name.rsplit_once('.')?;
        if self.effects.contains(effect)
            || self
                .checked
                .functions
                .get(name)
                .is_some_and(|signature| signature.uses.contains(effect))
        {
            Some((effect.into(), operation.into()))
        } else {
            None
        }
    }

    fn insert(
        &mut self,
        module: &str,
        name: String,
        fields: Vec<String>,
        body: Body,
        parameters: Vec<Parameter>,
    ) {
        self.definitions.insert(
            name.clone(),
            Definition {
                name,
                module: module.into(),
                parameters,
                fields,
                body,
            },
        );
    }

    fn declarations(&mut self, module: &str, statements: &[Stmt]) -> Result<()> {
        for statement in statements {
            match &statement.kind {
                StmtKind::Function(function) => {
                    self.insert(
                        module,
                        format!("{module}.{}", function.name),
                        vec![],
                        Body::Function(function.clone()),
                        function.parameters.clone(),
                    );
                }
                StmtKind::Class(class) => {
                    let name = format!("{module}.{}", class.name);
                    let mut fields: Vec<String> = class
                        .fields
                        .iter()
                        .map(|field| field.name.clone())
                        .collect();
                    let parameters = class
                        .constructor
                        .as_ref()
                        .map(|c| c.parameters.clone())
                        .unwrap_or_default();
                    for parameter in &parameters {
                        if !fields.contains(&parameter.name) {
                            fields.push(parameter.name.clone());
                        }
                    }
                    self.insert(
                        module,
                        name.clone(),
                        fields.clone(),
                        Body::Constructor(std::rc::Rc::new(class.clone())),
                        parameters,
                    );
                    if let Some(layout) = self.record_layout(&name, class, &fields) {
                        self.layouts.insert(name.clone(), layout);
                    }
                    for method in class.methods.iter().chain(class.destructor.iter()) {
                        let mut parameters = vec![parameter("self", Ownership::Ref)];
                        parameters.extend(method.parameters.clone());
                        let method_name = if class.destructor.as_ref() == Some(method) {
                            "destruct"
                        } else {
                            &method.name
                        };
                        self.insert(
                            module,
                            format!("{name}.{method_name}"),
                            fields.clone(),
                            Body::Function(method.clone()),
                            parameters,
                        );
                    }
                }
                StmtKind::TypePrototype {
                    target: _, methods, ..
                } => {
                    let target = self
                        .checked
                        .symbols
                        .get(&statement.id)
                        .cloned()
                        .ok_or_else(|| {
                            error("checked type prototype has no canonical target symbol")
                        })?;
                    for method in methods {
                        let mut parameters = vec![parameter("self", Ownership::Ref)];
                        parameters.extend(method.parameters.clone());
                        let name = format!("{target}.{}", method.name);
                        let fields = self
                            .checked
                            .fields
                            .get(&target)
                            .map(|fields| fields.keys().cloned().collect())
                            .unwrap_or_default();
                        self.insert(
                            module,
                            name,
                            fields,
                            Body::Function(method.clone()),
                            parameters,
                        );
                    }
                }
                StmtKind::Type(declaration) => {
                    if let Some(predicate) = &declaration.target.refinement {
                        self.insert(
                            module,
                            format!("{module}.{}.check", declaration.name),
                            vec![],
                            Body::Refinement((**predicate).clone()),
                            vec![parameter("self", Ownership::Ref)],
                        );
                    }
                }
                StmtKind::State(state) => {
                    let name = format!("{module}.{}", state.name);
                    self.insert(
                        module,
                        name.clone(),
                        vec![],
                        Body::State(state.clone()),
                        vec![],
                    );
                    let events: BTreeSet<_> =
                        state.transitions.iter().map(|t| t.event.clone()).collect();
                    for event in events {
                        let transition =
                            state.transitions.iter().find(|t| t.event == event).unwrap();
                        let mut parameters = vec![parameter("self", Ownership::Take)];
                        parameters.extend(transition.parameters.clone());
                        self.insert(
                            module,
                            format!("{name}.{event}"),
                            vec![],
                            Body::Event(state.clone(), event),
                            parameters,
                        );
                    }
                }
                StmtKind::Effect(effect) => {
                    self.effects.insert(format!("{module}.{}", effect.name));
                }
                StmtKind::Binding {
                    pattern, mutable, ..
                } => {
                    self.mutable_globals |= mutable;
                    let mut names = vec![];
                    pattern_names(pattern, &mut names);
                    self.globals
                        .extend(names.into_iter().map(|name| format!("{module}.{name}")));
                }
                StmtKind::ValuePrototype { name, .. } => {
                    self.globals.insert(format!("{module}.{name}"));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// `lazy` makes direct calls resolve their target when they first run.
pub(crate) fn lower(checked: &CheckedProgram, lazy: bool) -> Result<Lowered> {
    let mut catalog = Catalog {
        checked,
        definitions: BTreeMap::new(),
        lambdas: BTreeMap::new(),
        layouts: BTreeMap::new(),
        globals: BTreeSet::new(),
        mutable_globals: false,
        effects: BTreeSet::new(),
    };
    for (name, unit) in &checked.modules {
        catalog.declarations(name, &unit.program.statements)?;
    }
    let entry_module = checked
        .entry
        .program
        .module
        .as_deref()
        .unwrap_or("__main__");
    catalog.declarations(entry_module, &checked.entry.program.statements)?;
    for (name, unit) in &checked.modules {
        if unit.program.statements.iter().all(|statement| {
            matches!(
                statement.kind,
                StmtKind::Import(_)
                    | StmtKind::Function(_)
                    | StmtKind::Class(_)
                    | StmtKind::Type(_)
                    | StmtKind::TypePrototype { .. }
                    | StmtKind::State(_)
                    | StmtKind::Effect(_)
                    | StmtKind::Model(_)
            )
        }) {
            continue;
        }
        catalog.insert(
            name,
            format!("{name}.__init"),
            vec![],
            Body::Script(
                Block {
                    statements: unit.program.statements.clone(),
                    span: unit.program.span.clone(),
                },
                vec![],
            ),
            vec![],
        );
    }
    fn order(
        name: &str,
        checked: &CheckedProgram,
        visiting: &mut BTreeSet<String>,
        ordered: &mut Vec<String>,
    ) {
        if !visiting.insert(name.into()) {
            return;
        }
        if let Some(unit) = checked.modules.get(name) {
            for statement in &unit.program.statements {
                if let StmtKind::Import(import) = &statement.kind {
                    order(&import.module, checked, visiting, ordered);
                }
            }
            ordered.push(format!("{name}.__init"));
        }
    }
    let mut ordered = vec![];
    let mut visiting = BTreeSet::new();
    for name in checked.modules.keys() {
        order(name, checked, &mut visiting, &mut ordered);
    }
    ordered.retain(|name| catalog.definitions.contains_key(name));
    catalog.insert(
        entry_module,
        "__pear_entry".into(),
        vec![],
        Body::Script(
            Block {
                statements: checked.entry.program.statements.clone(),
                span: checked.entry.program.span.clone(),
            },
            ordered,
        ),
        vec![],
    );
    let mut functions = BTreeMap::new();
    loop {
        let pending = catalog
            .definitions
            .values()
            .find(|definition| !functions.contains_key(&definition.name))
            .cloned();
        let Some(definition) = pending else {
            break;
        };
        let function = emit::emit(&mut catalog, &definition, lazy)?;
        functions.insert(definition.name, function);
    }
    let mut program = Lowered {
        functions,
        dependencies: pear_verifier::IncrementalCache::fingerprints(checked),
    };
    if program.uses_scheduler() {
        for (name, function) in &mut program.functions {
            let definition = catalog.definitions[name].clone();
            if !matches!(definition.body, Body::Script(..)) {
                function.resume = Some(emit::resume(&mut catalog, &definition, function)?);
            }
        }
        let resumable = pauses::resumable(&program.functions);
        for (name, function) in &mut program.functions {
            if !resumable.contains(name) {
                function.resume = None;
            }
        }
    }
    Ok(program)
}
