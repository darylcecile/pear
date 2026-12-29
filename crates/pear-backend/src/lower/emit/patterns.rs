use super::*;
impl Emitter<'_, '_> {
    fn compact_constructor<'e>(&self, expression: &'e Expr) -> Option<(bool, &'e Expr)> {
        let ExprKind::Call {
            callee, arguments, ..
        } = &expression.kind
        else {
            return None;
        };
        let name = self.call_name(callee)?;
        let [argument] = arguments.as_slice() else {
            return None;
        };
        if !matches!(name.as_str(), "Ok" | "Err")
            || argument.mode != Ownership::Ref
            || !self.catalog.scalar_expression(&argument.value)
        {
            return None;
        }
        Some((name == "Ok", &argument.value))
    }

    fn compact_pure_scalar(&self, expression: &Expr) -> bool {
        if !self.catalog.scalar_expression(expression) {
            return false;
        }
        match &expression.kind {
            ExprKind::Literal(_) | ExprKind::Name(_) => true,
            ExprKind::Unary { operator, operand } => {
                ["-", "not", "!"].contains(&operator.as_str()) && self.compact_pure_scalar(operand)
            }
            ExprKind::Binary { left, right, .. } => {
                self.compact_pure_scalar(left) && self.compact_pure_scalar(right)
            }
            _ => false,
        }
    }

    pub(super) fn compact_if(&mut self, expression: &Expr) -> Result<Option<Value>> {
        let ExprKind::If {
            condition,
            then_block,
            else_block: Some(other),
        } = &expression.kind
        else {
            return Ok(None);
        };
        let [
            Stmt {
                kind: StmtKind::Expression(yes),
                ..
            },
        ] = then_block.statements.as_slice()
        else {
            return Ok(None);
        };
        let [
            Stmt {
                kind: StmtKind::Expression(no),
                ..
            },
        ] = other.statements.as_slice()
        else {
            return Ok(None);
        };
        let Some((yes_tag, yes)) = self.compact_constructor(yes) else {
            return Ok(None);
        };
        let Some((no_tag, no)) = self.compact_constructor(no) else {
            return Ok(None);
        };
        if yes_tag == no_tag || !self.compact_pure_scalar(yes) || !self.compact_pure_scalar(no) {
            return Ok(None);
        }
        let flag = self.condition(condition)?;
        let tag = self.slot(Ty::Int);
        let payload = self.slot(Ty::Scalar);
        let other = self.block();
        let done = self.block();
        self.branch(flag, false, other);
        let v = self.scalar(yes)?;
        self.set(payload, v);
        self.set(tag, Int(i64::from(yes_tag)));
        self.jump(done);
        self.start(other);
        let v = self.scalar(no)?;
        self.set(payload, v);
        self.set(tag, Int(i64::from(no_tag)));
        self.join(done);
        Ok(Some(Value {
            code: S(payload),
            owner: Owner::Compact(S(tag)),
        }))
    }

    pub(super) fn copy_or_move(&mut self, v: &Value) -> Arg {
        if matches!(v.owner, Owner::Borrow) {
            return self.ptr("pear_clone", vec![CTX, v.code.clone()]);
        }
        let copy = self.int("pear_is_copyable", vec![v.code.clone()]);
        let result = self.slot(Ty::Ptr);
        let take = self.block();
        let done = self.block();
        self.branch(copy, false, take);
        let cloned = self.ptr("pear_clone", vec![CTX, v.code.clone()]);
        self.set(result, cloned);
        self.jump(done);
        self.start(take);
        let moved = self.transfer(v);
        self.set(result, moved);
        self.join(done);
        S(result)
    }
    pub(super) fn item(&mut self, value: Arg, index: usize, take: bool) -> Arg {
        let ptr = self.address(Arg::Scalar(3, index as u64));
        let entry = if take {
            "pear_ir_index_take_at"
        } else {
            "pear_ir_index_at"
        };
        self.ptr(entry, vec![CTX, value, ptr])
    }
    pub(super) fn branches(&mut self, expr: &Expr, tail: &Tail) -> Result<()> {
        match &expr.kind {
            ExprKind::If {
                condition,
                then_block,
                else_block,
            } => {
                let test = self.condition(condition)?;
                let other = self.block();
                let done = self.block();
                self.branch(test, false, other);
                self.run_block(then_block, None, None, tail)?;
                self.jump(done);
                self.start(other);
                if let Some(block) = else_block {
                    self.run_block(block, None, None, tail)?;
                } else if let Tail::Value { result, frame } = *tail {
                    let unit = self.ptr("pear_unit", vec![]);
                    let value = self.ptr("pear_frame_track", vec![S(frame), unit]);
                    self.set(result, value);
                }
                self.join(done);
                Ok(())
            }
            ExprKind::Match { value, arms } => self.match_arms(value, arms, tail),
            _ => Err(error("expected checked branch")),
        }
    }
    fn match_arms(&mut self, expr: &Expr, arms: &[MatchArm], tail: &Tail) -> Result<()> {
        let compact = compact_patterns(arms);
        let value = if compact
            && let Some(v) = self.local(expr)
            && matches!(v.owner, Owner::Compact(_))
        {
            v.clone()
        } else if compact && let Some((ok, arg)) = self.compact_constructor(expr) {
            let code = self.scalar(arg)?;
            Value {
                code,
                owner: Owner::Compact(Int(i64::from(ok))),
            }
        } else if self.catalog.scalar_expression(expr)
            && arms.iter().all(|a| {
                matches!(
                    a.pattern.kind,
                    PatternKind::Name(_) | PatternKind::Wildcard | PatternKind::Literal(_)
                )
            })
        {
            Value {
                code: self.scalar(expr)?,
                owner: Owner::Scalar,
            }
        } else {
            let mut value = self.expr(expr)?;
            // A non-linear match cannot take the scrutinee. Preserve its
            // owner on every path, including the path through a name pattern.
            let checked = self.catalog.checked;
            if checked
                .types
                .get(&expr.id)
                .is_some_and(|ty| !checked.linear_types.contains(ty))
            {
                value.owner = Owner::Borrow;
            }
            value
        };
        let done = self.block();
        for arm in arms {
            let locals = self.locals.clone();
            let next = self.block();
            let pattern = &arm.pattern;
            let mut scalar_name = None;
            match (&value.owner, &pattern.kind) {
                (Owner::Compact(tag), PatternKind::Variant { name, arguments }) => {
                    let ok = self.binary(Bin::Eq, tag.clone(), Int(i64::from(name == "Ok")));
                    self.branch(ok, false, next);
                    if let PatternKind::Name(name) = &arguments[0].kind {
                        scalar_name = Some(name);
                    }
                }
                (Owner::Scalar, PatternKind::Literal(lit)) => {
                    let expected = self.scalar_literal(lit, None);
                    let equal = self.scalar_operation("==", value.code.clone(), expected)?;
                    let test = self.truth(equal);
                    self.branch(test, false, next);
                }
                (Owner::Scalar, PatternKind::Name(name)) => scalar_name = Some(name),
                (Owner::Compact(_) | Owner::Scalar, _) => {}
                _ => self.pattern(pattern, value.code.clone(), next)?,
            }
            self.enter(None, None);
            if let Some(name) = scalar_name {
                self.bind_scalar(name, value.code.clone());
            }
            let reject = if let Some(guard) = &arm.guard {
                let test = self.condition(guard)?;
                let reject = self.block();
                self.branch(test, false, reject);
                Some(reject)
            } else {
                None
            };
            if !matches!(value.owner, Owner::Compact(_) | Owner::Scalar) {
                self.match_bind(pattern, &value)?;
            }
            self.run_block(&arm.body, None, None, tail)?;
            let scope = self.scopes.pop().unwrap();
            self.cleanup(&scope, true);
            self.jump(done);
            if let Some(reject) = reject {
                self.start(reject);
                self.cleanup(&scope, true);
                self.jump(next);
            }
            self.start(next);
            self.locals = locals;
        }
        self.fail("checked match did not select an arm");
        self.start(done);
        Ok(())
    }
    fn expect_tag(&mut self, value: Arg, tag: i64, next: usize) {
        let actual = self.int("pear_tag", vec![value]);
        let equal = self.binary(Bin::Eq, actual, Int(tag));
        self.branch(equal, false, next);
    }
    fn pattern(&mut self, pattern: &Pattern, value: Arg, next: usize) -> Result<()> {
        match &pattern.kind {
            PatternKind::Name(name) => self.bind_name(name, Self::borrow(value)),
            PatternKind::Wildcard => {}
            PatternKind::Literal(lit) => {
                let ok = if let Literal::String(text) = lit {
                    self.int(
                        "pear_is_text",
                        vec![value, Str(text.clone()), Size(text.len())],
                    )
                } else {
                    let scalar = self.scalar_literal(lit, None);
                    let ptr = self.address(scalar);
                    self.int("pear_ir_is_scalar", vec![value, ptr])
                };
                self.branch(ok, false, next);
            }
            PatternKind::Tuple(patterns) => {
                self.expect_tag(value.clone(), 7, next);
                let count = self.invoke(Ty::Size, "pear_length", vec![CTX, value.clone()]);
                let equal = self.binary(Bin::Eq, count, Size(patterns.len()));
                self.branch(equal, false, next);
                for (i, p) in patterns.iter().enumerate() {
                    let item = self.item(value.clone(), i, false);
                    self.pattern(p, item, next)?;
                }
            }
            PatternKind::Variant { name, arguments } => {
                let variant = name.rsplit('.').next().unwrap_or(name);
                if matches!(variant, "Ok" | "Err") {
                    self.expect_tag(value.clone(), 12, next);
                    let ok = self.int("pear_result_is_ok", vec![CTX, value.clone()]);
                    self.branch(ok, variant == "Err", next);
                    if let Some(p) = arguments.first() {
                        let payload = self.ptr("pear_result_value", vec![CTX, value]);
                        self.pattern(p, payload, next)?;
                    }
                } else {
                    self.expect_tag(value.clone(), 11, next);
                    let class = self
                        .catalog
                        .checked
                        .functions
                        .keys()
                        .find(|k| k.ends_with(&format!(".{variant}")))
                        .cloned()
                        .unwrap_or_else(|| name.clone());
                    let actual = self.ptr("pear_class_name", vec![CTX, value]);
                    let cmp = self.int("strcmp", vec![actual, Str(class)]);
                    self.branch(cmp, true, next);
                }
            }
        }
        Ok(())
    }
    fn match_bind(&mut self, pattern: &Pattern, value: &Value) -> Result<()> {
        match &pattern.kind {
            PatternKind::Name(_) => {
                let raw = self.copy_or_move(value);
                let value = self.owned(raw);
                self.bind(pattern, value, false)?;
            }
            PatternKind::Variant { name, arguments } if matches!(name.as_str(), "Ok" | "Err") => {
                if let Some(p) = arguments.first() {
                    let payload = self.payload(value.code.clone());
                    self.bind_payload(p, payload)?;
                }
            }
            PatternKind::Tuple(patterns) => {
                for (i, p) in patterns.iter().enumerate() {
                    let copy = self.int("pear_is_copyable", vec![value.code.clone()]);
                    let take = self.block();
                    let done = self.block();
                    let slot = self.slot(Ty::Ptr);
                    self.branch(copy, false, take);
                    let item = self.item(value.code.clone(), i, false);
                    let cloned = self.ptr("pear_clone", vec![CTX, item]);
                    self.set(slot, cloned);
                    self.jump(done);
                    self.start(take);
                    let item = self.item(value.code.clone(), i, true);
                    self.set(slot, item);
                    self.join(done);
                    let item = self.owned(S(slot));
                    self.bind_payload(p, item)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn bind_payload(&mut self, pattern: &Pattern, value: Value) -> Result<()> {
        if matches!(pattern.kind, PatternKind::Name(_)) {
            self.bind(pattern, value, false)
        } else {
            self.match_bind(pattern, &value)
        }
    }
}
