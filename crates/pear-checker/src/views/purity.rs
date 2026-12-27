use super::*;

#[derive(Default)]
pub(crate) struct Calls {
    pub(crate) aliases: BTreeMap<u64, String>,
    targets: BTreeMap<NodeId, String>,
    roots: Vec<Expr>,
}

pub(crate) fn call_target(checker: &Checker, e: &Expr) -> String {
    if matches!(e.kind, ExprKind::Lambda { .. }) {
        return format!("$lambda:{}", e.id.0);
    }
    if matches!(e.kind, ExprKind::Name(_) | ExprKind::Member { .. }) {
        if let Some((place, binding)) = checker.place(e)
            && binding.place == place
        {
            return checker
                .view_calls
                .aliases
                .get(&binding.identity)
                .cloned()
                .unwrap_or_else(|| "$ui:impure".into());
        }
        if let Some(name) = checker.result.symbols.get(&e.id)
            && checker.result.functions.contains_key(name)
        {
            return name.clone();
        }
    }
    // The type of an arbitrary function value does not promise no global writes.
    "$ui:impure".into()
}

pub(crate) fn record_call(
    checker: &mut Checker,
    e: &Expr,
    arguments: &[Argument],
    signature: &FunctionType,
) {
    let target = call_target(checker, e);
    if let Some(c) = &mut checker.context {
        c.dependencies.insert(format!("body:{target}"));
    }
    if checker.emit
        && generated(e)
        && implementation_function(&target, signature)
        && matches!(arguments.first(), Some(Argument {mode: Mut, value: Expr {kind: ExprKind::Name(window), ..}, ..}) if window != UI)
    {
        checker
            .view_calls
            .roots
            .extend(arguments.iter().skip(2).map(|a| a.value.clone()));
    }
    checker.view_calls.targets.insert(e.id, target);
}

fn observable(name: &str) -> bool {
    let Some(op) = name.strip_prefix("pear.runtime.") else {
        return matches!(name, "print" | "log" | "$ui:impure");
    };
    let (module, op) = op.split_once('.').unwrap_or(("", op));
    match module {
        "temporal" => matches!(op, "now" | "sleep" | "monotonic"),
        "crypto" => op == "random_bytes",
        "ui" => matches!(
            op,
            "open"
                | "next"
                | "close"
                | "pass"
                | "click"
                | "type_text"
                | "press_key"
                | "screenshot"
                | "tree"
                | "audit"
                | "find"
        ),
        "cli" | "env" | "desktop" | "terminal" | "concurrency" | "files" | "process" | "native"
        | "net" | "stream" => true,
        _ => false,
    }
}

fn impure_functions(checker: &Checker) -> BTreeSet<String> {
    let mut pending = vec!["$ui:impure".into()];
    pending.extend(
        checker
            .result
            .functions
            .iter()
            .filter_map(|(n, sig)| (observable(n) || !sig.uses.is_empty()).then(|| n.clone())),
    );
    for (name, captures) in &checker.function_captures {
        if captures.values().any(|m| *m != Ref) {
            pending.push(name.clone());
        }
    }
    dependent_functions(checker, pending)
}

pub(crate) fn record_capture_dependencies(checker: &Checker, context: &mut FunctionContext) {
    if context.captures.values().any(|mode| *mode != Ref) {
        context.dependencies.insert("body:$ui:impure".into());
    }
    if mutable_capture(checker, &context.captures) {
        context.dependencies.insert("body:$ui:external".into());
    }
}

fn mutable_capture(checker: &Checker, captures: &BTreeMap<String, Ownership>) -> bool {
    captures.keys().any(|g| {
        g.rsplit_once('.')
            .and_then(|(m, n)| checker.globals.get(m)?.get(n))
            .is_some_and(|b| !b.frozen)
    })
}

fn dependent_functions(checker: &Checker, mut pending: Vec<String>) -> BTreeSet<String> {
    let mut callers = BTreeMap::<&str, Vec<&str>>::new();
    for (name, definition) in &checker.definitions {
        if matches!(&definition.kind, DefinitionKind::Class(c) if c.destructor.is_some())
            && let Some((destructor, _)) = checker
                .definitions
                .get_key_value(&format!("{name}.destruct"))
        {
            callers.entry(destructor).or_default().push(name);
        }
    }
    for (key, dependencies) in &checker.result.dependencies {
        if let Some(caller) = key.strip_prefix("body:") {
            for dep in dependencies {
                if let Some(callee) = dep.strip_prefix("body:") {
                    callers.entry(callee).or_default().push(caller);
                }
            }
        }
    }
    let mut impure = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if impure.insert(name.clone())
            && let Some(deps) = callers.get(name.as_str())
        {
            pending.extend(deps.iter().map(|s| s.to_string()));
        }
    }
    impure
}

fn inspect_build(
    checker: &mut Checker,
    e: &Expr,
    impure: &BTreeSet<String>,
    protected: Option<&BTreeSet<&str>>,
) {
    if generated(e) {
        return;
    }
    let Some(Type::Function(signature)) = checker.result.types.get(&e.id) else {
        return;
    };
    let writes = checker
        .result
        .symbols
        .get(&e.id)
        .into_iter()
        .chain(checker.view_calls.targets.get(&e.id))
        .chain(&signature.call_contracts)
        .any(|target| impure.contains(target));
    let mutating_receiver = matches!(&e.kind, ExprKind::Member { value, .. }
        if signature.parameters.first().is_some_and(|p| p.name == "self" && p.mode != Ref)
        && (root_name(value).is_some_and(|n| protected.is_none_or(|set| set.contains(n)))
            || checker.result.symbols.get(&value.id).is_some_and(|n| n.contains('.'))));
    if !signature.uses.is_empty() || writes || mutating_receiver {
        checker.error(
            "P610",
            "This operation has an effect or changes data while building. Move it into an action.",
            &e.span,
        );
    }
}

/// Use the checker's fixed point, rather than guessing effects and global
/// writes from the spelling of a call. In particular this covers aliases.
pub(crate) fn uses_builders(unit: &ModuleUnit) -> bool {
    unit.program
        .statements
        .iter()
        .any(|s| matches!(&s.kind, StmtKind::Import(i) if i.alias.as_deref() == Some(LIB)))
}

pub(crate) fn check_purity(checker: &mut Checker, units: &Modules) {
    let impure = impure_functions(checker);
    let mut changing = vec![
        "std.ui.action".into(),
        "std.ui.rows".into(),
        "$ui:external".into(),
    ];
    for (name, sig) in &checker.result.functions {
        if name.starts_with("std.ui.")
            && implementation_function(name, sig)
            && sig.parameters.iter().skip(2).any(|p| p.mode == Mut)
        {
            changing.push(name.clone());
        }
    }
    for (name, captures) in &checker.function_captures {
        if mutable_capture(checker, captures) {
            changing.push(name.clone());
        }
    }
    let changing = dependent_functions(checker, changing);
    for input in std::mem::take(&mut checker.view_calls.roots) {
        flow::visit_expression(&input, &mut |e| inspect_build(checker, e, &impure, None));
    }
    for (module, unit) in units {
        if !uses_builders(unit) {
            continue;
        }
        for stmt in &unit.program.statements {
            let StmtKind::Function(f) = &stmt.kind else {
                continue;
            };
            if f.parameters.first().is_none_or(|p| p.name != UI) {
                continue;
            }
            let Some(body) = &f.body else { continue };
            let name = format!("{module}.{}", f.name);
            let Some(sig) = checker.result.functions.get(&name) else {
                continue;
            };
            if f.uses.is_empty()
                && let Some(effect) = sig.uses.first()
            {
                checker.error(
                    "P619",
                    format!(
                        "This view's actions need `{effect}`. Add `uses {effect}` to the view."
                    ),
                    &f.span,
                );
            }
            if matches!(body.statements.first().map(|s| &s.kind), Some(StmtKind::If { condition, .. })
                if matches!(&condition.kind, ExprKind::Call { callee, .. } if matches!(&callee.kind, ExprKind::Name(n) if n == "$widgets$.reuse")))
                && changing.contains(&name)
            {
                checker.error("P612", "This view or a child depends on a change outside its inputs. Pass the data as an input or remove `cached`.", &f.span);
            }
            let mut protected = f
                .parameters
                .iter()
                .map(|p| p.name.as_str())
                .collect::<BTreeSet<_>>();
            for s in &body.statements {
                if let StmtKind::Binding {
                    pattern:
                        Pattern {
                            kind: PatternKind::Name(n),
                            ..
                        },
                    mutable: true,
                    ..
                } = &s.kind
                {
                    protected.insert(n);
                }
            }
            let mut action = BTreeSet::new();
            let mut state_types = BTreeMap::new();
            let mut inspect = |e: &Expr| {
                storage::check_site_type(checker, e, &mut state_types);
                if let ExprKind::If {
                    condition,
                    then_block,
                    ..
                } = &e.kind
                    && matches!(&condition.kind, ExprKind::Call { callee, .. } if matches!(&callee.kind, ExprKind::Name(n) if n == "$widgets$.fired"))
                {
                    flow::visit_block(then_block, &mut |inner| {
                        action.insert(inner.id);
                    });
                }
                if !action.contains(&e.id) {
                    inspect_build(checker, e, &impure, Some(&protected));
                }
            };
            for p in &f.parameters {
                if let Some(default) = &p.default {
                    flow::visit_expression(default, &mut inspect);
                }
            }
            flow::visit_block(body, &mut inspect);
        }
    }
}
