//! Static semantic checks. No execution backend may bypass this result.

mod call_contracts;
mod declarations;
mod expressions;
mod flow;
mod macros;
mod ownership;
mod refinement;
mod resolver;
mod statements;
mod views;

pub use macros::{expand_macros, is_test};
pub use resolver::{load_modules, standard_module, standard_module_names};
pub use views::{
    internal as hidden_ui_operation, is_widget_function, lower_views, lowered_view_keyword,
};

use pear_core::{
    Diagnostic, Severity, Span,
    ast::*,
    contracts::{CheckedProgram, ModuleUnit},
    types::*,
};
use std::collections::{BTreeMap, BTreeSet};

use ownership::{Binding, Environment};

enum Resource<'a> {
    Destructor(&'a str),
    Parameter(&'a str),
    Task,
    Opaque,
}

#[derive(Clone)]
struct Definition {
    exported: bool,
    module: String,
    kind: DefinitionKind,
}

#[derive(Clone)]
enum DefinitionKind {
    Function(FunctionDecl),
    Class(ClassDecl),
    Alias(TypeDecl),
    Effect,
    State(StateDecl),
    Event {
        machine: String,
        transitions: Vec<Transition>,
    },
    Value,
}

#[derive(Clone, Default)]
struct Namespace {
    names: BTreeMap<String, String>,
    aliases: BTreeMap<String, String>,
}

#[derive(Clone)]
struct FunctionContext {
    signature: FunctionType,
    first_local: u64,
    exported: bool,
    observed_uses: BTreeSet<String>,
    observed_fails: BTreeSet<Type>,
    dependencies: BTreeSet<String>,
    captures: BTreeMap<String, Ownership>,
    inferred_return: Option<Type>,
    inferred_contracts: BTreeSet<String>,
    forwarding_lifecycle: bool,
}

#[derive(Default)]
struct LoopFrame {
    scope_depth: usize,
    owner_depth: usize,
    writes: BTreeSet<ownership::Place>,
    breaks: Vec<Environment>,
    continues: Vec<Environment>,
}

type ProviderOperations = BTreeMap<String, BTreeSet<String>>;

#[derive(PartialEq, Eq)]
struct ProviderSummary {
    captures: BTreeMap<String, Ownership>,
    uses: BTreeSet<String>,
}

struct Checker {
    result: CheckedProgram,
    definitions: BTreeMap<String, Definition>,
    namespaces: BTreeMap<String, Namespace>,
    effects: BTreeMap<String, BTreeMap<String, FunctionType>>,
    fields: BTreeMap<String, BTreeMap<String, (Type, bool)>>,
    globals: BTreeMap<String, Environment>,
    module: String,
    environment: Environment,
    context: Option<FunctionContext>,
    generics: BTreeSet<String>,
    loop_depth: usize,
    loop_frames: Vec<LoopFrame>,
    // Only written scopes grant permission to start an OS thread.
    task_scopes: Vec<usize>,
    spawning: Option<u64>,
    future_names: Vec<BTreeSet<String>>,
    task_groups: BTreeMap<u64, usize>,
    task_choices: BTreeMap<u64, BTreeSet<u64>>,
    async_sites: BTreeMap<u64, Span>,
    awaited_results: BTreeSet<NodeId>,
    next_identity: u64,
    emit: bool,
    reused: BTreeSet<String>,
    previous_functions: BTreeMap<String, FunctionType>,
    function_captures: BTreeMap<String, BTreeMap<String, Ownership>>,
    has_capturing_destructors: bool,
    unfinished_owners: Vec<String>,
    state_fields: BTreeMap<String, BTreeMap<String, Vec<Type>>>,
    previous_captures: BTreeMap<String, BTreeMap<String, Ownership>>,
    provided_effects: BTreeMap<String, ProviderOperations>,
    provider_summaries: BTreeMap<String, ProviderSummary>,
    builtin_bounds: BTreeMap<String, BTreeMap<String, BTreeSet<pear_runtime::BuiltinBound>>>,
    closure_captures: BTreeMap<String, Vec<ownership::Place>>,
    literal_inference_errors: BTreeMap<NodeId, Vec<Diagnostic>>,
    contextual_literals: BTreeSet<NodeId>,
    trusted_modules: BTreeSet<String>,
    prelude_exports: BTreeMap<String, String>,
    has_ui: bool,
    has_views: bool,
    view_calls: views::Calls,
}

pub fn check(entry: ModuleUnit, modules: BTreeMap<String, ModuleUnit>) -> CheckedProgram {
    Checker::new(entry, modules, None).run()
}

/// Whether an implicit copy would duplicate observable ownership. Call only
/// with metadata produced by the current checker, not an unchecked cache entry.
pub fn is_linear(program: &CheckedProgram, ty: &Type) -> bool {
    program.linear_types.contains(ty)
        || match ty {
            Type::Tuple(items) | Type::Named(_, items) => {
                items.iter().any(|ty| is_linear(program, ty))
            }
            Type::Result(ok, error) => is_linear(program, ok) || is_linear(program, error),
            Type::Task(result) => is_linear(program, result),
            Type::Unknown | Type::Variable(_) => true,
            _ => false,
        }
}

/// Reuse is allowed only for rekeyed, unchanged bodies whose signature
/// dependencies have been validated by the incremental query engine.
pub fn check_reusing(
    entry: ModuleUnit,
    modules: BTreeMap<String, ModuleUnit>,
    previous: &CheckedProgram,
    reusable: &BTreeSet<String>,
) -> CheckedProgram {
    Checker::new(entry, modules, Some((previous, reusable))).run()
}

impl Checker {
    fn new(
        entry: ModuleUnit,
        mut modules: BTreeMap<String, ModuleUnit>,
        reuse: Option<(&CheckedProgram, &BTreeSet<String>)>,
    ) -> Self {
        resolver::complete_standard_modules(&entry, &mut modules);
        let trusted_modules = modules
            .iter()
            .filter(|(_, unit)| resolver::trusted_standard(unit))
            .map(|(name, _)| name.clone())
            .chain(resolver::trusted_standard(&entry).then(|| module_name(&entry)))
            .collect();
        let mut result = CheckedProgram::new(entry);
        result.modules = modules;
        let mut reused = BTreeSet::new();
        let mut previous_functions = BTreeMap::new();
        let builtin_bounds = pear_runtime::builtin_bounds();
        let mut policy = BTreeSet::from([format!(
            "source-stdlib-call-contracts-v6:{builtin_bounds:?}"
        )]);
        if result.entry.program.has_views || result.modules.contains_key("std.ui") {
            policy.insert("view-build-contracts-v1".into());
        }
        if let Some((previous, keys)) = reuse.filter(|(previous, _)| {
            previous.is_ok() && previous.dependencies.get("checker:contracts") == Some(&policy)
        }) {
            result.types = previous.types.clone();
            result.symbols = previous.symbols.clone();
            result.dependencies = previous.dependencies.clone();
            result.dependencies.remove("cache:reused");
            result.functions = previous.functions.clone();
            previous_functions = previous.functions.clone();
            reused = keys.clone();
        }
        result
            .dependencies
            .insert("checker:contracts".into(), policy);
        result.functions.extend(pear_runtime::signatures());
        let mut captures: BTreeMap<String, BTreeMap<String, Ownership>> = BTreeMap::new();
        for (key, globals) in &result.dependencies {
            if let Some(key) = key.strip_prefix("capture:")
                && let Some((mode, function)) = key.split_once(':')
            {
                let mode = match mode {
                    "ref" => Ownership::Ref,
                    "mut" => Ownership::Mut,
                    "take" => Ownership::Take,
                    _ => continue,
                };
                for global in globals {
                    captures
                        .entry(function.into())
                        .or_default()
                        .insert(global.clone(), mode);
                }
            }
        }
        Self {
            result,
            definitions: BTreeMap::new(),
            namespaces: BTreeMap::new(),
            effects: BTreeMap::new(),
            fields: BTreeMap::new(),
            globals: BTreeMap::new(),
            module: String::new(),
            environment: Environment::default(),
            context: None,
            generics: BTreeSet::new(),
            loop_depth: 0,
            loop_frames: vec![],
            task_scopes: vec![],
            spawning: None,
            future_names: vec![],
            task_groups: BTreeMap::new(),
            task_choices: BTreeMap::new(),
            async_sites: BTreeMap::new(),
            awaited_results: BTreeSet::new(),
            next_identity: 1,
            emit: true,
            reused,
            has_capturing_destructors: captures.keys().any(|name| name.ends_with(".destruct"))
                || previous_functions
                    .iter()
                    .any(|(name, f)| name.ends_with(".destruct") && !f.uses.is_empty()),
            unfinished_owners: vec![],
            previous_functions,
            function_captures: captures.clone(),
            state_fields: BTreeMap::new(),
            previous_captures: captures,
            provided_effects: BTreeMap::new(),
            provider_summaries: BTreeMap::new(),
            builtin_bounds,
            closure_captures: BTreeMap::new(),
            literal_inference_errors: BTreeMap::new(),
            contextual_literals: BTreeSet::new(),
            trusted_modules,
            prelude_exports: BTreeMap::new(),
            has_ui: false,
            has_views: false,
            view_calls: Default::default(),
        }
    }

    fn run(mut self) -> CheckedProgram {
        if let Err(diagnostics) = expand_macros(&mut self.result.entry, &mut self.result.modules)
            .and_then(|()| lower_views(&mut self.result.entry, &mut self.result.modules))
        {
            self.result.diagnostics = diagnostics;
            return self.result;
        }
        self.has_ui = self.result.modules.contains_key("std.ui");
        self.has_views = self.has_ui
            && std::iter::once(&self.result.entry)
                .chain(self.result.modules.values())
                .any(views::uses_builders);
        // Call-site provenance includes lexical binding identities, not reusable NodeIds.
        if self.has_views {
            self.reused.clear();
            self.result.dependencies.remove("cache:reused");
        }
        if self.has_ui && !self.trusted_modules.contains("std.ui") {
            self.trusted_modules.extend(
                self.result
                    .modules
                    .iter()
                    .filter(|(_, unit)| resolver::trusted_standard(unit))
                    .map(|(name, _)| name.clone()),
            );
        }
        let mut units = self.result.modules.clone();
        let entry_name = module_name(&self.result.entry);
        if units.contains_key(&entry_name) {
            self.error(
                "P110",
                "The entry module is also loaded as a dependency.",
                &self.result.entry.program.span.clone(),
            );
        }
        units.insert(entry_name, self.result.entry.clone());
        for (name, unit) in &units {
            if (name == "std"
                || name.starts_with("std.")
                || name == "pear.runtime"
                || name.starts_with("pear.runtime."))
                && !self.trusted_modules.contains(name)
            {
                self.error(
                    "P111",
                    "This module namespace belongs to the bundled standard library.",
                    &unit.program.span,
                );
            }
        }
        self.collect_declarations(&units);
        self.prelude_exports = self
            .definitions
            .iter()
            .filter_map(|(name, definition)| {
                name.strip_prefix("std.prelude.")
                    .filter(|short| definition.exported && !short.contains('.'))
                    .map(|short| (short.into(), name.clone()))
            })
            .collect();
        let primitives = pear_runtime::signatures();
        self.result
            .functions
            .retain(|name, _| self.definitions.contains_key(name) || primitives.contains_key(name));
        self.resolve_imports(&units);
        self.resolve_declarations();
        // All inference passes and the diagnostic pass check the same bodies.
        let functions = self
            .definitions
            .iter()
            .filter_map(|(name, definition)| {
                let DefinitionKind::Function(function) = &definition.kind else {
                    return None;
                };
                let mut function = function.clone();
                function.exported = definition.exported;
                Some((name.clone(), definition.module.clone(), function))
            })
            .collect::<Vec<_>>();
        self.emit = false;
        self.infer_contracts(&units, &functions);
        if !self.reused.is_empty()
            && (self.result.functions != self.previous_functions
                || self.function_captures.iter().any(|(name, captures)| {
                    !captures.is_empty() && self.previous_captures.get(name) != Some(captures)
                })
                || self
                    .previous_captures
                    .iter()
                    .any(|(name, captures)| self.function_captures.get(name) != Some(captures)))
        {
            self.reused.clear();
            self.result.dependencies.remove("cache:reused");
            self.infer_contracts(&units, &functions);
        }
        self.emit = true;
        self.check_units(&units, &functions);
        if self.has_views {
            views::check_purity(&mut self, &units);
        }
        self.populate_linear_types();
        self.result.state_fields = self.state_fields.clone();
        self.result.fields = self
            .fields
            .iter()
            .map(|(name, fields)| {
                (
                    name.clone(),
                    fields
                        .iter()
                        .map(|(name, (ty, _))| (name.clone(), ty.clone()))
                        .collect(),
                )
            })
            .collect();
        for (literal, errors) in self.literal_inference_errors {
            if !self.contextual_literals.contains(&literal) {
                self.result.diagnostics.extend(errors);
            }
        }
        macros::explain(&mut self.result);
        self.result
    }

    fn infer_contracts(
        &mut self,
        units: &BTreeMap<String, ModuleUnit>,
        functions: &[(String, String, FunctionDecl)],
    ) {
        // Effects, errors, global captures and inferred call requirements form a finite
        // monotone fixed point over declared types and generic parameters.
        let bound = self.definitions.len().saturating_mul(2) + 2;
        for _ in 0..bound {
            let before = self.result.functions.clone();
            let captures = self.function_captures.clone();
            self.check_units(units, functions);
            let providers = self.provider_summaries();
            if before == self.result.functions
                && captures == self.function_captures
                && providers == self.provider_summaries
            {
                break;
            }
            self.provider_summaries = providers;
        }
    }

    fn check_units(
        &mut self,
        units: &BTreeMap<String, ModuleUnit>,
        functions: &[(String, String, FunctionDecl)],
    ) {
        for (module, unit) in units {
            self.module = module.clone();
            self.environment = Environment::default();
            self.context = None;
            self.generics.clear();
            self.task_scopes.clear();
            self.provided_effects.clear();
            self.check_statements(
                &unit.program.statements,
                &unit.program.span,
                false,
                false,
                Some(0),
            );
            self.globals
                .insert(module.clone(), self.environment.clone());
        }
        for (name, module, function) in functions {
            if self.reused.contains(&format!("body:{name}")) {
                self.result
                    .dependencies
                    .entry("cache:reused".into())
                    .or_default()
                    .extend([format!("body:{name}"), format!("type:{name}")]);
                continue;
            }
            self.check_function(name, module, function);
        }
    }

    fn error(&mut self, code: &str, message: impl Into<String>, span: &Span) {
        if self.emit {
            self.result
                .diagnostics
                .push(Diagnostic::error(code, message, span.clone()));
        }
    }

    /// Text plus a Secret is safe because it adds only the redacted label, but that is rarely the intent.
    fn warn_redacted(&mut self, span: &Span) {
        self.error(
            "P602",
            "This adds the secret's redacted label, not its value. Call .use() if you need the value.",
            span,
        );
        if self.emit
            && let Some(diagnostic) = self.result.diagnostics.last_mut()
        {
            diagnostic.severity = Severity::Warning;
        }
    }

    fn identity(&mut self) -> u64 {
        let id = self.next_identity;
        self.next_identity += 1;
        id
    }

    fn symbol(&mut self, expression: &Expr, name: String) {
        if self.has_ui && self.emit {
            views::check_access(self, expression, &name);
        }
        self.result.symbols.insert(expression.id, name);
    }

    fn dependency(&mut self, name: &str) {
        if self.emit
            && let Some(context) = &mut self.context
        {
            context.dependencies.insert(format!("type:{name}"));
        }
    }

    fn canonical(&self, name: &str) -> Option<String> {
        if matches!(name, "$list_len$" | "$mut_list_len$") {
            return Some("len".into());
        }
        let namespace = self.namespaces.get(&self.module);
        if let Some(resolved) = namespace.and_then(|namespace| namespace.names.get(name)) {
            return Some(resolved.clone());
        }
        if let Some((head, tail)) = name.split_once('.') {
            if let Some(module) = namespace.and_then(|namespace| namespace.aliases.get(head)) {
                return Some(format!("{module}.{tail}"));
            }
            if let Some(base) = namespace.and_then(|namespace| namespace.names.get(head)) {
                return Some(format!("{base}.{tail}"));
            }
        }
        let local = format!("{}.{}", self.module, name);
        if self.definitions.contains_key(&local) || self.result.functions.contains_key(&local) {
            return Some(local);
        }
        if let Some(resolved) = self.prelude_exports.get(name) {
            return Some(resolved.clone());
        }
        if let Some((head, tail)) = name.split_once('.')
            && let Some(base) = self.prelude_exports.get(head)
        {
            return Some(format!("{base}.{tail}"));
        }
        if self.result.functions.contains_key(name)
            || self.definitions.contains_key(name)
            || self.effects.contains_key(name)
        {
            return Some(name.into());
        }
        None
    }

    fn visible(&mut self, name: &str, span: &Span) -> bool {
        if name.starts_with("pear.runtime.") && !self.trusted_modules.contains(&self.module) {
            self.error(
                "P111",
                "Runtime primitives are private to the bundled standard library.",
                span,
            );
            return false;
        }
        if let Some(definition) = self.definitions.get(name)
            && definition.module != self.module
            && !definition.exported
        {
            self.error("P111", format!("`{name}` is private."), span);
            return false;
        }
        true
    }

    fn source_text(&self, expression: &Expr) -> String {
        std::iter::once(&self.result.entry)
            .chain(self.result.modules.values())
            .find(|unit| unit.source.path == expression.span.file)
            .and_then(|unit| {
                unit.source
                    .text
                    .get(expression.span.start.offset..expression.span.end.offset)
            })
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| match &expression.kind {
                ExprKind::Name(name) => name.clone(),
                _ => "value".into(),
            })
    }

    fn is_struct(&self, name: &str) -> bool {
        matches!(
            self.definitions.get(name).map(|d| &d.kind),
            Some(DefinitionKind::Class(class)) if class.is_struct
        )
    }

    fn is_copy(&self, ty: &Type) -> bool {
        match ty {
            Type::Unit | Type::Bool | Type::Int | Type::Nat | Type::Float | Type::Never => true,
            Type::Named(name, _) => {
                self.is_struct(name)
                    || self
                        .result
                        .refinements
                        .get(name)
                        .is_some_and(|refinement| self.is_copy(&refinement.base))
            }
            _ => false,
        }
    }

    fn linear_type(&self, ty: &Type) -> bool {
        self.any_resource(ty, |resource| !matches!(resource, Resource::Task))
    }

    fn carries_task(&self, ty: &Type) -> bool {
        contains_task(ty) || self.any_resource(ty, |resource| matches!(resource, Resource::Task))
    }

    fn any_resource(&self, ty: &Type, mut matches: impl FnMut(Resource<'_>) -> bool) -> bool {
        fn visit(
            checker: &Checker,
            ty: &Type,
            matches: &mut impl FnMut(Resource<'_>) -> bool,
            visiting: &mut BTreeSet<String>,
        ) -> bool {
            match ty {
                Type::Named(name, arguments) => {
                    if let Some(refinement) = checker.result.refinements.get(name) {
                        if !visiting.insert(name.clone()) {
                            return matches(Resource::Opaque);
                        }
                        let linear = visit(checker, &refinement.base, matches, visiting);
                        visiting.remove(name);
                        return linear;
                    }
                    if let Some(Definition {
                        kind: DefinitionKind::Class(class),
                        ..
                    }) = checker.definitions.get(name)
                    {
                        if class.destructor.is_some() && matches(Resource::Destructor(name)) {
                            return true;
                        }
                        // Struct declarations already prove every nested field is a value.
                        if class.is_struct {
                            return false;
                        }
                        let Some(fields) =
                            checker.fields.get(name).filter(|fields| !fields.is_empty())
                        else {
                            return false;
                        };
                        if !visiting.insert(name.clone()) {
                            // A nested Box[Box[T]] may still own T. Do not expand recursive fields.
                            return arguments
                                .iter()
                                .any(|ty| visit(checker, ty, matches, visiting));
                        }
                        let substitutions = class
                            .type_parameters
                            .iter()
                            .cloned()
                            .zip(arguments.iter().cloned())
                            .collect();
                        let linear = fields.values().any(|(field, _)| {
                            visit(
                                checker,
                                &declarations::substitute(field, &substitutions),
                                matches,
                                visiting,
                            )
                        });
                        visiting.remove(name);
                        linear
                    } else {
                        name.starts_with("std.")
                            && !name.ends_with("Error")
                            && !matches!(
                                name.as_str(),
                                "std.secret.Secret" | "std.json.Value" | "std.json.Cursor"
                            )
                            && matches(Resource::Opaque)
                            || arguments
                                .iter()
                                .any(|argument| visit(checker, argument, matches, visiting))
                    }
                }
                Type::Tuple(items) => items
                    .iter()
                    .any(|item| visit(checker, item, matches, visiting)),
                Type::Result(ok, error) => {
                    visit(checker, ok, matches, visiting)
                        || visit(checker, error, matches, visiting)
                }
                Type::Task(value) => {
                    matches(Resource::Task) || visit(checker, value, matches, visiting)
                }
                Type::Function(function) => {
                    function
                        .call_contracts
                        .iter()
                        .any(|contract| contract.starts_with("$closure:"))
                        && matches(Resource::Opaque)
                }
                Type::State { machine, stage } => checker
                    .state_fields
                    .get(machine)
                    .into_iter()
                    .flat_map(|stages| stages.iter())
                    .filter(|(name, _)| stage.as_ref().is_none_or(|stage| stage == *name))
                    .flat_map(|(_, fields)| fields)
                    .any(|field| visit(checker, field, matches, visiting)),
                Type::Variable(name) => matches(Resource::Parameter(name)),
                Type::Unknown => matches(Resource::Opaque),
                _ => false,
            }
        }
        visit(self, ty, &mut matches, &mut BTreeSet::new())
    }

    fn populate_linear_types(&mut self) {
        let mut pending = self.result.types.values().cloned().collect::<Vec<_>>();
        for function in self.result.functions.values() {
            pending.extend(
                function
                    .parameters
                    .iter()
                    .map(|parameter| parameter.ty.clone()),
            );
            pending.push(function.returns.clone());
            pending.extend(function.fails.iter().cloned());
        }
        let mut visited = BTreeSet::new();
        self.result.linear_types.clear();
        while let Some(ty) = pending.pop() {
            if !visited.insert(ty.clone()) {
                continue;
            }
            match &ty {
                Type::Named(_, arguments) | Type::Tuple(arguments) => {
                    pending.extend(arguments.iter().cloned())
                }
                Type::Result(ok, error) => {
                    pending.extend([ok.as_ref().clone(), error.as_ref().clone()])
                }
                Type::Task(result) => pending.push(result.as_ref().clone()),
                Type::Function(function) => {
                    pending.extend(
                        function
                            .parameters
                            .iter()
                            .map(|parameter| parameter.ty.clone()),
                    );
                    pending.push(function.returns.clone());
                    pending.extend(function.fails.iter().cloned());
                }
                _ => {}
            }
            if self.linear_type(&ty) {
                self.result.linear_types.insert(ty);
            }
        }
    }
}

fn module_name(unit: &ModuleUnit) -> String {
    unit.program
        .module
        .clone()
        .unwrap_or_else(|| "__main__".into())
}

fn signature(returns: Type) -> FunctionType {
    FunctionType {
        parameters: vec![],
        returns,
        uses: BTreeSet::new(),
        fails: vec![],
        type_parameters: vec![],
        call_contracts: BTreeSet::new(),
    }
}

fn result_type(function: &FunctionType) -> Type {
    if function.fails.is_empty() {
        function.returns.clone()
    } else {
        Type::Result(
            Box::new(function.returns.clone()),
            Box::new(error_union(&function.fails)),
        )
    }
}

fn error_union(types: &[Type]) -> Type {
    let types = types.iter().cloned().collect::<BTreeSet<_>>();
    if types.len() == 1 {
        types.into_iter().next().unwrap()
    } else {
        Type::Named(ERROR_UNION_NAME.into(), types.into_iter().collect())
    }
}

fn error_members(ty: &Type) -> &[Type] {
    match ty {
        Type::Named(name, values) if name == ERROR_UNION_NAME => values,
        Type::Never => &[],
        ty => std::slice::from_ref(ty),
    }
}

fn is_secret(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, _) if name == "std.secret.Secret")
}

fn assertion_result(ty: &Type) -> bool {
    matches!(ty, Type::Result(_, errors) if error_members(errors).iter().any(
        |error| matches!(error, Type::Named(name, _) if name == "std.testing.AssertionError")
    ))
}

fn expression_path(expression: &Expr) -> Option<String> {
    match &expression.kind {
        ExprKind::Name(name) => Some(name.clone()),
        ExprKind::Member { value, name } => Some(format!("{}.{}", expression_path(value)?, name)),
        _ => None,
    }
}

fn contains_type_variable(ty: &Type) -> bool {
    match ty {
        Type::Variable(_) => true,
        Type::Named(_, arguments) | Type::Tuple(arguments) => {
            arguments.iter().any(contains_type_variable)
        }

        Type::Task(value) => contains_type_variable(value),
        Type::Result(ok, error) => contains_type_variable(ok) || contains_type_variable(error),
        _ => false,
    }
}

fn contains_task(ty: &Type) -> bool {
    match ty {
        Type::Task(_) => true,
        Type::Named(_, items) | Type::Tuple(items) => items.iter().any(contains_task),
        Type::Result(ok, error) => contains_task(ok) || contains_task(error),
        _ => false,
    }
}
