use super::*;

#[derive(Default)]
pub(crate) struct Calls {
    pub(super) widget_borrows: RowChanges,
    pub(crate) row_uses: Vec<(ownership::Place, Span)>,
    pub(crate) aliases: BTreeMap<u64, String>,
    targets: BTreeMap<NodeId, String>,
    roots: BTreeMap<NodeId, Block>,
    protected: BTreeSet<u64>,
    receiver_writes: BTreeSet<NodeId>,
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

pub(crate) fn record_call(checker: &mut Checker, e: &Expr, arguments: &[Argument]) {
    let target = call_target(checker, e);
    if let Some(c) = &mut checker.context {
        c.dependencies.insert(format!("body:{target}"));
    }
    if checker.emit
        && matches!(&e.kind, ExprKind::Name(n) if n == "$widgets$.restore")
        && let Some(value) = arguments.last()
        && let Some((place, _)) = checker.place(&value.value)
    {
        checker.view_calls.protected.insert(place.root);
    }
    checker.view_calls.targets.insert(e.id, target);
}

pub(crate) fn protect_inputs(checker: &mut Checker) {
    checker.view_calls.protected.extend(
        checker
            .environment
            .scopes
            .iter()
            .flat_map(|scope| scope.values().map(|binding| binding.place.root)),
    );
}

pub(crate) fn record_receiver(
    checker: &mut Checker,
    callee: &Expr,
    receiver: &Expr,
    mode: Ownership,
) {
    if mode != Ref
        && let Some((place, binding)) = checker.place(receiver)
        && (binding.global.is_some() || checker.view_calls.protected.contains(&place.root))
    {
        checker.view_calls.receiver_writes.insert(callee.id);
    }
}

pub(crate) fn record_root(checker: &mut Checker, condition: &Expr, body: &Block) {
    if matches!(&condition.kind, ExprKind::Call {callee, ..} if matches!(&callee.kind, ExprKind::Name(n) if n == "$widgets$.pass"))
    {
        protect_inputs(checker);
        checker
            .view_calls
            .roots
            .entry(condition.id)
            .or_insert_with(|| body.clone());
    }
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
            .filter(|(name, sig)| observable(name) || !sig.uses.is_empty())
            .map(|(name, _)| name.clone()),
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

fn inspect_build(checker: &mut Checker, e: &Expr, impure: &BTreeSet<String>) {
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
    let mutating_receiver = checker.view_calls.receiver_writes.contains(&e.id);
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
    for body in std::mem::take(&mut checker.view_calls.roots).into_values() {
        inspect_body(checker, &body, &impure);
    }
    for (module, unit) in units {
        if !uses_builders(unit) {
            continue;
        }
        for stmt in &unit.program.statements {
            let StmtKind::Function(f) = &stmt.kind else {
                continue;
            };
            let Some(keyword) = lowered_view_keyword(f) else {
                continue;
            };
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
            if keyword == "cached view" && changing.contains(&name) {
                checker.error("P612", "This view or a child depends on a change outside its inputs. Pass the data as an input or remove `cached`.", &f.span);
            }
            for p in &f.parameters {
                if let Some(default) = &p.default {
                    flow::visit_expression(default, &mut |e| inspect_build(checker, e, &impure));
                }
            }
            inspect_body(checker, body, &impure);
        }
    }
}

fn inspect_body(checker: &mut Checker, body: &Block, impure: &BTreeSet<String>) {
    let mut action = BTreeSet::new();
    let mut state_types = BTreeMap::new();
    flow::visit_block(body, &mut |e| {
        storage::check_site_type(checker, e, &mut state_types);
        if let ExprKind::If {
            condition,
            then_block,
            ..
        } = &e.kind
            && matches!(&condition.kind, ExprKind::Call {callee, ..} if matches!(&callee.kind, ExprKind::Name(n) if n == "$widgets$.fired"))
        {
            flow::visit_block(then_block, &mut |inner| {
                action.insert(inner.id);
            });
        }
        if !action.contains(&e.id) {
            inspect_build(checker, e, impure);
        }
    });
}
