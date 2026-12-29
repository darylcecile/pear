use super::*;
impl Emitter<'_, '_> {
    fn field_position(&self, receiver: &Expr, name: &str) -> Option<usize> {
        let ty = self
            .catalog
            .base(self.catalog.checked.types.get(&receiver.id)?);
        let Type::Named(class, _) = ty else {
            return None;
        };
        self.catalog
            .definitions
            .get(class)?
            .fields
            .iter()
            .position(|field| field == name)
    }

    pub(super) fn scalar_literal(&self, literal: &Literal, ty: Option<&Type>) -> Arg {
        let ty = ty.map(|ty| self.catalog.base(ty));
        match literal {
            Literal::Unit | Literal::String(_) => Arg::Scalar(0, 0),
            Literal::Bool(v) => Arg::Scalar(1, *v as u64),
            Literal::Int(v) if *v >= 0 && ty == Some(&Type::Nat) => Arg::Scalar(3, *v as u64),
            Literal::Int(v) if ty == Some(&Type::Float) => Arg::Scalar(4, (*v as f64).to_bits()),
            Literal::Int(v) => Arg::Scalar(2, *v as u64),
            Literal::Nat(v) if ty == Some(&Type::Int) => Arg::Scalar(2, *v),
            Literal::Nat(v) if ty == Some(&Type::Float) => Arg::Scalar(4, (*v as f64).to_bits()),
            Literal::Nat(v) => Arg::Scalar(3, *v),
            Literal::Float(v) => Arg::Scalar(4, v.to_bits()),
        }
    }
    pub(super) fn tagged(&mut self, tag: i32, bits: Arg) -> Arg {
        let slot = self.saved(Arg::Scalar(tag, 0));
        self.insert(slot, bits, &[2]);
        S(slot)
    }
    pub(super) fn scalar_number(&mut self, expr: &Expr, signed: bool) -> Result<Arg> {
        let value = self.scalar(expr)?;
        let ptr = self.address(value);
        let entry = if signed {
            "pear_ir_scalar_to_int"
        } else {
            "pear_ir_scalar_to_nat"
        };
        let value = self.invoke(Ty::Wide, entry, vec![CTX, ptr]);
        self.guard();
        Ok(value)
    }
    pub(super) fn scalar_operation(&mut self, op: &str, left: Arg, right: Arg) -> Result<Arg> {
        let kind = operator(op)?;
        let left = self.saved(left);
        let right = self.saved(right);
        let dst = self.slot(Ty::Scalar);
        self.op(Op::Scalar {
            dst,
            kind,
            left: S(left),
            right: S(right),
        });
        let tag = self.extract(Ty::Int, S(dst), &[0]);
        let failed = self.binary(Bin::SignedLt, tag, Int(0));
        self.branch(failed, true, EXIT);
        Ok(S(dst))
    }
    pub(super) fn condition(&mut self, expr: &Expr) -> Result<Arg> {
        let test = if self.catalog.scalar_expression(expr) {
            let value = self.scalar(expr)?;
            self.truth(value)
        } else {
            let v = self.expr(expr)?;
            self.int("pear_as_bool", vec![CTX, v.code])
        };
        self.guard();
        Ok(test)
    }
    pub(super) fn truth(&mut self, value: Arg) -> Arg {
        let ptr = self.address(value);
        self.int("pear_ir_truth", vec![CTX, ptr])
    }
    pub(super) fn scalar(&mut self, expr: &Expr) -> Result<Arg> {
        if let Some(Value {
            owner: Owner::Scalar,
            code,
        }) = self.local(expr)
        {
            return Ok(code.clone());
        }
        if let Some(value) = self.record_field(expr)? {
            return Ok(value);
        }
        let computes = self.computes_scalar(expr);
        let result = match &expr.kind {
            ExprKind::Literal(lit) if !matches!(lit, Literal::String(_)) => {
                return Ok(self.scalar_literal(lit, self.catalog.checked.types.get(&expr.id)));
            }
            ExprKind::Unary { operator, operand } if computes => {
                let value = self.scalar(operand)?;
                if operator == "-" {
                    let ptr = self.address(value);
                    self.scalar_call("pear_ir_negate", vec![CTX, ptr])
                } else {
                    let test = self.truth(value);
                    let negated = self.binary(Bin::Eq, test, Int(0));
                    self.tagged(1, negated)
                }
            }
            ExprKind::Binary {
                left,
                operator,
                right,
            } if computes => return self.scalar_binary(left, operator, right),
            ExprKind::CompareChain {
                operands,
                operators,
            } => return self.chain(operands, operators, computes),
            ExprKind::Index { value, index }
                if self.catalog.scalar_expression(index)
                    && self
                        .catalog
                        .checked
                        .types
                        .get(&value.id)
                        .is_some_and(|ty| self.catalog.base(ty) == &Type::Bytes) =>
            {
                let v = self.expr(value)?;
                let index = self.scalar(index)?;
                let ptr = self.address(index);
                self.scalar_call("pear_ir_byte_at", vec![CTX, v.code, ptr])
            }
            ExprKind::Call {
                callee, arguments, ..
            } => {
                let ty = self.catalog.checked.types.get(&expr.id).cloned();
                match self.call(callee, arguments, Start::Sync, ty)? {
                    Called::Owned(v) => self.scalar_call("pear_ir_unbox_owned", vec![CTX, v]),
                    Called::Scalar(v) => return Ok(v),
                    _ => return Err(error("expected scalar call result")),
                }
            }
            ExprKind::Try(operand) => {
                let value = self.tried(operand)?;
                let payload = self.ptr("pear_result_value", vec![CTX, value]);
                self.scalar_call("pear_ir_unbox", vec![CTX, payload])
            }
            ExprKind::Await(operand) => {
                let task = self.expr(operand)?;
                let value = self.ptr("pear_await", vec![CTX, task.code]);
                self.invalidate_places();
                self.scalar_call("pear_ir_unbox_owned", vec![CTX, value])
            }
            ExprKind::If { .. } | ExprKind::Match { .. } if computes => {
                let result = self.saved(Arg::Scalar(0, 0));
                self.branches(expr, &Tail::Scalar(result))?;
                return Ok(S(result));
            }
            _ => {
                let value = self.expr(expr)?;
                self.scalar_call("pear_ir_unbox", vec![CTX, value.code])
            }
        };
        self.guard();
        Ok(result)
    }
    fn chain(&mut self, operands: &[Expr], ops: &[String], scalar: bool) -> Result<Arg> {
        let get = |this: &mut Self, expr: &Expr| {
            if scalar {
                this.scalar(expr)
            } else {
                Ok(this.expr(expr)?.code)
            }
        };
        let mut left = get(
            self,
            operands.first().ok_or_else(|| error("empty comparison"))?,
        )?;
        let result = self.saved(Arg::Scalar(1, 1));
        let end = self.block();
        for (operator, right) in ops.iter().zip(&operands[1..]) {
            let right = get(self, right)?;
            let test = if scalar {
                self.scalar_operation(operator, left, right.clone())?
            } else {
                let v = self.scalar_call(
                    "pear_ir_test",
                    vec![CTX, Int(super::operator(operator)?), left, right.clone()],
                );
                self.guard();
                v
            };
            self.set(result, test);
            let flag = self.extract(Ty::Wide, S(result), &[2]);
            self.branch(flag, false, end);
            left = right;
        }
        self.join(end);
        Ok(S(result))
    }
    fn scalar_binary(&mut self, left: &Expr, name: &str, right: &Expr) -> Result<Arg> {
        if matches!(name, "and" | "or" | "implies") {
            let test = self.condition(left)?;
            let flag = self.saved(Int(i64::from(name != "and")));
            let end = self.block();
            self.branch(test, name == "or", end);
            let value = self.condition(right)?;
            self.set(flag, value);
            self.join(end);
            return Ok(self.tagged(1, S(flag)));
        }
        if self.catalog.scalar_expression(left) && self.catalog.scalar_expression(right) {
            let left = self.scalar(left)?;
            let right = self.scalar(right)?;
            return self.scalar_operation(name, left, right);
        }
        if matches!(name, "==" | "!=") {
            for (literal, other) in [(right, left), (left, right)] {
                if let ExprKind::Literal(Literal::String(text)) = &literal.kind {
                    let value = self.expr(other)?;
                    let mut test = self.int(
                        "pear_is_text",
                        vec![value.code, Str(text.clone()), Size(text.len())],
                    );
                    if name == "!=" {
                        test = self.binary(Bin::Eq, test, Int(0));
                    }
                    return Ok(self.tagged(1, test));
                }
            }
        }
        let left = self.expr(left)?;
        let right = self.expr(right)?;
        let result = if compares(name) {
            self.scalar_call(
                "pear_ir_test",
                vec![CTX, Int(operator(name)?), left.code, right.code],
            )
        } else {
            let v = self.operate(name, left, right)?;
            self.scalar_call("pear_ir_unbox", vec![CTX, v.code])
        };
        self.guard();
        Ok(result)
    }
    pub(super) fn operate(&mut self, name: &str, left: Value, right: Value) -> Result<Value> {
        Ok(self.owned_call(
            "pear_operate",
            vec![CTX, Int(operator(name)?), left.code, right.code],
        ))
    }
    fn tried(&mut self, operand: &Expr) -> Result<Arg> {
        let v = self.expr(operand)?;
        let ok = self.int("pear_result_is_ok", vec![CTX, v.code.clone()]);
        let success = self.unless(ok);
        self.return_value(v.clone(), false);
        self.start(success);
        Ok(v.code)
    }
    pub(super) fn payload(&mut self, value: Arg) -> Value {
        let payload = self.ptr("pear_result_value", vec![CTX, value.clone()]);
        let copy = self.int("pear_is_copyable", vec![payload.clone()]);
        let slot = self.slot(Ty::Ptr);
        let take = self.block();
        let done = self.block();
        self.branch(copy, false, take);
        let cloned = self.ptr("pear_clone", vec![CTX, payload]);
        self.set(slot, cloned);
        self.jump(done);
        self.start(take);
        let moved = self.ptr("pear_result_take", vec![CTX, value]);
        self.set(slot, moved);
        self.join(done);
        self.owned(S(slot))
    }
    fn field(&mut self, v: Arg, pos: Option<usize>, field: &str) -> Value {
        let name = Str(field.into());
        let raw = match pos {
            Some(i) => self.project("pear_field_at", vec![CTX, v, Size(i), name]),
            None => self.project("pear_field", vec![CTX, v, name]),
        };
        Self::borrow(raw)
    }
    fn name(&mut self, expr: &Expr, name: &str) -> Result<Value> {
        let key = self
            .catalog
            .checked
            .symbols
            .get(&expr.id)
            .cloned()
            .ok_or_else(|| error(format!("checked name {name} has no canonical symbol")))?;
        if let Some(local) = self.locals.get(&key) {
            let value = local.value.clone();
            if matches!(value.owner, Owner::Records(..) | Owner::Compact(_)) {
                return Err(error(format!("nonescaping local {name} escaped")));
            }
            return Ok(self.boxed_value(value));
        }
        if let Some(field) = key.strip_prefix("self.") {
            let this = self
                .locals
                .get("self")
                .ok_or_else(|| error("field has no receiver"))?
                .value
                .code
                .clone();
            let pos = self.definition.fields.iter().position(|n| n == field);
            return Ok(self.field(this, pos, field));
        }
        if self.catalog.globals.contains(&key) {
            let code = self.project("pear_global", vec![CTX, Str(key.clone())]);
            return Ok(Value {
                code,
                owner: Owner::Global(key),
            });
        }
        if self.catalog.definitions.contains_key(&key)
            || self.catalog.checked.functions.contains_key(&key)
        {
            let key = self.callable(&key, None)?;
            return Ok(self.owned_call("pear_function", vec![CTX, Str(key), Size(0), Null]));
        }
        Err(error(format!("no checked storage for {name}")))
    }
    pub(super) fn refresh_values(&mut self, values: &[Value]) {
        for value in values {
            self.refresh(&value.code);
        }
    }
    pub(super) fn transfer_array(&mut self, values: &[Value]) -> Arg {
        self.refresh_values(values);
        let args = values.iter().map(|v| self.transfer(v)).collect::<Vec<_>>();
        self.array(&args)
    }
    pub(super) fn text(&mut self, text: &str) -> Value {
        self.owned_call("pear_string", vec![Str(text.into()), Size(text.len())])
    }
    pub(super) fn expr(&mut self, expr: &Expr) -> Result<Value> {
        self.op(Op::Location(expr.span.clone()));
        if let Some(field) = self.record_field(expr)? {
            let raw = self.box_scalar(field);
            return Ok(self.owned(raw));
        }
        if (self.record_index(expr) || matches!(expr.kind, ExprKind::With { .. }))
            && let Some(layout) = self.catalog.record_expression(expr)
        {
            let record = self.record(expr, &layout)?;
            let raw = self.box_record(record, &layout);
            return Ok(self.owned(raw));
        }
        if self.computes_scalar(expr) {
            let scalar = self.scalar(expr)?;
            let raw = self.box_scalar(scalar);
            return Ok(self.owned(raw));
        }
        Ok(match &expr.kind {
            ExprKind::ViewBlock(_) => {
                return Err(error("view block reached the backend before lowering"));
            }
            ExprKind::Name(name) => return self.name(expr, name),
            ExprKind::Literal(Literal::String(text)) => self.text(text),
            ExprKind::Literal(lit) => {
                let scalar = self.scalar_literal(lit, self.catalog.checked.types.get(&expr.id));
                let raw = self.box_scalar(scalar);
                self.owned(raw)
            }
            ExprKind::Tuple(items) | ExprKind::List(items) | ExprKind::Set(items) => {
                let tag = match expr.kind {
                    ExprKind::Tuple(_) => 7,
                    ExprKind::List(_) => 8,
                    _ => 10,
                };
                let values = items
                    .iter()
                    .map(|i| self.input(i))
                    .collect::<Result<Vec<_>>>()?;
                let array = self.transfer_array(&values);
                self.owned_call(
                    "pear_sequence_owned",
                    vec![CTX, Int(tag), Size(values.len()), array],
                )
            }
            ExprKind::Map(items) => {
                let (mut keys, mut values) = (vec![], vec![]);
                for (k, v) in items {
                    keys.push(self.input(k)?);
                    values.push(self.input(v)?);
                }
                // A failed value lookup must not strand already moved keys.
                self.refresh_values(&values);
                let keys = self.transfer_array(&keys);
                let values = self.transfer_array(&values);
                self.owned_call("pear_map_owned", vec![CTX, Size(items.len()), keys, values])
            }
            ExprKind::Unary { operator, operand } => {
                if operator == "take" {
                    return self.take(operand);
                }
                let v = self.expr(operand)?;
                if operator == "mut" || operator == "ref" {
                    v
                } else {
                    self.owned_call("pear_unary", vec![CTX, Str(operator.clone()), v.code])
                }
            }
            ExprKind::Binary {
                left,
                operator,
                right,
            } => {
                if matches!(operator.as_str(), "and" | "or" | "implies") {
                    let v = self.scalar_binary(left, operator, right)?;
                    let raw = self.box_scalar(v);
                    self.owned(raw)
                } else {
                    let left = self.expr(left)?;
                    let right = self.expr(right)?;
                    self.operate(operator, left, right)?
                }
            }
            ExprKind::CompareChain {
                operands,
                operators,
            } => {
                let v = self.chain(operands, operators, false)?;
                let raw = self.box_scalar(v);
                self.owned(raw)
            }
            ExprKind::Call {
                callee, arguments, ..
            } => {
                let ty = self.catalog.checked.types.get(&expr.id).cloned();
                let call = self.call(callee, arguments, Start::Sync, ty)?;
                self.called(call)
            }
            ExprKind::Member { value, name } => {
                if self.catalog.checked.symbols.get(&expr.id).is_some_and(|n| {
                    self.catalog.globals.contains(n)
                        || self.catalog.checked.functions.get(n).is_some_and(|f| {
                            f.parameters.first().is_none_or(|p| p.name != "self")
                                || !self.catalog.checked.types.contains_key(&value.id)
                        })
                }) {
                    return self.name(expr, name);
                }
                let pos = self.field_position(value, name);
                let v = self.expr(value)?;
                self.field(v.code, pos, name)
            }
            ExprKind::Index { value, index } => {
                let raw = self.index(value, index, false)?;
                Self::borrow(raw)
            }
            ExprKind::With { value, fields } => {
                let v = self.expr(value)?;
                let mut names = vec![];
                let mut values = vec![];
                for (name, expr) in fields {
                    names.push(name.clone());
                    values.push(self.expr(expr)?.code);
                }
                let names = self.names(&names);
                let arr = self.array(&values);
                self.owned_call(
                    "pear_with",
                    vec![CTX, v.code, Size(values.len()), names, arr],
                )
            }
            ExprKind::Try(operand) => {
                let v = self.tried(operand)?;
                if matches!(operand.kind, ExprKind::Call { .. })
                    && matches!(
                        self.catalog.checked.types.get(&expr.id),
                        Some(Type::Bytes | Type::String)
                    )
                {
                    self.owned_call("pear_result_take", vec![CTX, v])
                } else {
                    self.payload(v)
                }
            }
            ExprKind::Async(call) | ExprKind::Spawn(call) => {
                let ExprKind::Call {
                    callee, arguments, ..
                } = &call.kind
                else {
                    return Err(error("task requires a checked function call"));
                };
                let start = if matches!(expr.kind, ExprKind::Async(_)) {
                    Start::Async
                } else {
                    Start::Spawn
                };
                let ty = self.catalog.checked.types.get(&call.id).cloned();
                let called = self.call(callee, arguments, start, ty)?;
                self.called(called)
            }
            ExprKind::Await(task) => {
                let task = self.expr(task)?;
                let value = self.owned_call("pear_await", vec![CTX, task.code]);
                self.invalidate_places();
                value
            }
            ExprKind::If { .. } | ExprKind::Match { .. } => {
                let result = self.saved(Null);
                let frame = self.owner_frame();
                self.branches(expr, &Tail::Value { result, frame })?;
                Value {
                    code: S(result),
                    owner: Owner::Frame(frame),
                }
            }
            ExprKind::Lambda {
                parameters,
                body,
                return_type,
            } => self.lambda(expr, parameters, body, return_type)?,
        })
    }
    pub(super) fn input(&mut self, expr: &Expr) -> Result<Value> {
        if self.catalog.scalar_expression(expr) {
            let code = self.scalar(expr)?;
            return Ok(Value {
                code,
                owner: Owner::Scalar,
            });
        }
        let mut v = self.expr(expr)?;
        if is_place(expr) {
            v.owner = Owner::Borrow;
        }
        Ok(v)
    }
    fn index(&mut self, value: &Expr, index: &Expr, take: bool) -> Result<Arg> {
        let v = self.expr(value)?;
        let (name, key) = if self.catalog.scalar_expression(index) {
            let key = self.scalar(index)?;
            let name = if take {
                "pear_ir_index_take_at"
            } else {
                "pear_ir_index_at"
            };
            (name, self.address(key))
        } else {
            let key = self.expr(index)?;
            let name = if take {
                "pear_index_take"
            } else {
                "pear_index"
            };
            (name, key.code)
        };
        let args = vec![CTX, v.code, key];
        Ok(if take {
            self.ptr(name, args)
        } else {
            self.project(name, args)
        })
    }
    pub(super) fn take(&mut self, expr: &Expr) -> Result<Value> {
        let raw = match &expr.kind {
            ExprKind::Index { value, index } => self.index(value, index, true)?,
            ExprKind::Member { value, name } => {
                let v = self.expr(value)?;
                self.ptr("pear_field_take", vec![CTX, v.code, Str(name.clone())])
            }
            ExprKind::Name(_)
                if self
                    .catalog
                    .checked
                    .symbols
                    .get(&expr.id)
                    .is_some_and(|s| s.starts_with("self.")) =>
            {
                let this = self.locals["self"].value.code.clone();
                let field = Str(self.catalog.checked.symbols[&expr.id][5..].into());
                self.ptr("pear_field_take", vec![CTX, this, field])
            }
            _ => {
                let value = self.expr(expr)?;
                self.transfer(&value)
            }
        };
        self.invalidate_places();
        Ok(self.owned(raw))
    }
    fn computes_scalar(&self, expression: &Expr) -> bool {
        if !self.catalog.scalar_expression(expression) {
            return false;
        }
        match &expression.kind {
            ExprKind::Unary { operator, .. } => ["-", "not", "!"].contains(&operator.as_str()),
            ExprKind::Binary { .. } => true,
            ExprKind::CompareChain { operands, .. } => operands
                .iter()
                .all(|operand| self.catalog.scalar_expression(operand)),
            ExprKind::If {
                then_block,
                else_block,
                ..
            } => {
                self.catalog.scalar_block(then_block)
                    && else_block
                        .as_ref()
                        .is_none_or(|block| self.catalog.scalar_block(block))
            }
            ExprKind::Match { arms, .. } => {
                arms.iter().all(|arm| self.catalog.scalar_block(&arm.body))
            }
            _ => false,
        }
    }
}
