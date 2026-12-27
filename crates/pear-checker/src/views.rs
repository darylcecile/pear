//! Views are ordinary functions by the time we infer types. Slots and actions are
//! synchronous: neither the runtime nor a closure ever retains a Pear borrow.
mod body;
mod loops;
mod purity;
mod root;
mod row_borrows;
mod storage;
mod widgets;

use super::*;
use Ownership::{Mut, Ref, Take};
use loops::lazy_error;
pub(super) use purity::{
    Calls, call_target, check_purity, protect_inputs, record_call, record_capture_dependencies,
    record_receiver, record_root, uses_builders,
};
pub(super) use row_borrows::{
    GuardWrites, RowChanges, action_row_changes, check_row_back_edge, check_row_index,
    record_widget_borrows,
};
pub(super) use storage::check_storage_contracts;

type Modules = BTreeMap<String, ModuleUnit>;
type Result<T> = std::result::Result<T, Box<Diagnostic>>;

// Two dollars make a macro slot, never a source identifier.
const UI: &str = "$ui$";
const LIB: &str = "$widgets$";
const ROOT_DONE: &str = "$root_done$";

fn error(code: &str, span: &Span, message: impl Into<String>) -> Box<Diagnostic> {
    Box::new(Diagnostic::error(code, message, span.clone()))
}

struct At<'a>(&'a Span);

impl At<'_> {
    fn expr(&self, kind: ExprKind) -> Expr {
        Expr::new(kind, self.0.clone())
    }
    fn stmt(&self, kind: StmtKind) -> Stmt {
        Stmt::new(kind, self.0.clone())
    }
    fn name(&self, name: &str) -> Expr {
        self.expr(ExprKind::Name(name.into()))
    }
    // Each occurrence of a lowered place needs fresh node IDs and the use-site span.
    fn place(&self, path: &Expr) -> Expr {
        match &path.kind {
            ExprKind::Name(n) => self.name(n),
            ExprKind::Member { value, name } => self.expr(ExprKind::Member {
                value: Box::new(self.place(value)),
                name: name.clone(),
            }),
            ExprKind::Index { value, index } => self.index(self.place(value), self.place(index)),
            _ => unreachable!("row places contain only names, fields and generated indices"),
        }
    }
    fn nat(&self, n: u64) -> Expr {
        self.expr(ExprKind::Literal(Literal::Nat(n)))
    }
    fn binary(&self, left: Expr, operator: &str, right: Expr) -> Expr {
        self.expr(ExprKind::Binary {
            left: Box::new(left),
            operator: operator.into(),
            right: Box::new(right),
        })
    }
    fn index(&self, value: Expr, index: Expr) -> Expr {
        self.expr(ExprKind::Index {
            value: Box::new(value),
            index: Box::new(index),
        })
    }
    fn call(&self, name: &str, arguments: Vec<Argument>) -> Expr {
        self.expr(ExprKind::Call {
            callee: Box::new(self.name(name)),
            arguments,
            type_arguments: vec![],
        })
    }
    fn ui(&self, name: &str, arguments: Vec<Argument>) -> Expr {
        self.call(&format!("{LIB}.{name}"), arguments)
    }
    fn command(&self, name: &str, arguments: Vec<Argument>) -> Stmt {
        let args = std::iter::once(arg(Mut, self.name(UI)))
            .chain(arguments)
            .collect();
        self.stmt(StmtKind::Expression(self.ui(name, args)))
    }
    fn bind(&self, name: &str, mutable: bool, value: Expr) -> Stmt {
        self.stmt(StmtKind::Binding {
            pattern: Pattern {
                kind: PatternKind::Name(name.into()),
                span: self.0.clone(),
            },
            value,
            annotation: None,
            mutable,
        })
    }
    fn block(&self, statements: Vec<Stmt>) -> Block {
        Block {
            statements,
            span: self.0.clone(),
        }
    }
    fn branch(&self, condition: Expr, statements: Vec<Stmt>) -> Stmt {
        self.stmt(StmtKind::If {
            condition,
            then_block: self.block(statements),
            else_block: None,
        })
    }
    fn inc(&self, name: &str) -> Stmt {
        self.stmt(StmtKind::Assignment {
            target: self.name(name),
            operator: "+=".into(),
            value: self.nat(1),
        })
    }
    fn ty(&self, name: &str) -> TypeExpr {
        TypeExpr {
            span: self.0.clone(),
            ..TypeExpr::named(name)
        }
    }
}

fn arg(mode: Ownership, value: Expr) -> Argument {
    Argument {
        mode,
        value,
        label: None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Content,
    Action,
}

fn ui_type<'a>(param: &'a Parameter, ns: &'a Namespace) -> Option<&'a str> {
    let name = param.annotation.as_ref()?.name.as_str();
    if let Some((module, short)) = name.rsplit_once('.') {
        if ns.aliases.get(module).map(String::as_str).unwrap_or(module) != "std.ui" {
            return None;
        }
        Some(short)
    } else if let Some(qualified) = ns.names.get(name) {
        qualified.strip_prefix("std.ui.")
    } else {
        matches!(name, "View" | "Action").then_some(name)
    }
}

fn slot(param: &Parameter, ns: &Namespace) -> Option<Slot> {
    match ui_type(param, ns)? {
        "View" => Some(Slot::Content),
        "Action" => Some(Slot::Action),
        _ => None,
    }
}

pub fn is_widget_function(f: &FunctionDecl) -> bool {
    f.exported
        && !internal(&f.name)
        && matches!(f.parameters.as_slice(), [ui, site, ..]
            if ui.mode == Mut && ui.name == "ui" && ui.annotation.as_ref().is_some_and(|t| t.name == "Ui")
            && site.name == "site" && site.annotation.as_ref().is_some_and(|t| t.name == "Nat"))
}

struct Widget {
    params: Vec<(String, Option<Slot>)>,
    builtin: bool,
}

pub fn lowered_view_keyword(f: &FunctionDecl) -> Option<&'static str> {
    if f.parameters.first().is_none_or(|p| p.name != UI) {
        return None;
    }
    let first = f.body.as_ref()?.statements.first().map(|s| &s.kind);
    let cached = matches!(first, Some(StmtKind::If {condition, ..})
        if matches!(&condition.kind, ExprKind::Call {callee, ..} if matches!(&callee.kind, ExprKind::Name(n) if n == "$widgets$.reuse")));
    Some(if cached { "cached view" } else { "view" })
}

fn widgets(entry: &ModuleUnit, modules: &Modules) -> BTreeMap<String, Widget> {
    let mut widgets = BTreeMap::new();
    for unit in std::iter::once(entry).chain(modules.values()) {
        let module = module_name(unit);
        let ns = namespace(unit);
        for stmt in &unit.program.statements {
            let (f, builtin) = match &stmt.kind {
                StmtKind::View(v) => (&v.function, false),
                StmtKind::Function(f) if module == "std.ui" && is_widget_function(f) => (f, true),
                _ => continue,
            };
            let params = f
                .parameters
                .iter()
                .skip(if builtin { 2 } else { 0 })
                .map(|p| (p.name.clone(), slot(p, &ns)))
                .collect();
            widgets.insert(format!("{module}.{}", f.name), Widget { params, builtin });
        }
    }
    widgets
}

fn pattern_names(p: &Pattern, f: &mut impl FnMut(&str)) {
    match &p.kind {
        PatternKind::Name(n) => f(n),
        PatternKind::Tuple(items)
        | PatternKind::Variant {
            arguments: items, ..
        } => {
            for item in items {
                pattern_names(item, f);
            }
        }
        _ => {}
    }
}

fn namespace(unit: &ModuleUnit) -> Namespace {
    let mut ns = Namespace::default();
    let module = module_name(unit);
    let mut local = |name: &str| {
        ns.names.insert(name.into(), format!("{module}.{name}"));
    };
    for stmt in &unit.program.statements {
        match &stmt.kind {
            StmtKind::View(v) => local(&v.function.name),
            StmtKind::Function(f) => local(&f.name),
            StmtKind::Class(c) => local(&c.name),
            StmtKind::Type(t) => local(&t.name),
            StmtKind::State(s) => local(&s.name),
            StmtKind::Effect(e) => local(&e.name),
            StmtKind::ValuePrototype { name, .. } => local(name),
            StmtKind::Binding { pattern, .. } => pattern_names(pattern, &mut local),
            _ => {}
        }
    }
    for stmt in &unit.program.statements {
        if let StmtKind::Import(i) = &stmt.kind {
            if i.names.is_empty() {
                let alias = i
                    .alias
                    .as_deref()
                    .unwrap_or_else(|| i.module.rsplit('.').next().unwrap());
                ns.aliases.insert(alias.into(), i.module.clone());
            }
            for name in &i.names {
                ns.names
                    .insert(name.clone(), format!("{}.{name}", i.module));
            }
        }
    }
    ns
}

/// Run before cache preparation, and again (idempotently) for direct checker clients.
pub fn lower_views(
    entry: &mut ModuleUnit,
    modules: &mut Modules,
) -> std::result::Result<(), Vec<Diagnostic>> {
    if !std::iter::once(&*entry)
        .chain(modules.values())
        .any(|unit| unit.program.has_views)
    {
        return Ok(());
    }
    let declares_view = std::iter::once(&*entry)
        .chain(modules.values())
        .any(|unit| {
            unit.program
                .statements
                .iter()
                .any(|s| matches!(s.kind, StmtKind::View(_)))
        });
    if declares_view
        && !modules.contains_key("std.ui")
        && let Some(ui) = standard_module("std.ui")
    {
        modules.insert("std.ui".into(), ui);
        resolver::complete_standard_modules(entry, modules);
    }
    let widgets = widgets(entry, modules);
    let mut site = 0;
    for unit in std::iter::once(entry)
        .chain(modules.values_mut())
        .filter(|u| u.program.has_views)
    {
        let mut pass = Lower {
            ns: namespace(unit),
            widgets: &widgets,
            site: &mut site,
            imports: BTreeMap::new(),
            scope: Scope::default(),
            state: vec![],
            exits: vec![],
            generic: false,
        };
        pass.statements(&mut unit.program.statements, Level::Module)
            .map_err(|d| vec![*d])?;
        unit.program.has_views = false;
        if !pass.imports.is_empty() {
            pass.imports.insert("std.ui".into(), LIB.into());
            for (module, alias) in pass.imports {
                unit.program
                    .statements
                    .push(At(&unit.program.span).stmt(StmtKind::Import(Import {
                        module,
                        alias: Some(alias),
                        names: vec![],
                        runtime_binding: false,
                    })));
            }
        }
    }
    Ok(())
}

#[derive(Clone, Default)]
struct Scope {
    build: bool,
    action: bool,
    action_position: ActionPosition,
    pure_callback: bool,
    root_pass: bool,
    cached: bool,
    locals: BTreeSet<String>,
    temps: BTreeSet<String>,
    slots: BTreeMap<String, Slot>,
    // A mutable row denotes a place, not a copied value or a long-lived alias.
    rows: BTreeMap<String, (Expr, String)>,
    lists: BTreeSet<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ActionPosition {
    #[default]
    Work,
    Tail,
    Loop,
}

#[derive(Clone, Copy)]
enum Exit {
    Slot,
    Row,
    LazyRow(u64),
    Loop,
}

#[derive(PartialEq, Eq)]
enum Level {
    Module,
    View,
    Block,
}

struct Lower<'a> {
    ns: Namespace,
    widgets: &'a BTreeMap<String, Widget>,
    site: &'a mut u64,
    imports: BTreeMap<String, String>,
    scope: Scope,
    state: Vec<(String, u64, Span)>,
    exits: Vec<Exit>,
    generic: bool,
}

impl Lower<'_> {
    fn fresh(&mut self) -> u64 {
        *self.site += 1;
        *self.site
    }

    fn resolve(&self, callee: &Expr) -> Option<String> {
        let path = expression_path(callee)?;
        if self.scope.locals.contains(path.split('.').next()?) {
            return None;
        }
        if let Some((head, tail)) = path.split_once('.') {
            return Some(format!(
                "{}.{tail}",
                self.ns.aliases.get(head).map_or(head, String::as_str)
            ));
        }
        self.ns.names.get(&path).cloned().or_else(|| {
            let name = format!("std.ui.{path}");
            self.widgets.contains_key(&name).then_some(name)
        })
    }

    fn reference(&mut self, canonical: &str) -> String {
        let (module, name) = canonical.rsplit_once('.').unwrap();
        let next = self.imports.len();
        let alias = self.imports.entry(module.into()).or_insert_with(|| {
            if module == "std.ui" {
                LIB.to_string()
            } else {
                format!("$views${next}")
            }
        });
        format!("{alias}.{name}")
    }

    fn close(&self, at: &At, returning: bool) -> Vec<Stmt> {
        let mut out = vec![];
        for exit in self.exits.iter().rev() {
            match exit {
                Exit::Slot => out.push(at.command("end_slot", vec![])),
                Exit::Row => out.push(at.command("leave", vec![])),
                Exit::LazyRow(site) => {
                    out.push(at.command("end_slot", vec![]));
                    out.push(at.command(
                        "Column",
                        vec![
                            arg(Ref, at.nat(*site)),
                            arg(Ref, at.nat(0)),
                            Argument {
                                label: Some("content".into()),
                                ..arg(Ref, at.name(&format!("$row_slot${site}")))
                            },
                        ],
                    ));
                    out.push(at.command("leave", vec![]));
                }
                Exit::Loop => {}
            }
            if !returning && !matches!(exit, Exit::Slot) {
                break;
            }
        }
        if returning {
            for (name, site, span) in &self.state {
                let at = At(span);
                out.push(at.command(
                    "keep",
                    vec![arg(Ref, at.nat(*site)), arg(Take, at.name(name))],
                ));
            }
        }
        out
    }

    fn finish(&self, at: &At) -> Vec<Stmt> {
        let mut out = self.close(at, true);
        if self.scope.root_pass {
            out.push(at.stmt(StmtKind::Assignment {
                target: at.name(ROOT_DONE),
                operator: "=".into(),
                value: at.expr(ExprKind::Literal(Literal::Bool(true))),
            }));
            out.push(at.stmt(StmtKind::Break));
        } else {
            out.push(at.stmt(StmtKind::Return(None)));
        }
        out
    }

    fn after_loop(&self, at: &At, out: &mut Vec<Stmt>) {
        if self.scope.root_pass {
            out.push(at.branch(at.name(ROOT_DONE), vec![at.stmt(StmtKind::Break)]));
        }
    }

    fn view(&mut self, view: ViewDecl) -> Result<FunctionDecl> {
        let mut f = view.function;
        let at = At(&f.span);
        self.reference("std.ui.Ui");
        let outer = std::mem::take(&mut self.scope);
        self.scope.build = true;
        self.scope.cached = view.cached;
        let mut inputs = vec![];
        for p in &mut f.parameters {
            self.scope.locals.insert(p.name.clone());
            let slot = slot(p, &self.ns);
            if p.mode == Take || (slot.is_some() && p.mode != Ref) {
                return Err(error(
                    "P611",
                    &p.span,
                    "A view borrows its inputs. Remove `take` and pass slots without `mut`.",
                ));
            }
            if view.cached && (p.mode != Ref || slot.is_some()) {
                return Err(error(
                    "P612",
                    &p.span,
                    "A cached view needs read-only data, not mut, Action or View inputs. Remove `cached`.",
                ));
            }
            if let Some(kind) = slot {
                if p.default.is_some() {
                    return Err(error(
                        "P614",
                        &p.span,
                        "A slot comes from its caller. Remove the default and pass a block or a matching slot.",
                    ));
                }
                self.scope.slots.insert(p.name.clone(), kind);
                if let Some(t) = &mut p.annotation
                    && !t.name.contains('.')
                {
                    t.name = format!("{LIB}.{}", t.name);
                }
            }
            if let Some(default) = &mut p.default {
                self.expression(default)?;
            }
            if view.cached {
                let pos = At(&p.span);
                let value = pos.name(&p.name);
                let input = if ui_type(p, &self.ns) == Some("Signal") {
                    pos.ui("signal_version", vec![arg(Ref, value)])
                } else {
                    value
                };
                inputs.push(input);
            }
        }
        let hidden = |name: &str, mode, ty: &str| Parameter {
            name: name.into(),
            mode,
            annotation: Some(at.ty(ty)),
            default: None,
            span: f.span.clone(),
        };
        f.parameters.splice(
            ..0,
            [
                hidden(UI, Mut, &format!("{LIB}.Ui")),
                hidden("$site$", Ref, "Nat"),
            ],
        );
        let body = f
            .body
            .as_mut()
            .ok_or_else(|| error("P611", &f.span, "Give this view a body."))?;
        self.statements(&mut body.statements, Level::View)?;
        if falls_through(body) {
            body.statements.extend(self.close(&at, true));
        }
        if view.cached {
            let data = match inputs.len() {
                0 => at.nat(0),
                1 => inputs.pop().unwrap(),
                _ => at.expr(ExprKind::Tuple(inputs)),
            };
            let test = at.ui(
                "reuse",
                vec![
                    arg(Mut, at.name(UI)),
                    arg(Ref, at.nat(self.fresh())),
                    arg(Ref, data),
                ],
            );
            body.statements
                .insert(0, at.branch(test, vec![at.stmt(StmtKind::Return(None))]));
        }
        self.state.clear();
        self.scope = outer;
        Ok(f)
    }
}

fn falls_through(block: &Block) -> bool {
    block.statements.last().is_none_or(statement_falls_through)
}

fn statement_falls_through(s: &Stmt) -> bool {
    match &s.kind {
        StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue => false,
        StmtKind::If {
            then_block,
            else_block: Some(other),
            ..
        }
        | StmtKind::Expression(Expr {
            kind:
                ExprKind::If {
                    then_block,
                    else_block: Some(other),
                    ..
                },
            ..
        }) => falls_through(then_block) || falls_through(other),
        StmtKind::Expression(Expr {
            kind: ExprKind::Match { arms, .. },
            ..
        }) => arms.iter().any(|arm| falls_through(&arm.body)),
        StmtKind::Scope(body) | StmtKind::Provide { body, .. } => falls_through(body),
        _ => true,
    }
}

fn root_name(e: &Expr) -> Option<&str> {
    match &e.kind {
        ExprKind::Name(n) => Some(n),
        ExprKind::Member { value, .. }
        | ExprKind::Index { value, .. }
        | ExprKind::Unary { operand: value, .. } => root_name(value),
        _ => None,
    }
}

pub fn internal(name: &str) -> bool {
    matches!(
        name,
        "enter"
            | "leave"
            | "slot"
            | "end_slot"
            | "place"
            | "action"
            | "fire"
            | "fired"
            | "ran"
            | "restore"
            | "keep"
            | "key"
            | "rows"
            | "pass"
            | "reuse"
            | "begin_canvas"
            | "end_canvas"
            | "signal_version"
    )
}

fn generated(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Name(n) if n.starts_with("$widgets$.") || n.starts_with("$views$"))
}

pub fn opaque_ui_type(name: &str) -> bool {
    matches!(
        name,
        "std.ui.View" | "std.ui.Action" | "std.ui.Painter" | "std.ui.Signal"
    )
}

fn implementation_function(name: &str, sig: &FunctionType) -> bool {
    sig.parameters.first().is_some_and(|p| p.name == UI)
        || (name.starts_with("std.ui.")
            && matches!(sig.parameters.as_slice(), [ui, site, ..] if ui.ty == Type::named("std.ui.Ui") && ui.mode == Mut && site.name == "site"))
}

/// The storage API is generic but the native key carries no type. Only the pass
/// may allocate sites or call the lowered functions, including through aliases.
pub(super) fn check_access(checker: &mut Checker, e: &Expr, name: &str) {
    if checker.module == "std.ui"
        || !matches!(e.kind, ExprKind::Name(_) | ExprKind::Member { .. })
        || generated(e)
    {
        return;
    }
    if name
        .strip_prefix("std.ui.")
        .is_some_and(|n| internal(n) || matches!(n, "run" | "draw" | "test"))
        || checker
            .result
            .functions
            .get(name)
            .is_some_and(|f| implementation_function(name, f))
    {
        checker.error(
            "P618",
            "Only a view can use this UI operation. Put the widget in a `view { ... }` block.",
            &e.span,
        );
    } else if opaque_ui_type(name)
        || name.rsplit_once('.').is_some_and(|(ty, field)| {
            opaque_ui_type(ty)
                && checker
                    .fields
                    .get(ty)
                    .is_some_and(|fields| fields.contains_key(field))
        })
    {
        checker.error(
            "P618",
            "Use the value that the UI gives you. Use `ui.signal`, `get` and `ui.set` for signals.",
            &e.span,
        );
    }
}
