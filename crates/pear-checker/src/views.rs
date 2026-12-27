//! Views are ordinary functions by the time we infer types. Slots and actions are
//! synchronous: neither the runtime nor a closure ever retains a Pear borrow.
use super::*;
use Ownership::{Mut, Ref, Take};

type Modules = BTreeMap<String, ModuleUnit>;
type Result<T> = std::result::Result<T, Diagnostic>;

// Two dollars make a macro slot, never a source identifier.
const UI: &str = "$ui$";
const LIB: &str = "$widgets$";

fn error(code: &str, span: &Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error(code, message, span.clone())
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
    fn path(&self, path: &str) -> Expr {
        let mut parts = path.split('.');
        let first = self.name(parts.next().unwrap());
        parts.fold(first, |value, name| {
            self.expr(ExprKind::Member {
                value: Box::new(value),
                name: name.into(),
            })
        })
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
            .map_err(|d| vec![d])?;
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
    pure_callback: bool,
    root_input: bool,
    cached: bool,
    locals: BTreeSet<String>,
    temps: BTreeSet<String>,
    slots: BTreeMap<String, Slot>,
    // A mutable row denotes a place, not a copied value or a long-lived alias.
    rows: BTreeMap<String, (String, String)>,
    lists: BTreeSet<String>,
}

#[derive(Clone, Copy)]
enum Exit {
    Slot,
    Row,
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
        out.push(at.stmt(StmtKind::Return(None)));
        out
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
        body.statements.extend(self.close(&at, true));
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

    fn local(&mut self, name: &str, span: &Span) -> Result<()> {
        if self.state.iter().any(|(n, _, _)| n == name) || self.scope.lists.contains(name) {
            return Err(error(
                "P613",
                span,
                format!("`{name}` is still in use by this view. Choose a different local name."),
            ));
        }
        self.scope.temps.remove(name);
        self.scope.rows.remove(name);
        self.scope.slots.remove(name);
        self.scope.locals.insert(name.into());
        Ok(())
    }

    fn pattern(&mut self, p: &Pattern) -> Result<()> {
        let mut result = Ok(());
        pattern_names(p, &mut |n| {
            if result.is_ok() {
                result = self.local(n, &p.span);
            }
        });
        result
    }

    fn block(&mut self, block: &mut Block) -> Result<()> {
        let outer = self.scope.clone();
        self.statements(&mut block.statements, Level::Block)?;
        self.scope = outer;
        Ok(())
    }

    fn function(&mut self, f: &mut FunctionDecl) -> Result<()> {
        let outer = self.scope.clone();
        let generic = self.generic;
        self.generic |= !f.type_parameters.is_empty();
        for p in &mut f.parameters {
            self.local(&p.name, &p.span)?;
            if let Some(e) = &mut p.default {
                self.expression(e)?;
            }
        }
        if let Some(body) = &mut f.body {
            self.block(body)?;
        }
        self.scope = outer;
        self.generic = generic;
        Ok(())
    }

    fn statements(&mut self, stmts: &mut Vec<Stmt>, level: Level) -> Result<()> {
        for mut stmt in std::mem::take(stmts) {
            let at = At(&stmt.span);
            let build = self.scope.build;
            let in_view = build || self.scope.action;
            match &mut stmt.kind {
                StmtKind::View(_) => {
                    if level != Level::Module {
                        return Err(error(
                            "P611",
                            &stmt.span,
                            "Declare views at module scope, outside other views.",
                        ));
                    }
                    let StmtKind::View(view) = stmt.kind else {
                        unreachable!()
                    };
                    stmt.kind = StmtKind::Function(self.view(view)?);
                }
                StmtKind::Function(f) => self.function(f)?,
                StmtKind::TypePrototype { methods, .. } => {
                    for f in methods {
                        self.function(f)?;
                    }
                }
                StmtKind::Class(class) => {
                    let generic = self.generic;
                    self.generic |= !class.type_parameters.is_empty();
                    for field in &mut class.fields {
                        if let Some(e) = &mut field.default {
                            self.expression(e)?;
                        }
                    }
                    for f in class
                        .methods
                        .iter_mut()
                        .chain(&mut class.constructor)
                        .chain(&mut class.destructor)
                    {
                        self.function(f)?;
                    }
                    self.generic = generic;
                }
                StmtKind::Expression(e) => {
                    if !in_view && self.root(e, None, stmts)? {
                        continue;
                    }
                    if in_view && self.call(e, None, stmts)? {
                        continue;
                    }
                    self.expression(e)?;
                }
                StmtKind::Widget { call, children } => {
                    if !build || !self.call(call, Some(std::mem::take(children)), stmts)? {
                        return Err(error(
                            "P614",
                            &stmt.span,
                            "Only a widget can take children. Call a view with a `content: View` parameter.",
                        ));
                    }
                    continue;
                }
                StmtKind::Binding {
                    pattern,
                    value,
                    mutable,
                    ..
                } => {
                    if !in_view && self.root(value, Some(pattern), stmts)? {
                        self.pattern(pattern)?;
                        stmts.push(stmt);
                        continue;
                    }
                    self.expression(value)?;
                    self.pattern(pattern)?;
                    if level == Level::View && *mutable {
                        let PatternKind::Name(name) = &pattern.kind else {
                            return Err(error(
                                "P613",
                                &pattern.span,
                                "Give each piece of view state its own `var` name.",
                            ));
                        };
                        let site = self.fresh();
                        self.state.push((name.clone(), site, pattern.span.clone()));
                        let restore = at.command(
                            "restore",
                            vec![arg(Ref, at.nat(site)), arg(Mut, at.name(name))],
                        );
                        stmts.push(stmt);
                        stmts.push(restore);
                        continue;
                    }
                    if (build || self.scope.pure_callback) && *mutable {
                        pattern_names(pattern, &mut |n| {
                            self.scope.temps.insert(n.into());
                        });
                    }
                }
                StmtKind::Assignment { target, value, .. } => {
                    self.write(target)?;
                    self.expression(target)?;
                    self.expression(value)?;
                }
                StmtKind::Return(e) => {
                    if self.scope.root_input {
                        return Err(error(
                            "P617",
                            &stmt.span,
                            "Return from a named view, not from an argument to the root view.",
                        ));
                    }
                    if in_view {
                        if e.is_some() {
                            return Err(error(
                                "P615",
                                &stmt.span,
                                "A view or action returns no value. Use `return` on its own.",
                            ));
                        }
                        stmts.extend(self.close(&at, true));
                    } else if let Some(e) = e {
                        self.expression(e)?;
                    }
                }
                StmtKind::If {
                    condition,
                    then_block,
                    else_block,
                } => {
                    self.expression(condition)?;
                    self.block(then_block)?;
                    if let Some(b) = else_block {
                        self.block(b)?;
                    }
                }
                StmtKind::For {
                    iterable,
                    body,
                    pattern,
                } => {
                    self.expression(iterable)?;
                    let outer = self.scope.clone();
                    self.pattern(pattern)?;
                    self.loop_body(body, stmts)?;
                    self.scope = outer;
                }
                StmtKind::Repeat { count, body }
                | StmtKind::While {
                    condition: count,
                    body,
                } => {
                    self.expression(count)?;
                    self.loop_body(body, stmts)?;
                }
                StmtKind::ViewFor { .. } => {
                    self.indexed(stmt, None, stmts)?;
                    continue;
                }
                StmtKind::Break | StmtKind::Continue if in_view => {
                    if self.scope.root_input && self.exits.is_empty() {
                        return Err(error(
                            "P617",
                            &stmt.span,
                            "Do not leave the draw loop from a root argument. Use a named view.",
                        ));
                    }
                    if self.scope.action
                        && matches!(
                            self.exits.iter().rev().find(|e| !matches!(e, Exit::Slot)),
                            Some(Exit::Row)
                        )
                    {
                        stmts.extend(self.finish(&at));
                        continue;
                    }
                    stmts.extend(self.close(&at, false));
                }
                StmtKind::Scope(body) => self.block(body)?,
                StmtKind::Provide { provider, body, .. } => {
                    if build || self.scope.pure_callback {
                        return Err(error(
                            "P610",
                            &stmt.span,
                            "A view cannot provide effects while building. Move `provide` into an action.",
                        ));
                    }
                    self.expression(provider)?;
                    self.block(body)?;
                }
                StmtKind::ValuePrototype { value, .. } => self.expression(value)?,
                _ => {}
            }
            stmts.push(stmt);
        }
        Ok(())
    }

    fn write(&self, e: &Expr) -> Result<()> {
        if (self.scope.build || self.scope.pure_callback)
            && !root_name(e)
                .is_some_and(|n| self.scope.temps.contains(n) && !self.scope.lists.contains(n))
        {
            return Err(error(
                "P610",
                &e.span,
                "A view cannot change this value while building. Move the change into an action or pass `mut` to a widget.",
            ));
        }
        Ok(())
    }

    fn expression(&mut self, e: &mut Expr) -> Result<()> {
        let span = &e.span;
        match &mut e.kind {
            ExprKind::ViewBlock(_) => {
                return Err(error(
                    "P614",
                    span,
                    "Use `view { ... }` for a widget slot or as the root of ui.run, ui.draw or ui.test.",
                ));
            }
            ExprKind::Name(n) => {
                if self.scope.slots.contains_key(n) {
                    return Err(error(
                        "P614",
                        span,
                        format!(
                            "`{n}` cannot be stored or passed to a function. Call it or forward it to a matching widget slot."
                        ),
                    ));
                }
                if let Some((list, index)) = self.scope.rows.get(n) {
                    let at = At(span);
                    e.kind = at.index(at.path(list), at.name(index)).kind;
                }
            }
            ExprKind::Literal(_) => {}
            ExprKind::Try(_) if self.scope.build || self.scope.action => {
                return Err(error(
                    "P615",
                    span,
                    "`try` would leave the view without saving its state. Handle the result with `match` in the action.",
                ));
            }
            ExprKind::Spawn(_) | ExprKind::Await(_)
                if self.scope.build || self.scope.pure_callback =>
            {
                return Err(error(
                    "P610",
                    span,
                    "A view cannot run tasks while building. Move the task into an action.",
                ));
            }
            ExprKind::Try(v)
            | ExprKind::Spawn(v)
            | ExprKind::Await(v)
            | ExprKind::Member { value: v, .. } => self.expression(v)?,
            ExprKind::Unary { operand, operator } => {
                if operator == "mut" || operator == "take" {
                    self.write(operand)?;
                }
                self.expression(operand)?;
            }
            ExprKind::Tuple(items)
            | ExprKind::List(items)
            | ExprKind::Set(items)
            | ExprKind::CompareChain {
                operands: items, ..
            } => {
                for v in items {
                    self.expression(v)?;
                }
            }
            ExprKind::Map(items) => {
                for (k, v) in items {
                    self.expression(k)?;
                    self.expression(v)?;
                }
            }
            ExprKind::Binary { left, right, .. }
            | ExprKind::Index {
                value: left,
                index: right,
            } => {
                self.expression(left)?;
                self.expression(right)?;
            }
            ExprKind::With { value, fields } => {
                self.expression(value)?;
                for (_, v) in fields {
                    self.expression(v)?;
                }
            }
            ExprKind::Call {
                callee, arguments, ..
            } => {
                self.expression(callee)?;
                for a in arguments {
                    if a.mode != Ref {
                        self.write(&a.value)?;
                    }
                    self.expression(&mut a.value)?;
                }
            }
            ExprKind::If {
                condition,
                then_block,
                else_block,
            } => {
                self.expression(condition)?;
                self.block(then_block)?;
                if let Some(b) = else_block {
                    self.block(b)?;
                }
            }
            ExprKind::Match { value, arms } => {
                self.expression(value)?;
                for arm in arms {
                    let outer = self.scope.clone();
                    self.pattern(&arm.pattern)?;
                    if let Some(g) = &mut arm.guard {
                        self.expression(g)?;
                    }
                    self.block(&mut arm.body)?;
                    self.scope = outer;
                }
            }
            ExprKind::Lambda {
                parameters, body, ..
            } => {
                let outer = self.scope.clone();
                self.scope.pure_callback |= self.scope.build;
                self.scope.temps.clear();
                self.scope.action = false;
                self.scope.build = false;
                self.scope.root_input = false;
                for p in parameters {
                    self.local(&p.name, &p.span)?;
                    if let Some(e) = &mut p.default {
                        self.expression(e)?;
                    }
                    if p.mode != Ref {
                        self.scope.temps.insert(p.name.clone());
                    }
                }
                self.block(body)?;
                self.scope = outer;
            }
        }
        Ok(())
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

impl Lower<'_> {
    fn call(&mut self, e: &mut Expr, children: Option<Block>, out: &mut Vec<Stmt>) -> Result<bool> {
        let ExprKind::Call {
            callee,
            arguments,
            type_arguments,
        } = &mut e.kind
        else {
            return Ok(false);
        };
        let at = At(&e.span);
        if let ExprKind::Name(n) = &callee.kind
            && let Some(slot) = self.scope.slots.get(n)
        {
            if !arguments.is_empty()
                || !type_arguments.is_empty()
                || children.is_some()
                || self.scope.action != (*slot == Slot::Action)
            {
                return Err(error(
                    "P614",
                    &e.span,
                    "Call a View while building, or an Action inside another action. Pass no arguments.",
                ));
            }
            out.push(at.command(
                if *slot == Slot::Action {
                    "fire"
                } else {
                    "place"
                },
                vec![arg(Ref, at.name(n))],
            ));
            return Ok(true);
        }
        let Some(canonical) = self.resolve(callee) else {
            return Ok(false);
        };
        let Some(widget) = self.widgets.get(&canonical) else {
            return Ok(false);
        };
        if self.scope.action {
            return Err(error(
                "P614",
                &e.span,
                "Move this widget outside the action. Actions change data, not the layout.",
            ));
        }
        let site = self.fresh();
        let mut ran = !widget.builtin;
        let mut handlers = vec![];
        if let Some(body) = children {
            arguments.push(Argument {
                value: At(&body.span.clone()).expr(ExprKind::ViewBlock(body)),
                label: Some("content".into()),
                mode: Ref,
            });
        }
        let mut row_height = None;
        if canonical == "std.ui.LazyColumn" {
            if !arguments
                .iter()
                .any(|a| matches!(a.value.kind, ExprKind::ViewBlock(_)))
            {
                return Err(lazy_error(&e.span));
            }
            let height = arguments
                .iter_mut()
                .enumerate()
                .find(|(i, a)| a.label.as_deref().map_or(*i == 0, |l| l == "row_height"))
                .ok_or_else(|| error("P616", &e.span, "Give LazyColumn a `row_height`."))?
                .1;
            self.expression(&mut height.value)?;
            let name = format!("$height${site}");
            let mut binding = at.bind(
                &name,
                false,
                std::mem::replace(&mut height.value, at.name(&name)),
            );
            if let StmtKind::Binding { annotation, .. } = &mut binding.kind {
                *annotation = Some(at.ty("Float"));
            }
            out.push(binding);
            row_height = Some(name);
        }
        if canonical == "std.ui.Canvas"
            && arguments
                .iter()
                .enumerate()
                .any(|(i, a)| a.label.as_deref().map_or(i == 3, |n| n == "draw"))
        {
            return self.canvas(e, site, out);
        }
        for (i, a) in arguments.iter_mut().enumerate() {
            let param = match &a.label {
                Some(label) => widget.params.iter().find(|(name, _)| name == label),
                None => widget.params.get(i),
            };
            if a.mode == Take {
                self.write(&a.value)?;
            }
            if a.mode == Mut {
                if self.scope.cached {
                    return Err(error(
                        "P612",
                        &a.value.span,
                        "A cached view cannot lend mutable data. Remove `cached`.",
                    ));
                }
                ran = true;
            }
            let Some(slot) = param.and_then(|(_, s)| *s) else {
                self.expression(&mut a.value)?;
                continue;
            };
            if slot == Slot::Action {
                ran = true;
            }
            if let ExprKind::Name(n) = &a.value.kind
                && self.scope.slots.get(n) == Some(&slot)
            {
                continue;
            }
            let id = self.fresh();
            let name = format!("$slot${id}");
            let pos = At(&a.value.span);
            let handle = |op| pos.ui(op, vec![arg(Mut, pos.name(UI)), arg(Ref, pos.nat(id))]);
            match (&mut a.value.kind, slot) {
                (ExprKind::ViewBlock(body), Slot::Content) => {
                    let open = pos.bind(&name, false, handle("slot"));
                    self.exits.push(Exit::Slot);
                    if let Some(height) = &row_height {
                        if body.statements.len() != 1 {
                            return Err(lazy_error(&body.span));
                        }
                        let mut rows = vec![];
                        self.indexed(
                            body.statements.remove(0),
                            Some((site, height, &mut rows)),
                            out,
                        )?;
                        out.push(open);
                        out.extend(rows);
                    } else {
                        self.block(body)?;
                        out.push(open);
                        out.push(pos.branch(
                            pos.expr(ExprKind::Literal(Literal::Bool(true))),
                            std::mem::take(&mut body.statements),
                        ));
                    }
                    self.exits.pop();
                    out.push(pos.command("end_slot", vec![]));
                }
                (
                    ExprKind::Lambda {
                        parameters,
                        body,
                        return_type,
                    },
                    Slot::Action,
                ) if parameters.is_empty()
                    && return_type.as_ref().is_none_or(|t| t.name == "Unit") =>
                {
                    if self.scope.cached {
                        return Err(error(
                            "P612",
                            &a.value.span,
                            "A cached view cannot run actions. Remove `cached`.",
                        ));
                    }
                    out.push(pos.bind(&name, false, handle("action")));
                    self.scope.build = false;
                    self.scope.action = true;
                    self.block(body)?;
                    self.scope.action = false;
                    self.scope.build = true;
                    body.statements.extend(self.finish(&pos));
                    let condition = pos.ui(
                        "fired",
                        vec![arg(Ref, pos.name(UI)), arg(Ref, pos.name(&name))],
                    );
                    handlers.push(pos.stmt(StmtKind::Expression(pos.expr(ExprKind::If {
                        condition: Box::new(condition),
                        then_block: std::mem::take(body),
                        else_block: None,
                    }))));
                }
                _ => {
                    return Err(error(
                        "P614",
                        &a.value.span,
                        "Pass `view { ... }` for a View, `fn() { ... }` for an Action, or forward a matching parameter.",
                    ));
                }
            }
            a.value = pos.name(&name);
        }
        callee.kind = ExprKind::Name(self.reference(&canonical));
        arguments.splice(..0, [arg(Mut, at.name(UI)), arg(Ref, at.nat(site))]);
        if !widget.builtin {
            out.push(at.command("enter", vec![arg(Ref, at.nat(site)), arg(Ref, at.nat(0))]));
        }
        let call = Expr {
            id: e.id,
            span: e.span.clone(),
            kind: std::mem::replace(&mut e.kind, ExprKind::Literal(Literal::Unit)),
        };
        out.push(at.stmt(StmtKind::Expression(call)));
        if !widget.builtin {
            out.push(at.command("leave", vec![]));
        }
        out.extend(handlers);
        if ran {
            out.push(at.branch(at.ui("ran", vec![arg(Ref, at.name(UI))]), self.finish(&at)));
        }
        Ok(true)
    }

    // Invoke the closure here instead of storing it in an unqualified function
    // parameter. Its captures, receiver loan, and return type remain checked.
    fn canvas(&mut self, e: &mut Expr, site: u64, out: &mut Vec<Stmt>) -> Result<bool> {
        let at = At(&e.span);
        let ExprKind::Call {
            callee,
            arguments,
            type_arguments,
        } = &mut e.kind
        else {
            unreachable!()
        };
        let widget = &self.widgets["std.ui.Canvas"];
        let mut args = vec![arg(Mut, at.name(UI)), arg(Ref, at.nat(site))];
        let mut draw = None;
        for (i, mut a) in std::mem::take(arguments).into_iter().enumerate() {
            let label = a
                .label
                .as_deref()
                .or_else(|| widget.params.get(i).map(|p| p.0.as_str()));
            if label == Some("draw") {
                if a.mode != Ref || draw.is_some() {
                    return Err(error(
                        "P614",
                        &a.value.span,
                        "Pass one draw function, without `mut` or `take`.",
                    ));
                }
                self.expression(&mut a.value)?;
                draw = Some(a.value);
            } else {
                if a.mode != Ref {
                    self.write(&a.value)?;
                }
                if i > 3 && a.label.is_none() {
                    a.label = label.map(str::to_owned);
                }
                self.expression(&mut a.value)?;
                args.push(a);
            }
        }
        callee.kind = ExprKind::Name(format!("{LIB}.begin_canvas"));
        let open = at.expr(ExprKind::Call {
            callee: callee.clone(),
            arguments: args,
            type_arguments: std::mem::take(type_arguments),
        });
        let id = format!("$canvas${site}");
        let painter = format!("$painter${site}");
        out.push(at.bind(&id, false, open));
        let draw = draw.expect("matched draw argument");
        let pos = At(&draw.span.clone());
        let invoke = pos.expr(ExprKind::Call {
            callee: Box::new(draw),
            arguments: vec![arg(Mut, pos.name(&painter))],
            type_arguments: vec![],
        });
        let mut check = pos.bind(&format!("$draw${site}"), false, invoke);
        if let StmtKind::Binding { annotation, .. } = &mut check.kind {
            *annotation = Some(pos.ty("Unit"));
        }
        out.push(at.branch(
            at.binary(at.name(&id), "!=", at.nat(0)),
            vec![
                at.bind(
                    &painter,
                    true,
                    at.ui("Painter", vec![arg(Ref, at.name(&id))]),
                ),
                check,
                at.command("end_canvas", vec![arg(Ref, at.name(&id))]),
            ],
        ));
        Ok(true)
    }

    fn loop_body(&mut self, body: &mut Block, out: &mut Vec<Stmt>) -> Result<()> {
        if !self.scope.build {
            self.exits.push(Exit::Loop);
            self.block(body)?;
            self.exits.pop();
            return Ok(());
        }
        let at = At(&body.span.clone());
        let site = self.fresh();
        let index = format!("$row${site}");
        out.push(at.bind(&index, true, at.nat(0)));
        self.exits.push(Exit::Row);
        self.block(body)?;
        self.exits.pop();
        body.statements.splice(
            ..0,
            [
                at.command(
                    "enter",
                    vec![arg(Ref, at.nat(site)), arg(Ref, at.name(&index))],
                ),
                at.inc(&index),
            ],
        );
        body.statements.push(at.command("leave", vec![]));
        Ok(())
    }

    fn indexed(
        &mut self,
        stmt: Stmt,
        lazy: Option<(u64, &str, &mut Vec<Stmt>)>,
        out: &mut Vec<Stmt>,
    ) -> Result<()> {
        let at = At(&stmt.span);
        let (item, index, mut iterable, mutable, mut key, mut body) = match stmt.kind {
            StmtKind::ViewFor {
                item,
                index,
                iterable,
                mutable,
                key,
                body,
            } => (item, index, iterable, mutable, key, body),
            StmtKind::For {
                pattern:
                    Pattern {
                        kind: PatternKind::Name(item),
                        ..
                    },
                iterable,
                body,
            } => (item, None, iterable, false, None, body),
            _ => return Err(lazy_error(&stmt.span)),
        };
        if !self.scope.build {
            return Err(error(
                "P616",
                &stmt.span,
                "Use `at`, `mut` and `by` only in a view's build loop.",
            ));
        }
        let outer = self.scope.clone();
        let site = self.fresh();
        let cursor = format!("$cursor${site}");
        let idx = format!("$index${site}");
        if index.as_ref() == Some(&item) {
            return Err(error(
                "P616",
                &stmt.span,
                "Give the row and its index different names.",
            ));
        }
        self.expression(&mut iterable)?;
        let list = if let Some(path) = expression_path(&iterable) {
            self.scope
                .lists
                .insert(root_name(&iterable).unwrap().into());
            path
        } else if mutable {
            return Err(error(
                "P616",
                &iterable.span,
                "Give the mutable list a name before the loop.",
            ));
        } else {
            let name = format!("$items${site}");
            out.push(at.bind(&name, false, iterable));
            name
        };
        if let Some(n) = &index {
            self.local(n, &stmt.span)?;
        }
        self.local(&item, &stmt.span)?;
        let len_name = if mutable {
            "$mut_list_len$"
        } else {
            "$list_len$"
        };
        let len = at.call(len_name, vec![arg(Ref, at.path(&list))]);
        let (start, end, dest) = if let Some((parent, height, rows)) = lazy {
            let range = format!("$range${site}");
            let visible = at.ui(
                "rows",
                vec![
                    arg(Mut, at.name(UI)),
                    arg(Ref, at.nat(parent)),
                    arg(Ref, len),
                    arg(Ref, at.name(height)),
                ],
            );
            out.push(at.bind(&range, false, visible));
            (
                at.index(at.name(&range), at.nat(0)),
                at.index(at.name(&range), at.nat(1)),
                rows,
            )
        } else {
            (at.nat(0), len, out)
        };
        dest.push(at.bind(&cursor, true, start));
        // Advance before executing the body, so `continue` cannot repeat the same row.
        let mut inner = vec![at.bind(&idx, false, at.name(&cursor)), at.inc(&cursor)];
        if let Some(n) = index {
            inner.push(at.bind(&n, false, at.name(&idx)));
        }
        if mutable {
            self.scope.rows.insert(item, (list, idx.clone()));
        } else {
            inner.push(at.bind(&item, false, at.index(at.path(&list), at.name(&idx))));
        }
        let key = if let Some(mut k) = key.take() {
            self.expression(&mut k)?;
            let name = format!("$key${site}");
            let value = at.ui(
                "key",
                vec![arg(Ref, at.name(UI)), arg(Ref, at.nat(site)), arg(Ref, k)],
            );
            inner.push(at.bind(&name, false, value));
            at.name(&name)
        } else {
            at.name(&idx)
        };
        inner.push(at.command("enter", vec![arg(Ref, at.nat(site)), arg(Ref, key)]));
        self.exits.push(Exit::Row);
        self.block(&mut body)?;
        self.exits.pop();
        inner.append(&mut body.statements);
        inner.push(at.command("leave", vec![]));
        dest.push(at.stmt(StmtKind::While {
            condition: at.binary(at.name(&cursor), "<", end),
            body: at.block(inner),
        }));
        self.scope = outer;
        Ok(())
    }
}

fn lazy_error(span: &Span) -> Diagnostic {
    error(
        "P616",
        span,
        "LazyColumn needs one `for item in items` loop over a list.",
    )
}

impl Lower<'_> {
    fn root(
        &mut self,
        value: &mut Expr,
        binding: Option<&Pattern>,
        out: &mut Vec<Stmt>,
    ) -> Result<bool> {
        let at = At(&value.span);
        let (expr, propagated) = match &mut value.kind {
            ExprKind::Try(inner) => (&mut inner.kind, true),
            kind => (kind, false),
        };
        let ExprKind::Call {
            callee,
            arguments,
            type_arguments,
        } = expr
        else {
            return Ok(false);
        };
        let Some(name) = self.resolve(callee) else {
            return Ok(false);
        };
        let test = name == "std.ui.test";
        let run = name == "std.ui.run";
        if !(test || run || name == "std.ui.draw")
            || !arguments
                .iter()
                .any(|a| matches!(a.value.kind, ExprKind::ViewBlock(_)))
        {
            return Ok(false);
        }
        let bad = || {
            error(
                "P617",
                at.0,
                "Use `try ui.run(title, view { App() })`, `ui.draw(mut window, view { App() })` or `var window = try ui.test(view { App() })`.",
            )
        };
        if test != binding.is_some()
            || (run || test) != propagated
            || !type_arguments.is_empty()
            || arguments.len() != if test { 1 } else { 2 }
        {
            return Err(bad());
        }
        let content = arguments.pop().unwrap();
        if content.mode != Ref || content.label.is_some_and(|l| l != "content") {
            return Err(bad());
        }
        let ExprKind::ViewBlock(mut block) = content.value.kind else {
            return Err(bad());
        };
        let [
            Stmt {
                kind: StmtKind::Expression(root),
                ..
            },
        ] = block.statements.as_mut_slice()
        else {
            return Err(bad());
        };
        let ExprKind::Call {
            callee,
            arguments: inputs,
            ..
        } = &mut root.kind
        else {
            return Err(bad());
        };
        let Some(canonical) = self.resolve(callee) else {
            return Err(bad());
        };
        if !self.widgets.contains_key(&canonical) {
            return Err(bad());
        }
        self.reference("std.ui.Ui");
        callee.kind = ExprKind::Name(self.reference(&canonical));
        let site = self.fresh();
        let open = |args| at.expr(ExprKind::Try(Box::new(at.ui("open", args))));
        let window = if test {
            let w = format!("$window${site}");
            out.push(at.bind(
                &w,
                true,
                open(vec![
                    arg(
                        Ref,
                        at.expr(ExprKind::Literal(Literal::String("Test".into()))),
                    ),
                    Argument {
                        label: Some("headless".into()),
                        ..arg(Ref, at.expr(ExprKind::Literal(Literal::Bool(true))))
                    },
                ]),
            ));
            value.kind = ExprKind::Unary {
                operator: "take".into(),
                operand: Box::new(at.name(&w)),
            };
            w
        } else if run {
            let title = arguments.pop().unwrap();
            if title.mode != Ref || title.label.as_ref().is_some_and(|l| l != "title") {
                return Err(bad());
            }
            let w = format!("$window${site}");
            out.push(at.bind(&w, true, open(vec![title])));
            w
        } else {
            if self.generic {
                return Err(error(
                    "P617",
                    at.0,
                    "Move ui.draw outside the generic function so this window's state always has one type.",
                ));
            }
            let target = arguments.pop().unwrap();
            if target.mode != Mut || target.label.is_some_and(|l| l != "ui") {
                return Err(bad());
            }
            let ExprKind::Name(w) = target.value.kind else {
                return Err(bad());
            };
            w
        };
        let ui = || arg(Mut, at.name(&window));
        self.scope.build = true;
        self.scope.root_input = true;
        for a in inputs.iter_mut() {
            if a.mode == Take {
                return Err(error(
                    "P611",
                    &a.value.span,
                    "A root may run many times. Pass an input by reference or use `mut`, not `take`.",
                ));
            }
            self.expression(&mut a.value)?;
        }
        self.scope.build = false;
        self.scope.root_input = false;
        inputs.splice(..0, [ui(), arg(Ref, at.nat(site))]);
        let pass = at.stmt(StmtKind::While {
            condition: at.ui("pass", vec![ui()]),
            body: at.block(vec![
                at.stmt(StmtKind::Expression(at.ui(
                    "enter",
                    vec![ui(), arg(Ref, at.nat(site)), arg(Ref, at.nat(0))],
                ))),
                block.statements.remove(0),
                at.stmt(StmtKind::Expression(at.ui("leave", vec![ui()]))),
            ]),
        });
        if run {
            out.push(at.stmt(StmtKind::While {
                condition: at.expr(ExprKind::Try(Box::new(at.ui("next", vec![ui()])))),
                body: at.block(vec![pass]),
            }));
            out.push(at.stmt(StmtKind::Expression(at.ui("close", vec![ui()]))));
        } else {
            out.push(pass);
        }
        Ok(true)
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

#[derive(Default)]
pub(super) struct Calls {
    pub(super) aliases: BTreeMap<u64, String>,
    targets: BTreeMap<NodeId, String>,
    roots: Vec<Expr>,
}

pub(super) fn call_target(checker: &Checker, e: &Expr) -> String {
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

pub(super) fn record_call(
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

pub(super) fn record_capture_dependencies(checker: &Checker, context: &mut FunctionContext) {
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stored {
    Key,
    State,
    Cache,
}

impl Stored {
    fn prefix(self) -> &'static str {
        match self {
            Self::Key => "$ui-key:",
            Self::State => "$ui-state:",
            Self::Cache => "$ui-cache:",
        }
    }
}

pub(super) fn check_storage_contracts(
    checker: &mut Checker,
    callee: &Expr,
    sig: &FunctionType,
    substitutions: &BTreeMap<String, Type>,
    args: &[Argument],
) {
    if let ExprKind::Name(name) = &callee.kind
        && matches!(name.as_str(), "$list_len$" | "$mut_list_len$")
        && let Some(list) = args.first()
        && !matches!(checker.result.types.get(&list.value.id), Some(Type::Named(n, _)) if n == "List")
    {
        checker.error(
            "P616",
            "Use a List in a keyed, indexed or lazy view loop.",
            &list.value.span,
        );
    }
    if let ExprKind::Name(name) = &callee.kind
        && let Some(rule) = match name.as_str() {
            "$widgets$.restore" | "$widgets$.keep" => Some(Stored::State),
            "$widgets$.key" => Some(Stored::Key),
            "$widgets$.reuse" => Some(Stored::Cache),
            _ => None,
        }
        && let Some(value) = args.last()
        && let Some(ty) = checker.result.types.get(&value.value.id).cloned()
    {
        validate_stored_type(checker, &ty, rule, &value.value.span, &mut BTreeSet::new());
    }
    for contract in &sig.call_contracts {
        for rule in [Stored::Key, Stored::State, Stored::Cache] {
            if let Some(var) = contract.strip_prefix(rule.prefix())
                && let Some(ty) = substitutions.get(var)
            {
                validate_stored_type(checker, ty, rule, &callee.span, &mut BTreeSet::new());
            }
        }
    }
}

fn validate_stored_type(
    checker: &mut Checker,
    ty: &Type,
    rule: Stored,
    span: &Span,
    visiting: &mut BTreeSet<String>,
) {
    if let Type::Variable(n) = ty {
        if let Some(c) = &mut checker.context {
            c.inferred_contracts.insert(format!("{}{n}", rule.prefix()));
        }
        return;
    }
    if rule == Stored::Key {
        if !matches!(checker.base_type(ty), Type::Int | Type::Nat | Type::String) {
            checker.error("P616", "Use an Int, Nat or String for the row key.", span);
        }
        return;
    }
    if rule == Stored::Cache && (checker.linear_type(ty) || matches!(ty, Type::Function(_))) {
        checker.error(
            "P612",
            "Pear cannot copy this input for comparison. Pass plain data or remove `cached`.",
            span,
        );
        return;
    }
    match ty {
        Type::Task(_) => checker.error(
            "P613",
            "A task cannot live in saved view state. Await it in an action.",
            span,
        ),
        Type::Function(_) if checker.has_local_captures(ty) => checker.error(
            "P613",
            "A saved function cannot borrow local data. Keep it inside the action.",
            span,
        ),
        Type::Named(name, _)
            if matches!(
                name.as_str(),
                "std.ui.View" | "std.ui.Action" | "std.ui.Painter" | "std.ui.Ui"
            ) =>
        {
            checker.error(
                "P613",
                "This UI value lasts for one call. Do not save it in a view.",
                span,
            )
        }
        Type::Tuple(items) | Type::Named(_, items) => {
            for item in items {
                validate_stored_type(checker, item, rule, span, visiting);
            }
            if let Type::Named(name, _) = ty
                && visiting.insert(name.clone())
            {
                if let Some(Definition {
                    kind: DefinitionKind::Class(c),
                    ..
                }) = checker.definitions.get(name)
                {
                    let subs = c
                        .type_parameters
                        .iter()
                        .cloned()
                        .zip(items.iter().cloned())
                        .collect();
                    let fields = checker
                        .fields
                        .get(name)
                        .into_iter()
                        .flat_map(|m| m.values())
                        .map(|(t, _)| declarations::substitute(t, &subs))
                        .collect::<Vec<_>>();
                    for field in fields {
                        validate_stored_type(checker, &field, rule, span, visiting);
                    }
                }
                visiting.remove(name);
            }
        }
        Type::Result(a, b) => {
            validate_stored_type(checker, a, rule, span, visiting);
            validate_stored_type(checker, b, rule, span, visiting);
        }
        Type::State { machine, stage } if visiting.insert(machine.clone()) => {
            let fields = checker
                .state_fields
                .get(machine)
                .into_iter()
                .flatten()
                .filter(|(name, _)| stage.as_ref().is_none_or(|s| s == *name))
                .flat_map(|(_, fs)| fs.iter().cloned())
                .collect::<Vec<_>>();
            for field in fields {
                validate_stored_type(checker, &field, rule, span, visiting);
            }
            visiting.remove(machine);
        }
        _ => {}
    }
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
pub(super) fn uses_builders(unit: &ModuleUnit) -> bool {
    unit.program
        .statements
        .iter()
        .any(|s| matches!(&s.kind, StmtKind::Import(i) if i.alias.as_deref() == Some(LIB)))
}

fn check_site_type(checker: &mut Checker, e: &Expr, states: &mut BTreeMap<u64, Type>) {
    let ExprKind::Call {
        callee, arguments, ..
    } = &e.kind
    else {
        return;
    };
    if !matches!(&callee.kind, ExprKind::Name(n) if n == "$widgets$.restore" || n == "$widgets$.keep")
    {
        return;
    }
    let [_, site, value] = arguments.as_slice() else {
        return;
    };
    let ExprKind::Literal(Literal::Nat(site)) = site.value.kind else {
        return;
    };
    if let Some(actual) = checker.result.types.get(&value.value.id)
        && states.entry(site).or_insert_with(|| actual.clone()) != actual
    {
        checker.error(
            "P613",
            "Saved state must keep its original type. Store the new value in a different variable.",
            &value.value.span,
        );
    }
}

pub(super) fn check_purity(checker: &mut Checker, units: &Modules) {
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
                check_site_type(checker, e, &mut state_types);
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
