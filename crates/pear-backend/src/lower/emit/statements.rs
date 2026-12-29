use super::*;
impl Emitter<'_, '_> {
    /// The bounds of a loop over a direct `std.data.range` call, in the order
    /// begin, end. The loop counts instead of building the list.
    fn range_arguments<'e>(&self, iterable: &'e Expr) -> Option<[(usize, &'e Expr); 2]> {
        let ExprKind::Call {
            callee, arguments, ..
        } = &iterable.kind
        else {
            return None;
        };
        if self.call_name(callee).as_deref() != Some("std.data.range") || arguments.len() != 2 {
            return None;
        }
        let parameters = &self.catalog.definitions.get("std.data.range")?.parameters;
        let mut bounds = [None, None];
        let mut positional = 0;
        for (order, argument) in arguments.iter().enumerate() {
            let position = match &argument.label {
                Some(label) => parameters.iter().position(|p| &p.name == label)?,
                None => {
                    positional += 1;
                    positional - 1
                }
            };
            if argument.mode != Ownership::Ref || !self.catalog.scalar_expression(&argument.value) {
                return None;
            }
            *bounds.get_mut(position)? = Some((order, &argument.value));
        }
        Some([bounds[0]?, bounds[1]?])
    }

    /// True when nothing outside this function can change a loop's collection
    /// while the body runs: it is a temporary, an owned local, or the program
    /// has no global that a callee could change.
    fn private_iterable(&self, iterable: &Expr) -> bool {
        match self.catalog.iterable_root(iterable) {
            None => true,
            Some(root) => match self.locals.get(&root) {
                Some(local) => {
                    matches!(local.value.owner, Owner::Frame(_)) || !self.catalog.mutable_globals
                }
                None => !self.catalog.mutable_globals && self.catalog.globals.contains(&root),
            },
        }
    }

    pub(super) fn bind_name(&mut self, name: &str, value: Value) {
        self.locals.insert(
            name.into(),
            Local {
                value,
                mutable_parameter: false,
                readonly_parameter: false,
            },
        );
    }
    pub(super) fn bind_scalar(&mut self, name: &str, code: Arg) {
        let v = if self.boxed.contains(name) {
            let raw = self.box_scalar(code);
            self.owned(raw)
        } else {
            Value {
                code: S(self.saved(code)),
                owner: Owner::Scalar,
            }
        };
        self.bind_name(name, v)
    }
    fn bind_record(&mut self, name: &str, code: Arg, layout: Layout) {
        let v = if self.boxed.contains(name) {
            let raw = self.box_record(code, &layout);
            self.owned(raw)
        } else {
            Value {
                code: S(self.saved(code)),
                owner: Owner::Record(layout),
            }
        };
        self.bind_name(name, v)
    }
    pub(super) fn bind(&mut self, pattern: &Pattern, value: Value, global: bool) -> Result<()> {
        match &pattern.kind {
            PatternKind::Name(name) if global => {
                let key = Str(format!("{}.{}", self.definition.module, name));
                if matches!(value.owner, Owner::Borrow) {
                    self.void("pear_global_borrow", vec![CTX, key, value.code]);
                } else {
                    let v = self.transfer(&value);
                    self.void("pear_global_set", vec![CTX, key, v]);
                }
                self.guard();
            }
            PatternKind::Name(name) => {
                let code = S(self.saved(value.code));
                self.bind_name(
                    name,
                    Value {
                        code,
                        owner: value.owner,
                    },
                );
            }
            PatternKind::Tuple(patterns) => {
                for (i, p) in patterns.iter().enumerate() {
                    let item = self.unpack(&value, i);
                    self.bind(p, item, global)?;
                }
            }
            PatternKind::Wildcard => self.discard(value),
            _ => return Err(error("only names and tuples can bind outside match")),
        }
        Ok(())
    }
    fn unpack(&mut self, value: &Value, i: usize) -> Value {
        let take = !matches!(value.owner, Owner::Borrow);
        let raw = self.item(value.code.clone(), i, take);
        if take {
            self.owned(raw)
        } else {
            self.owned_call("pear_clone", vec![CTX, raw])
        }
    }
    fn struct_copy(&mut self, expr: &Expr) -> Result<Value> {
        let value = self.expr(expr)?;
        if self
            .catalog
            .checked
            .types
            .get(&expr.id)
            .is_some_and(|t| self.catalog.is_struct(t))
            && (is_place(expr)
                || matches!(&expr.kind,ExprKind::Unary{operator,..} if operator=="ref"||operator=="mut"))
        {
            return Ok(self.owned_call("pear_clone", vec![CTX, value.code]));
        }
        Ok(value)
    }
    // A scalar can refer to a mutable slot. Snapshot all items before a write or shadowing bind.
    fn tuple_scalars(&mut self, items: &[Expr]) -> Result<Vec<Arg>> {
        items
            .iter()
            .map(|item| {
                let code = self.scalar(item)?;
                Ok(S(self.saved(code)))
            })
            .collect()
    }
    fn binding(
        &mut self,
        pattern: &Pattern,
        source: &Expr,
        mutable: bool,
        global: bool,
    ) -> Result<()> {
        if !global
            && let PatternKind::Tuple(patterns) = &pattern.kind
            && patterns
                .iter()
                .all(|p| matches!(p.kind, PatternKind::Name(_)))
            && let Some(items) = self.catalog.scalar_tuple(source, patterns.len())
        {
            for (pattern, code) in patterns.iter().zip(self.tuple_scalars(items)?) {
                if let PatternKind::Name(name) = &pattern.kind {
                    self.bind_scalar(name, code);
                }
            }
            return Ok(());
        }
        if let PatternKind::Name(name) = &pattern.kind
            && !global
        {
            if !mutable
                && self.compact_names.contains(name)
                && let Some(value) = self.compact_if(source)?
            {
                self.bind_name(name, value);
                return Ok(());
            }
            if self.catalog.scalar_expression(source) {
                let value = self.scalar(source)?;
                self.bind_scalar(name, value);
                return Ok(());
            }
            if !self.boxed.contains(name) {
                if let Some(layout) = self.catalog.record_expression(source)
                    && (layout.is_struct || !is_place(source) || self.raw_record(source).is_some())
                {
                    let code = self.record(source, &layout)?;
                    self.bind_record(name, code, layout);
                    return Ok(());
                }
                if matches!(source.kind, ExprKind::List(_))
                    && !self.list_escapes.contains(name)
                    && let Some((code, layout, n)) = self.records(source)?
                {
                    self.bind_name(
                        name,
                        Value {
                            code,
                            owner: Owner::Records(layout, n),
                        },
                    );
                    return Ok(());
                }
            }
        }
        let mut value = self.struct_copy(source)?;
        let ty = self.catalog.checked.types.get(&source.id);
        if is_place(source) && !ty.is_some_and(|t| self.catalog.is_struct(t)) {
            if ty.is_some_and(|t| {
                self.catalog.is_scalar(t)
                    || matches!(self.catalog.base(t), Type::Unit | Type::Never)
            }) {
                value = self.owned_call("pear_clone", vec![CTX, value.code]);
            } else {
                value.owner = Owner::Borrow;
            }
        }
        self.bind(pattern, value, global)
    }
    fn scalar_target(&self, target: &Expr) -> Result<Option<Slot>> {
        if matches!(target.kind, ExprKind::Name(_))
            && let Some(name) = self.catalog.checked.symbols.get(&target.id)
            && self.locals.get(name).is_some_and(|v| v.readonly_parameter)
        {
            return Err(error(format!("cannot assign borrowed local {name}")));
        }
        Ok(match self.local(target) {
            Some(Value {
                code: S(dst),
                owner: Owner::Scalar,
            }) => Some(*dst),
            _ => None,
        })
    }
    fn assignment(&mut self, target: &Expr, value: &Expr, operator: &str) -> Result<()> {
        if let Some((targets, items)) = self
            .catalog
            .scalar_tuple_assignment(target, value, operator)
        {
            for (target, code) in targets.iter().zip(self.tuple_scalars(items)?) {
                if let Some(dst) = self.scalar_target(target)? {
                    self.set(dst, code);
                } else {
                    self.assign(
                        target,
                        Value {
                            code,
                            owner: Owner::Scalar,
                        },
                    )?;
                }
            }
            return Ok(());
        }
        let raw = self.scalar_target(target)?;
        if let Some((S(dst), layout)) = self.raw_record(target) {
            let replacement = self.record(value, &layout)?;
            self.set(dst, replacement);
            return Ok(());
        }
        let compound = operator != "=";
        let op = operator.trim_end_matches('=');
        let value = if raw.is_some()
            || (compound
                && self.catalog.scalar_expression(target)
                && self.catalog.scalar_expression(value))
        {
            let result = if compound {
                let left = self.scalar(target)?;
                let right = self.scalar(value)?;
                self.scalar_operation(op, left, right)?
            } else {
                self.scalar(value)?
            };
            if let Some(dst) = raw {
                self.set(dst, result);
                return Ok(());
            }
            Value {
                code: result,
                owner: Owner::Scalar,
            }
        } else if compound {
            let left = self.expr(target)?;
            let right = self.expr(value)?;
            self.operate(op, left, right)?
        } else {
            self.input(value)?
        };
        self.assign(target, value)
    }
    fn assign(&mut self, target: &Expr, value: Value) -> Result<()> {
        match &target.kind {
            ExprKind::Name(name) => {
                let key = self
                    .catalog
                    .checked
                    .symbols
                    .get(&target.id)
                    .cloned()
                    .ok_or_else(|| error(format!("assignment to unknown name {name}")))?;
                let moved = self.transfer(&value);
                if let Some(local) = self.locals.get(&key).cloned() {
                    if local.mutable_parameter {
                        self.void("pear_assign_owned", vec![CTX, local.value.code, moved]);
                    } else if let (Owner::Frame(frame), S(dst)) =
                        (local.value.owner, local.value.code)
                    {
                        let old = self.ptr("pear_frame_take", vec![S(frame), S(dst)]);
                        self.void("pear_drop", vec![CTX, old]);
                        let v = self.ptr("pear_frame_track", vec![S(frame), moved]);
                        self.set(dst, v);
                    } else {
                        return Err(error(format!("cannot assign borrowed local {name}")));
                    }
                } else if let Some(field) = key.strip_prefix("self.") {
                    let this = self.locals["self"].value.code.clone();
                    self.void(
                        "pear_set_field_owned",
                        vec![CTX, this, Str(field.into()), moved],
                    );
                } else {
                    let dst = self.ptr("pear_global", vec![CTX, Str(key)]);
                    self.void("pear_assign_owned", vec![CTX, dst, moved]);
                }
            }
            ExprKind::Tuple(targets) => {
                let items = (0..targets.len())
                    .map(|i| self.unpack(&value, i))
                    .collect::<Vec<_>>();
                for (target, item) in targets.iter().zip(items) {
                    self.assign(target, item)?;
                }
            }
            ExprKind::Member {
                value: receiver,
                name,
            } => {
                let receiver = self.expr(receiver)?;
                let moved = self.transfer(&value);
                self.void(
                    "pear_set_field_owned",
                    vec![CTX, receiver.code, Str(name.clone()), moved],
                );
            }
            ExprKind::Index {
                value: receiver,
                index,
            } => {
                let receiver = self.expr(receiver)?;
                let (name, index) = if self.catalog.scalar_expression(index) {
                    let key = self.scalar(index)?;
                    ("pear_ir_set_index_at", self.address(key))
                } else {
                    ("pear_set_index_owned", self.expr(index)?.code)
                };
                self.refresh(&receiver.code);
                let moved = self.transfer(&value);
                self.void(name, vec![CTX, receiver.code, index, moved]);
            }
            _ => return Err(error("invalid checked assignment target")),
        }
        self.invalidate_places();
        self.guard();
        Ok(())
    }
    fn discard(&mut self, v: Value) {
        if matches!(v.owner, Owner::Frame(_)) {
            let raw = self.transfer(&v);
            self.void("pear_drop", vec![CTX, raw]);
            self.guard();
        }
    }
    pub(super) fn run_block(
        &mut self,
        block: &Block,
        provider: Option<Slot>,
        group: Option<Slot>,
        tail: &Tail,
    ) -> Result<()> {
        let locals = self.locals.clone();
        self.enter(provider, group);
        let mut finished = false;
        for (i, stmt) in block.statements.iter().enumerate() {
            if i + 1 == block.statements.len()
                && let StmtKind::Expression(expr) = &stmt.kind
            {
                finished = true;
                match tail {
                    Tail::Value { result, frame } => {
                        let value = self.struct_copy(expr)?;
                        let moved = self.return_owner(&value);
                        let v = self.ptr("pear_frame_track", vec![S(*frame), moved]);
                        self.set(*result, v);
                    }
                    Tail::Scalar(result) => {
                        let v = self.scalar(expr)?;
                        self.set(*result, v);
                    }
                    Tail::Record(result, layout) => {
                        let v = self.record(expr, layout)?;
                        self.set(*result, v);
                    }
                    Tail::Discard => self.statement(stmt, false)?,
                }
            } else {
                self.statement(stmt, false)?;
            }
        }
        if !finished && let Tail::Value { result, frame } = *tail {
            let unit = self.ptr("pear_unit", vec![]);
            let value = self.ptr("pear_frame_track", vec![S(frame), unit]);
            self.set(result, value);
        }
        let scope = self.scopes.pop().unwrap();
        self.cleanup(&scope, true);
        self.locals = locals;
        Ok(())
    }
    fn effect_block(
        &mut self,
        body: &Block,
        provider: Option<Slot>,
        group: Option<Slot>,
    ) -> Result<()> {
        if self.catalog.scalar_block(body)
            || matches!(
                body.statements.last().map(|s| &s.kind),
                Some(StmtKind::Expression(Expr {
                    kind: ExprKind::Async(_) | ExprKind::Spawn(_),
                    ..
                }))
            )
        {
            return self.run_block(body, provider, group, &Tail::Discard);
        }
        let frame = self.owner_frame();
        let result = self.saved(Null);
        self.run_block(body, provider, group, &Tail::Value { frame, result })?;
        self.discard(Value {
            code: S(result),
            owner: Owner::Frame(frame),
        });
        Ok(())
    }
    pub(super) fn statements(&mut self, block: &Block, implicit: bool, global: bool) -> Result<()> {
        for (i, stmt) in block.statements.iter().enumerate() {
            if implicit
                && i + 1 == block.statements.len()
                && let StmtKind::Expression(expr) = &stmt.kind
            {
                self.return_expression(expr)?;
            } else {
                self.statement(stmt, global)?;
            }
        }
        Ok(())
    }
    fn statement(&mut self, stmt: &Stmt, global: bool) -> Result<()> {
        self.op(Op::Location(stmt.span.clone()));
        match &stmt.kind {
            StmtKind::View(_) | StmtKind::Widget { .. } | StmtKind::ViewFor { .. } => {
                return Err(error("view statement reached the backend before lowering"));
            }
            StmtKind::Expression(expr) => {
                if let Some(layout) = self.catalog.record_expression(expr) {
                    self.record(expr, &layout)?;
                } else if is_place(expr) {
                    self.expr(expr)?;
                } else if self.catalog.scalar_expression(expr) {
                    self.scalar(expr)?;
                } else {
                    let value = self.expr(expr)?;
                    self.discard(value);
                }
            }
            StmtKind::Binding {
                pattern,
                value,
                mutable,
                ..
            } => self.binding(pattern, value, *mutable, global)?,
            StmtKind::ValuePrototype { name, value, .. } => {
                let value = self.struct_copy(value)?;
                self.void("pear_freeze", vec![value.code.clone()]);
                self.bind(
                    &Pattern {
                        kind: PatternKind::Name(name.clone()),
                        span: stmt.span.clone(),
                    },
                    value,
                    global,
                )?;
            }
            StmtKind::Assignment {
                target,
                value,
                operator,
            } => self.assignment(target, value, operator)?,
            StmtKind::Return(value) => {
                if matches!(self.definition.body, Body::Constructor(_)) {
                    self.return_value(self.locals["self"].value.clone(), true);
                } else if let Some(value) = value {
                    self.return_expression(value)?;
                } else if self.abi.result == Storage::Scalar {
                    self.output(Arg::Scalar(0, 0), false);
                    self.leave(EXIT);
                } else {
                    let unit = self.ptr("pear_unit", vec![]);
                    self.output(unit, true);
                    self.leave(EXIT);
                }
            }
            StmtKind::If {
                condition,
                then_block,
                else_block,
            } => {
                let condition = self.condition(condition)?;
                let other = self.block();
                let done = self.block();
                self.branch(condition, false, other);
                self.effect_block(then_block, None, None)?;
                self.jump(done);
                self.start(other);
                if let Some(block) = else_block {
                    self.effect_block(block, None, None)?;
                }
                self.join(done);
            }
            StmtKind::Repeat { count, body } => {
                let limit = self.scalar_number(count, false)?;
                self.counted(body, Wide(0), Step::Repeat(limit))?;
            }
            StmtKind::While { condition, body } => {
                let next = self.block();
                let done = self.block();
                self.loops.push(Loop {
                    depth: self.scopes.len(),
                    next,
                    done,
                });
                self.join(next);
                self.loop_guard();
                self.enter(None, None);
                let test = self.condition(condition)?;
                let scope = self.scopes.pop().unwrap();
                self.cleanup(&scope, true);
                self.branch(test, false, done);
                self.effect_block(body, None, None)?;
                self.jump(next);
                self.start(done);
                self.loops.pop();
            }
            StmtKind::For {
                pattern,
                iterable,
                body,
            } => self.for_loop(pattern, iterable, body)?,
            StmtKind::Break | StmtKind::Continue => {
                let current = self
                    .loops
                    .last()
                    .ok_or_else(|| error("loop control outside a loop"))?;
                let target = if matches!(stmt.kind, StmtKind::Break) {
                    current.done
                } else {
                    current.next
                };
                for scope in self.scopes[current.depth..].to_vec().iter().rev() {
                    self.cleanup(scope, true);
                }
                self.leave(target);
            }
            StmtKind::Provide { provider, body, .. } => {
                let provider = self.expr(provider)?;
                let effect = self
                    .catalog
                    .checked
                    .symbols
                    .get(&stmt.id)
                    .cloned()
                    .ok_or_else(|| {
                        error("checked provide statement has no canonical effect symbol")
                    })?;
                let slot = self.nullable();
                self.op(Op::Call {
                    dst: Some(slot),
                    name: "pear_provide".into(),
                    args: vec![CTX, Str(effect), provider.code],
                });
                self.guard();
                self.effect_block(body, Some(slot), None)?;
            }
            StmtKind::Scope(body) => {
                let group = self.nullable();
                self.op(Op::Call {
                    dst: Some(group),
                    name: "pear_scope_enter".into(),
                    args: vec![CTX],
                });
                self.guard();
                self.effect_block(body, None, Some(group))?;
            }
            StmtKind::Import(_)
            | StmtKind::Function(_)
            | StmtKind::Type(_)
            | StmtKind::Class(_)
            | StmtKind::TypePrototype { .. }
            | StmtKind::Effect(_)
            | StmtKind::State(_)
            | StmtKind::Model(_) => {}
        }
        Ok(())
    }
    fn loop_guard(&mut self) {
        let cancelled = self.int("pear_cancelled", vec![CTX]);
        let ok = self.block();
        self.branch(cancelled, false, ok);
        self.fail("task cancelled");
        self.start(ok);
    }
    fn for_loop(&mut self, pattern: &Pattern, iterable: &Expr, body: &Block) -> Result<()> {
        if let Some(bounds) = self.range_arguments(iterable) {
            let mut values = [Wide(0), Wide(0)];
            for order in 0..2 {
                for (i, (pos, expr)) in bounds.iter().enumerate() {
                    if *pos == order {
                        values[i] = self.scalar_number(expr, true)?;
                    }
                }
            }
            let ready = self.int("pear_ready", vec![CTX]);
            self.branch(ready, false, EXIT);
            let [begin, end] = values;
            return self.counted(body, begin, Step::Range(pattern, end));
        }
        if let Some((items, layout, n)) = self.records(iterable)? {
            return self.counted(body, Size(0), Step::Records(pattern, items, layout, n));
        }
        let stable =
            self.private_iterable(iterable) && self.catalog.reads_only(iterable, None, body);
        let share = stable
            && self.catalog.reads_only(iterable, Some(pattern), body)
            && !matches!(pattern.kind, PatternKind::Tuple(_));
        let ty = self
            .catalog
            .checked
            .types
            .get(&iterable.id)
            .map(|t| self.catalog.base(t).clone());
        let value = self.expr(iterable)?.code;
        let kind = match ty {
            Some(Type::Bytes) => Kind::Bytes,
            Some(Type::String) if stable => Kind::Text,
            Some(Type::Named(name, args)) if name == "Map" && args.len() == 2 => Kind::Map,
            Some(Type::Named(name, args))
                if matches!(name.as_str(), "List" | "Set") && args.len() == 1 =>
            {
                if self.catalog.is_scalar(&args[0]) {
                    Kind::Scalar
                } else if share && self.catalog.copyable(&args[0]) {
                    Kind::Shared
                } else {
                    Kind::Clone
                }
            }
            _ => Kind::Index,
        };
        self.counted(body, Size(0), Step::Collection(pattern, value, kind))
    }
    fn counted(&mut self, body: &Block, begin: Arg, step: Step<'_>) -> Result<()> {
        let index = self.saved(begin);
        let start = self.block();
        let done = self.block();
        let next = self.block();
        self.loops.push(Loop {
            depth: self.scopes.len(),
            next,
            done,
        });
        self.join(start);
        self.invalidate_places();
        let limit = match &step {
            Step::Repeat(n) | Step::Range(_, n) => n.clone(),
            Step::Records(_, _, _, n) => Size(*n),
            Step::Collection(_, value, kind) => {
                let entry = if matches!(kind, Kind::Text) {
                    "pear_text_size"
                } else {
                    "pear_length"
                };
                let n = self.invoke(Ty::Size, entry, vec![CTX, value.clone()]);
                self.guard();
                n
            }
        };
        let compare = if matches!(step, Step::Range(..)) {
            Bin::SignedLt
        } else {
            Bin::Lt
        };
        let test = self.binary(compare, S(index), limit);
        self.branch(test, false, done);
        self.loop_guard();
        let locals = self.locals.clone();
        self.enter(None, None);
        let increment = !matches!(step, Step::Collection(_, _, Kind::Text));
        match step {
            Step::Repeat(_) => {}
            Step::Range(p, _) => {
                let v = self.tagged(2, S(index));
                if let PatternKind::Name(name) = &p.kind {
                    self.bind_scalar(name, v);
                }
            }
            Step::Records(p, items, layout, _) => {
                if let PatternKind::Name(name) = &p.kind {
                    let record = self.load(Ty::Record(layout.fields.len()), items, S(index));
                    self.bind_record(name, record, layout);
                }
            }
            Step::Collection(p, source, kind) => self.iteration(p, source, index, kind)?,
        }
        self.statements(body, false, false)?;
        let scope = self.scopes.pop().unwrap();
        self.cleanup(&scope, true);
        self.locals = locals;
        self.join(next);
        if increment {
            let one = if self.code.slots[index] == Ty::Wide {
                Wide(1)
            } else {
                Size(1)
            };
            let added = self.binary(Bin::Add, S(index), one);
            self.set(index, added);
        }
        self.jump(start);
        self.start(done);
        self.loops.pop();
        Ok(())
    }
    fn iteration(&mut self, p: &Pattern, source: Arg, index: Slot, kind: Kind) -> Result<()> {
        let v = match kind {
            Kind::Text => self.owned_call("pear_character", vec![CTX, source, Addr(index)]),
            Kind::Bytes | Kind::Scalar => {
                let scalar = if matches!(kind, Kind::Bytes) {
                    self.scalar_call("pear_ir_byte", vec![CTX, source, S(index)])
                } else {
                    let item = self.ptr("pear_item", vec![CTX, source, S(index)]);
                    self.scalar_call("pear_ir_unbox", vec![CTX, item])
                };
                self.guard();
                if let PatternKind::Name(name) = &p.kind {
                    self.bind_scalar(name, scalar);
                }
                return Ok(());
            }
            Kind::Shared | Kind::Clone => {
                let item = self.ptr("pear_item", vec![CTX, source, S(index)]);
                if matches!(kind, Kind::Shared) {
                    let v = self.owned_call("pear_share", vec![CTX, item]);
                    Self::borrow(v.code)
                } else {
                    self.owned_call("pear_clone", vec![CTX, item])
                }
            }
            Kind::Map => {
                let key = self.ptr("pear_item_key", vec![CTX, source.clone(), S(index)]);
                let item = self.ptr("pear_item", vec![CTX, source, S(index)]);
                let key = self.owned_call("pear_clone", vec![CTX, key]);
                let item = self.owned_call("pear_clone", vec![CTX, item]);
                if let PatternKind::Tuple(patterns) = &p.kind
                    && patterns.len() == 2
                {
                    self.bind(&patterns[0], key, false)?;
                    return self.bind(&patterns[1], item, false);
                }
                let array = self.transfer_array(&[key, item]);
                self.owned_call("pear_sequence_owned", vec![CTX, Int(7), Size(2), array])
            }
            Kind::Index => {
                let key = self.tagged(3, S(index));
                let ptr = self.address(key);
                let item = self.ptr("pear_ir_index_at", vec![CTX, source, ptr]);
                self.owned_call("pear_clone", vec![CTX, item])
            }
        };
        self.bind(p, v, false)
    }
}

enum Kind {
    Bytes,
    Text,
    Map,
    Scalar,
    Shared,
    Clone,
    Index,
}
enum Step<'a> {
    Repeat(Arg),
    Range(&'a Pattern, Arg),
    Records(&'a Pattern, Arg, Layout, usize),
    Collection(&'a Pattern, Arg, Kind),
}
