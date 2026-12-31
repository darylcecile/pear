mod records;

use super::facts::{Abi, Layout, Storage};
use super::*;
use pear_core::types::Type;
mod calls;
mod declarations;
mod expressions;
mod patterns;
mod statements;
use super::ir::*;
use Arg::{Addr, Int, Null, Param, Size, Slot as S, Str, Wide, Zero};
use pear_core::Span;
use std::ops::{Deref, DerefMut};

#[derive(Clone)]
enum Owner {
    Frame(Slot),
    Global(String),
    Borrow,
    Scalar,
    Record(Layout),
    Records(Layout, usize),
    Compact(Arg),
}
#[derive(Clone)]
struct Value {
    code: Arg,
    owner: Owner,
}

enum Tail {
    Value { result: Slot, frame: Slot },
    Scalar(Slot),
    Record(Slot, Layout),
    Discard,
}

enum Called {
    Owned(Arg),
    Scalar(Arg),
    Record(Arg, Layout),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Start {
    Sync,
    Spawn,
    Async,
}
/// Only checked private operations with owned returns. Fallible entries
/// must produce a fresh Result, never a view into an argument.
fn direct_primitive(name: &str) -> Option<(&'static str, &'static str)> {
    let name = name.strip_prefix("pear.runtime.")?;
    if let Some((_, operation)) = pear_runtime::ui_primitive(name) {
        return Some(("pear_ui_op", operation));
    }
    Some(match name {
        "json.doc_field" => ("pear_json_lookup", "PEAR_JSON_FIELD"),
        "json.doc_item" => ("pear_json_lookup", "PEAR_JSON_ITEM"),
        "json.doc_root" => ("pear_json_lookup", "PEAR_JSON_ROOT"),
        "json.doc_next" => ("pear_json_lookup", "PEAR_JSON_NEXT"),
        "json.doc_kind" => ("pear_json_lookup", "PEAR_JSON_KIND"),
        "json.doc_emit" => ("pear_json_lookup", "PEAR_JSON_EMIT"),
        "json.doc_number" => ("pear_json_lookup", "PEAR_JSON_NUMBER"),
        "json.doc_bool" => ("pear_json_lookup", "PEAR_JSON_BOOL"),
        "json.doc_string" => ("pear_json_lookup", "PEAR_JSON_STRING"),
        "json.doc_int" => ("pear_json_lookup", "PEAR_JSON_INT"),
        "json.doc_float" => ("pear_json_lookup", "PEAR_JSON_FLOAT"),
        "json.doc_write" => ("pear_json_lookup", "PEAR_JSON_WRITE"),
        "json.doc_write_string" => ("pear_json_lookup", "PEAR_JSON_WRITE_STRING"),
        "builder.create" => ("pear_builder_op", "PEAR_BUILDER_CREATE"),
        "builder.append" => ("pear_builder_op", "PEAR_BUILDER_APPEND"),
        "builder.append_bytes" => ("pear_builder_op", "PEAR_BUILDER_APPEND_BYTES"),
        "builder.to_text" => ("pear_builder_op", "PEAR_BUILDER_TO_TEXT"),
        "builder.to_bytes" => ("pear_builder_op", "PEAR_BUILDER_TO_BYTES"),
        "builder.drain_bytes" => ("pear_builder_op", "PEAR_BUILDER_DRAIN_BYTES"),
        "data.get" => ("pear_data_op", "PEAR_DATA_GET"),
        "data.put" => ("pear_data_op", "PEAR_DATA_PUT"),
        "data.contains" => ("pear_data_op", "PEAR_DATA_CONTAINS"),
        "data.append" => ("pear_data_op", "PEAR_DATA_APPEND"),
        "data.remove" => ("pear_data_op", "PEAR_DATA_REMOVE"),
        "data.text" => ("pear_data_op", "PEAR_DATA_TEXT"),
        "data.slice_bytes" => ("pear_data_op", "PEAR_DATA_SLICE_BYTES"),
        "data.packed_ints_get" => ("pear_data_op", "PEAR_DATA_PACKED_INT"),
        "data.packed_nats_get" => ("pear_data_op", "PEAR_DATA_PACKED_NAT"),
        _ => return None,
    })
}

/// These operations still use ordinary dispatch, but construct both Result
/// arms from owned payloads. In particular, tree access copies the selected
/// member once inside the runtime, not a second time in the wrapper.
fn fresh_result(name: &str) -> bool {
    direct_primitive(name).is_some()
        || matches!(
            name,
            "pear.runtime.json.parse"
                | "pear.runtime.json.doc_paths"
                | "pear.runtime.json.doc_minify"
                | "pear.runtime.json.doc_select"
                | "pear.runtime.json.stringify"
                | "pear.runtime.json.from_float"
                | "pear.runtime.json.field"
                | "pear.runtime.json.item"
                | "pear.runtime.json.as_bool"
                | "pear.runtime.json.as_int"
                | "pear.runtime.json.as_float"
                | "pear.runtime.json.as_string"
                | "pear.runtime.json.as_list"
                | "pear.runtime.json.as_map"
                | "pear.runtime.convert.int_to_nat"
                | "pear.runtime.convert.nat_to_int"
                | "pear.runtime.convert.parse_int"
                | "pear.runtime.convert.parse_nat"
                | "pear.runtime.string.split"
                | "pear.runtime.string.repeated"
        )
}
#[derive(Clone)]
struct Local {
    value: Value,
    mutable_parameter: bool,
    readonly_parameter: bool,
}

#[derive(Clone, Default)]
struct Scope {
    frame: Slot,
    temporaries: Slot,
    provider: Option<Slot>,
    group: Option<Slot>,
}

struct Loop {
    depth: usize,
    next: usize,
    done: usize,
}

struct Emitter<'a, 'b> {
    catalog: &'a mut Catalog<'b>,
    definition: &'a Definition,
    graph: Graph,
    out: Slot,
    locals: BTreeMap<String, Local>,
    scopes: Vec<Scope>,
    all_scopes: Vec<Scope>,
    loops: Vec<Loop>,
    failing: bool,
    returns_result: bool,
    boundaries: &'a mut boundary::Descriptors,
    abi: Abi,
    boxed: BTreeSet<String>,
    compact_names: BTreeSet<String>,
    list_escapes: BTreeSet<String>,
    lazy: bool,
    resumable: bool,
}

impl Deref for Emitter<'_, '_> {
    type Target = Graph;
    fn deref(&self) -> &Graph {
        &self.graph
    }
}
impl DerefMut for Emitter<'_, '_> {
    fn deref_mut(&mut self) -> &mut Graph {
        &mut self.graph
    }
}

fn operator(name: &str) -> Result<i64> {
    [
        "+", "-", "*", "/", "%", "**", "==", "!=", "<", "<=", ">", ">=", "in", "and", "or",
        "implies",
    ]
    .iter()
    .position(|op| *op == name)
    .map(|i| i as i64)
    .ok_or_else(|| error(format!("unknown checked operator {name}")))
}
fn compares(operator: &str) -> bool {
    ["==", "!=", "<", "<=", ">", ">=", "in"].contains(&operator)
}

fn compact_patterns(arms: &[MatchArm]) -> bool {
    arms.iter().all(|arm| match &arm.pattern.kind {
        PatternKind::Wildcard => true,
        PatternKind::Variant { name, arguments } => {
            matches!(name.as_str(), "Ok" | "Err")
                && arguments.len() == 1
                && matches!(
                    arguments[0].kind,
                    PatternKind::Name(_) | PatternKind::Wildcard
                )
        }
        _ => false,
    })
}

fn compact_result_names(body: &Block) -> BTreeSet<String> {
    use super::analysis::{Node, walk_block};
    let mut uses = BTreeMap::<String, usize>::new();
    let mut matches = BTreeSet::new();
    let mut captures = BTreeSet::new();
    walk_block(body, false, &mut |node, _| {
        if let Node::Expression(expression) = node {
            match &expression.kind {
                ExprKind::Name(name) => *uses.entry(name.clone()).or_default() += 1,
                ExprKind::Match { value, arms } if compact_patterns(arms) => {
                    if let ExprKind::Name(name) = &value.kind {
                        matches.insert(name.clone());
                    }
                }
                ExprKind::Lambda { .. } => {
                    free_expr(expression, &BTreeSet::new(), &mut captures);
                }
                _ => {}
            }
        }
    });
    matches.retain(|name| uses.get(name) == Some(&1) && !captures.contains(name));
    matches
}

fn is_place(expression: &Expr) -> bool {
    matches!(
        expression.kind,
        ExprKind::Name(_) | ExprKind::Member { .. } | ExprKind::Index { .. }
    )
}

fn mode(catalog: &Catalog<'_>, definition: &Definition, index: usize) -> Ownership {
    catalog
        .checked
        .functions
        .get(&definition.name)
        .and_then(|signature| signature.parameters.get(index))
        .map_or(definition.parameters[index].mode, |parameter| {
            parameter.mode
        })
}

fn mode_code(mode: Ownership) -> char {
    match mode {
        Ownership::Ref => 'r',
        Ownership::Mut => 'm',
        Ownership::Take => 't',
    }
}

fn free_expr(expression: &Expr, bound: &BTreeSet<String>, free: &mut BTreeSet<String>) {
    match &expression.kind {
        ExprKind::Name(name) => {
            if !bound.contains(name) {
                free.insert(name.clone());
            }
        }
        ExprKind::Literal(_) | ExprKind::ViewBlock(_) => {}
        ExprKind::Tuple(items)
        | ExprKind::List(items)
        | ExprKind::Set(items)
        | ExprKind::CompareChain {
            operands: items, ..
        } => {
            for item in items {
                free_expr(item, bound, free);
            }
        }
        ExprKind::Map(items) => {
            for (key, value) in items {
                free_expr(key, bound, free);
                free_expr(value, bound, free);
            }
        }
        ExprKind::Unary { operand, .. }
        | ExprKind::Try(operand)
        | ExprKind::Async(operand)
        | ExprKind::Spawn(operand)
        | ExprKind::Await(operand)
        | ExprKind::Member { value: operand, .. } => free_expr(operand, bound, free),
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index {
            value: left,
            index: right,
        } => {
            free_expr(left, bound, free);
            free_expr(right, bound, free);
        }
        ExprKind::Call {
            callee, arguments, ..
        } => {
            free_expr(callee, bound, free);
            for argument in arguments {
                free_expr(&argument.value, bound, free);
            }
        }
        ExprKind::With { value, fields } => {
            free_expr(value, bound, free);
            for (_, value) in fields {
                free_expr(value, bound, free);
            }
        }
        ExprKind::Match { value, arms } => {
            free_expr(value, bound, free);
            for arm in arms {
                let mut bound = bound.clone();
                let mut names = vec![];
                pattern_names(&arm.pattern, &mut names);
                bound.extend(names);
                if let Some(guard) = &arm.guard {
                    free_expr(guard, &bound, free);
                }
                free_block(&arm.body, &mut bound, free);
            }
        }
        ExprKind::If {
            condition,
            then_block,
            else_block,
        } => {
            free_expr(condition, bound, free);
            free_block(then_block, &mut bound.clone(), free);
            if let Some(block) = else_block {
                free_block(block, &mut bound.clone(), free);
            }
        }
        ExprKind::Lambda {
            parameters, body, ..
        } => {
            let mut bound = bound.clone();
            bound.extend(parameters.iter().map(|parameter| parameter.name.clone()));
            free_block(body, &mut bound, free);
        }
    }
}

fn free_block(block: &Block, bound: &mut BTreeSet<String>, free: &mut BTreeSet<String>) {
    for statement in &block.statements {
        match &statement.kind {
            StmtKind::Expression(value) | StmtKind::Return(Some(value)) => {
                free_expr(value, bound, free)
            }
            _ => free_statement(statement, bound, free),
        }
    }
}
impl Storage {
    fn ty(&self) -> Ty {
        match self {
            Self::Boxed => Ty::Ptr,
            Self::Scalar => Ty::Scalar,
            Self::Record(layout) => Ty::Record(layout.fields.len()),
        }
    }
}

fn entry_params() -> Vec<Ty> {
    vec![Ty::Ptr, Ty::Size, Ty::Ptr]
}

pub(super) fn emit(
    catalog: &mut Catalog<'_>,
    definition: &Definition,
    lazy: bool,
) -> Result<Function> {
    let symbol = symbol(&definition.name);
    let mut descriptors = boundary::Descriptors::new(&definition.name);
    let direct = body(catalog, definition, lazy, false, &mut descriptors)?;
    let wrapper = wrapper(catalog, definition, &symbol, direct.span.clone())?;
    let modes = (0..definition.parameters.len())
        .map(|i| mode_code(mode(catalog, definition, i)))
        .collect();
    Ok(Function {
        name: definition.name.clone(),
        symbol,
        modes,
        infallible: catalog
            .signature(definition)
            .is_none_or(|s| s.fails.is_empty()),
        direct,
        wrapper,
        descriptors,
        resume: None,
    })
}

pub(super) fn resume(
    catalog: &mut Catalog<'_>,
    definition: &Definition,
    function: &mut Function,
) -> Result<Code> {
    body(catalog, definition, false, true, &mut function.descriptors)
}

fn argv(g: &mut Graph, n: usize) -> Vec<Slot> {
    let excess = g.binary(Bin::Lt, Size(n), Param(1));
    let valid = g.block();
    g.branch(excess, false, valid);
    g.fail("compiled function arity mismatch");
    g.start(valid);
    (0..n)
        .map(|i| {
            let slot = g.saved(Null);
            let supplied = g.binary(Bin::Lt, Size(i), Param(1));
            let done = g.block();
            g.branch(supplied, false, done);
            let arg = g.load(Ty::Ptr, Param(2), Size(i));
            g.set(slot, arg);
            g.join(done);
            slot
        })
        .collect()
}

fn wrapper(catalog: &Catalog<'_>, def: &Definition, symbol: &str, span: Span) -> Result<Code> {
    let mut g = Graph::new(entry_params(), Ty::Ptr, span);
    let abi = catalog.abi(def);
    let values = argv(&mut g, def.parameters.len());
    let mut args = vec![CTX];
    for (ty, &v) in abi.parameters.iter().zip(&values) {
        if *ty == Storage::Boxed {
            args.push(S(v));
            continue;
        }
        let missing = g.omitted(ty);
        let dst = g.saved(missing);
        let done = g.block();
        g.branch(S(v), false, done);
        let arg = match ty {
            Storage::Scalar => g.scalar_call("pear_ir_unbox", vec![CTX, S(v)]),
            Storage::Record(layout) => g.unbox_record(S(v), layout),
            _ => unreachable!(),
        };
        g.set(dst, arg);
        g.join(done);
        args.push(S(dst));
    }
    if abi.parameters.iter().any(|s| *s != Storage::Boxed) {
        let failed = g.int("pear_context_failed", vec![CTX]);
        let ok = g.block();
        g.branch(failed, false, ok);
        for (i, &v) in values.iter().enumerate() {
            if mode(catalog, def, i) == Ownership::Take {
                g.void("pear_drop", vec![CTX, S(v)]);
            }
        }
        g.jump(EXIT);
        g.start(ok);
    }
    let value = g.invoke(abi.result.ty(), &format!("{symbol}_d"), args);
    let result = match &abi.result {
        Storage::Boxed => value,
        Storage::Scalar => {
            g.guard();
            g.box_scalar(value)
        }
        Storage::Record(layout) => {
            g.guard();
            g.box_record(value, layout)
        }
    };
    g.end(Terminator::Return(result));
    g.start(EXIT);
    let unit = g.ptr("pear_unit", vec![]);
    g.end(Terminator::Return(unit));
    g.finish()
}

fn body(
    catalog: &mut Catalog<'_>,
    definition: &Definition,
    lazy: bool,
    resumable: bool,
    boundaries: &mut boundary::Descriptors,
) -> Result<Code> {
    let block = definition.block();
    let span = match &definition.body {
        Body::Function(f) | Body::Lambda(f, _) => f.span.clone(),
        Body::Refinement(expr) => expr.span.clone(),
        _ => block.map(|b| b.span.clone()).unwrap_or_default(),
    };
    let mut abi = catalog.abi(definition);
    let params = if resumable {
        abi.result = Storage::Boxed;
        abi.parameters.fill(Storage::Boxed);
        entry_params()
    } else {
        std::iter::once(Ty::Ptr)
            .chain(abi.parameters.iter().map(Storage::ty))
            .collect()
    };
    let mut graph = Graph::new(params, abi.result.ty(), span);
    let out = graph.saved(Zero(abi.result.ty()));
    let boxed = catalog.boxed_names(definition);
    let compact_names = block.map(compact_result_names).unwrap_or_default();
    let list_escapes = block
        .map(|b| records::list_escapes(catalog, b))
        .unwrap_or_default();
    let signature = catalog.signature(definition);
    let failing = signature.is_some_and(|s| !s.fails.is_empty());
    let returns_result = signature.is_some_and(|s| matches!(s.returns, Type::Result(..)));
    let mut e = Emitter {
        catalog,
        definition,
        graph,
        out,
        abi,
        boxed,
        compact_names,
        list_escapes,
        failing,
        returns_result,
        boundaries,
        resumable,
        lazy,
        locals: BTreeMap::new(),
        scopes: vec![],
        all_scopes: vec![],
        loops: vec![],
    };
    let n = definition.parameters.len();
    let args = if resumable {
        argv(&mut e, n)
    } else {
        (0..n).map(|i| e.saved(Param(i + 1))).collect()
    };
    e.enter(None, None);
    e.parameters(&args)?;
    e.declaration()?;
    if e.abi.result == Storage::Boxed {
        let unit = e.ptr("pear_unit", vec![]);
        e.output(unit, true);
    }
    e.join(EXIT);
    let mut scopes = std::mem::take(&mut e.all_scopes);
    // Early exits can leave a borrowed local in a block inside its task group.
    // Join all live groups before releasing any of those frames.
    for scope in scopes.iter().rev() {
        if let Some(group) = scope.group {
            e.join_group(group);
        }
    }
    for scope in scopes.iter_mut().rev() {
        scope.group = None;
        e.cleanup(scope, false);
    }
    e.all_scopes = scopes;
    if resumable {
        let failed = e.int("pear_context_failed", vec![CTX]);
        let done = e.block();
        e.branch(failed, false, done);
        e.void("pear_drop", vec![CTX, S(out)]);
        e.set(out, Null);
        e.join(done);
    } else if e.abi.result == Storage::Boxed {
        let done = e.unless(S(out));
        let unit = e.ptr("pear_unit", vec![]);
        e.set(out, unit);
        e.join(done);
    }
    e.end(Terminator::Return(S(out)));
    e.remove_unused_frames();
    e.graph.finish()
}

impl Emitter<'_, '_> {
    fn parameters(&mut self, args: &[Slot]) -> Result<()> {
        let frame = self.owner_frame();
        let takes: Vec<_> = args
            .iter()
            .enumerate()
            .filter(|(i, _)| mode(self.catalog, self.definition, *i) == Ownership::Take)
            .map(|(_, i)| *i)
            .collect();
        if !takes.is_empty() {
            let ready = self.block();
            self.branch(S(frame), true, ready);
            for i in &takes {
                self.void("pear_drop", vec![CTX, S(*i)]);
            }
            self.jump(EXIT);
            self.start(ready);
            for i in &takes {
                let missing = self.block();
                self.branch(S(*i), false, missing);
                self.ptr("pear_frame_track", vec![S(frame), S(*i)]);
                self.join(missing);
            }
            self.guard();
        }
        if self.resumable {
            let ready = self.int("pear_ready", vec![CTX]);
            self.branch(ready, false, EXIT);
        }
        for (i, p) in self.definition.parameters.iter().enumerate() {
            let local = args[i];
            let mode = mode(self.catalog, self.definition, i);
            let storage = self.abi.parameters[i].clone();
            let supplied = match &storage {
                Storage::Boxed => S(local),
                _ => {
                    let path: &[u32] = if storage == Storage::Scalar {
                        &[0]
                    } else {
                        &[0, 0, 0]
                    };
                    let tag = self.extract(Ty::Int, S(local), path);
                    self.binary(Bin::Ne, tag, Int(-2))
                }
            };
            let done = self.unless(supplied);
            if let Some(default) = &p.default {
                let arg = match &storage {
                    Storage::Scalar => self.scalar(default)?,
                    Storage::Record(layout) => self.record(default, layout)?,
                    Storage::Boxed => {
                        let value = self.expr(default)?;
                        let prototype = self.definition.module == "std.ui"
                            && mode == Ownership::Ref
                            && matches!(value.owner, Owner::Global(_));
                        if !prototype && matches!(value.owner, Owner::Borrow | Owner::Global(_)) {
                            self.owned_call("pear_clone", vec![CTX, value.code]).code
                        } else {
                            value.code
                        }
                    }
                };
                self.set(local, arg);
                self.jump(done);
            } else {
                self.fail("compiled function argument is missing");
            }
            self.start(done);
            let owner = match storage {
                Storage::Scalar => Owner::Scalar,
                Storage::Record(layout) => Owner::Record(layout),
                Storage::Boxed if mode == Ownership::Take => Owner::Frame(frame),
                Storage::Boxed => Owner::Borrow,
            };
            let mut value = Value {
                code: S(local),
                owner,
            };
            if self.boxed.contains(&p.name)
                && matches!(value.owner, Owner::Scalar | Owner::Record(_))
            {
                value = self.boxed_value(value);
            }
            self.locals.insert(
                p.name.clone(),
                Local {
                    value,
                    mutable_parameter: mode == Ownership::Mut,
                    readonly_parameter: mode == Ownership::Ref,
                },
            );
        }
        Ok(())
    }

    fn owner_frame(&self) -> Slot {
        self.scopes.last().unwrap().temporaries
    }
    fn owned(&mut self, raw: Arg) -> Value {
        let frame = self.owner_frame();
        let code = self.ptr("pear_frame_track", vec![S(frame), raw]);
        self.guard();
        Value {
            code,
            owner: Owner::Frame(frame),
        }
    }
    fn owned_call(&mut self, name: &str, args: Vec<Arg>) -> Value {
        let raw = self.ptr(name, args);
        self.owned(raw)
    }
    fn borrow(code: Arg) -> Value {
        Value {
            code,
            owner: Owner::Borrow,
        }
    }
    fn transfer(&mut self, value: &Value) -> Arg {
        let v = value.code.clone();
        match &value.owner {
            Owner::Frame(frame) => self.ptr("pear_frame_take", vec![S(*frame), v]),
            Owner::Borrow => self.ptr("pear_clone", vec![CTX, v]),
            Owner::Global(name) => self.ptr("pear_global_take", vec![CTX, Str(name.clone())]),
            Owner::Scalar => self.box_scalar(v),
            Owner::Record(layout) => self.box_record(v, layout),
            Owner::Records(..) | Owner::Compact(_) => unreachable!("nonescaping local"),
        }
    }
    fn boxed_value(&mut self, v: Value) -> Value {
        if matches!(v.owner, Owner::Scalar | Owner::Record(_)) {
            let raw = self.transfer(&v);
            self.owned(raw)
        } else {
            v
        }
    }
    fn return_owner(&mut self, v: &Value) -> Arg {
        if matches!(v.owner, Owner::Global(_)) {
            self.ptr("pear_clone", vec![CTX, v.code.clone()])
        } else {
            self.transfer(v)
        }
    }
    fn output(&mut self, v: Arg, wrap: bool) {
        let value = if wrap && self.failing {
            self.ptr("pear_result", vec![Int(1), v])
        } else {
            v
        };
        let out = self.out;
        self.set(out, value);
    }
    fn return_value(&mut self, value: Value, wrap: bool) {
        let v = self.return_owner(&value);
        self.output(v, wrap);
        self.leave(EXIT);
    }
    fn return_expression(&mut self, expression: &Expr) -> Result<()> {
        let value = match self.abi.result.clone() {
            Storage::Scalar => self.scalar(expression)?,
            Storage::Record(layout) => self.record(expression, &layout)?,
            Storage::Boxed => {
                let v = self.expr(expression)?;
                // `-> Result[T, E] fails F` returns the ordinary Result inside Ok.
                // For `-> T fails E`, a returned Result already carries the outcome.
                let wrap = self.returns_result
                    || !matches!(
                        self.catalog.checked.types.get(&expression.id),
                        Some(Type::Result(..))
                    );
                self.return_value(v, wrap);
                return Ok(());
            }
        };
        self.output(value, false);
        self.leave(EXIT);
        Ok(())
    }

    fn enter(&mut self, provider: Option<Slot>, group: Option<Slot>) {
        let frame = self.nullable();
        self.op(Op::Call {
            dst: Some(frame),
            name: "pear_frame_new".into(),
            args: vec![CTX],
        });
        let scope = Scope {
            frame,
            temporaries: frame,
            provider,
            group,
        };
        self.scopes.push(scope.clone());
        self.all_scopes.push(scope);
    }
    fn remove_unused_frames(&mut self) {
        let used: BTreeSet<_> = self
            .code
            .calls()
            .filter_map(|(name, args)| match (name, args.first()) {
                ("pear_frame_track" | "pear_frame_take", Some(S(i))) => Some(*i),
                _ => None,
            })
            .collect();
        let unused: BTreeSet<_> = self
            .all_scopes
            .iter()
            .map(|s| s.frame)
            .filter(|i| !used.contains(i))
            .collect();
        for b in &mut self.code.blocks {
            b.ops.retain(|op| match op {
                Op::Call { name, args, .. } if name == "pear_frame_free" => {
                    !matches!(args.first(),Some(S(i)) if unused.contains(i))
                }
                _ => op.dst().is_none_or(|i| !unused.contains(&i)),
            });
        }
    }
    fn join_group(&mut self, group: Slot) {
        let out = self.out;
        let end = self.block();
        self.branch(S(group), false, end);
        if self.failing || matches!(self.definition.body, Body::Script(..)) {
            let join = self.block();
            self.unless_error(S(out), join);
            self.void("pear_scope_fail", vec![CTX, S(group), S(out)]);
            self.set(out, Null);
            self.join(join);
        }
        let joined = self.ptr("pear_scope_leave", vec![CTX, S(group)]);
        self.set(group, Null);
        let success = self.block();
        self.unless_error(joined.clone(), success);
        self.void("pear_drop", vec![CTX, S(out)]);
        self.set(out, joined.clone());
        self.jump(end);
        self.start(success);
        self.void("pear_drop", vec![CTX, joined]);
        self.join(end);
    }
    fn cleanup(&mut self, scope: &Scope, check: bool) {
        let out = self.out;
        if let Some(group) = scope.group {
            self.join_group(group);
        }
        self.void("pear_frame_free", vec![S(scope.frame)]);
        self.set(scope.frame, Null);
        if let Some(provider) = scope.provider {
            let end = self.block();
            self.branch(S(provider), false, end);
            self.void("pear_end_provide", vec![CTX, S(provider)]);
            self.set(provider, Null);
            self.join(end);
        }
        if check {
            if scope.group.is_some() {
                self.branch(S(out), true, EXIT);
            }
            self.guard();
        }
    }
    fn unless_error(&mut self, value: Arg, skip: usize) {
        let tag = self.int("pear_tag", vec![value.clone()]);
        let result = self.binary(Bin::Eq, tag, Int(12));
        self.branch(result, false, skip);
        let ok = self.int("pear_result_is_ok", vec![CTX, value]);
        self.branch(ok, true, skip);
    }
}
fn free_statement(statement: &Stmt, bound: &mut BTreeSet<String>, free: &mut BTreeSet<String>) {
    match &statement.kind {
        StmtKind::Binding { pattern, value, .. } => {
            free_expr(value, bound, free);
            let mut names = vec![];
            pattern_names(pattern, &mut names);
            bound.extend(names);
        }
        StmtKind::ValuePrototype { name, value, .. } => {
            free_expr(value, bound, free);
            bound.insert(name.clone());
        }
        StmtKind::Assignment { target, value, .. } => {
            free_expr(target, bound, free);
            free_expr(value, bound, free);
        }
        StmtKind::If {
            condition,
            then_block,
            else_block,
        } => {
            free_expr(condition, bound, free);
            free_block(then_block, &mut bound.clone(), free);
            if let Some(block) = else_block {
                free_block(block, &mut bound.clone(), free);
            }
        }
        StmtKind::Repeat { count, body }
        | StmtKind::While {
            condition: count,
            body,
        } => {
            free_expr(count, bound, free);
            free_block(body, &mut bound.clone(), free);
        }
        StmtKind::For {
            pattern,
            iterable,
            body,
        } => {
            free_expr(iterable, bound, free);
            let mut bound = bound.clone();
            let mut names = vec![];
            pattern_names(pattern, &mut names);
            bound.extend(names);
            free_block(body, &mut bound, free);
        }
        StmtKind::Provide { provider, body, .. } => {
            free_expr(provider, bound, free);
            free_block(body, &mut bound.clone(), free);
        }
        StmtKind::Scope(body) => free_block(body, &mut bound.clone(), free),
        _ => {}
    }
}
