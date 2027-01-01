use super::*;
impl Emitter<'_, '_> {
    pub(super) fn call_name(&self, callee: &Expr) -> Option<String> {
        if let Some(name) = self.catalog.checked.symbols.get(&callee.id) {
            if self.locals.contains_key(name) {
                return None;
            }
            if self.catalog.definitions.contains_key(name)
                || self.catalog.checked.functions.contains_key(name)
            {
                return Some(name.clone());
            }
        }
        None
    }

    pub(super) fn forward_result(&mut self, block: &Block) -> Result<bool> {
        let [statement] = block.statements.as_slice() else {
            return Ok(false);
        };
        let StmtKind::Expression(Expr {
            kind: ExprKind::Try(operand),
            ..
        }) = &statement.kind
        else {
            return Ok(false);
        };
        let ExprKind::Call {
            callee, arguments, ..
        } = &operand.kind
        else {
            return Ok(false);
        };
        let Some(name) = self.call_name(callee) else {
            return Ok(false);
        };
        if !fresh_result(&name) || self.catalog.definitions.contains_key(&name) {
            return Ok(false);
        }
        let checked = self.catalog.checked;
        let Some(wrapper) = checked.functions.get(&self.definition.name) else {
            return Ok(false);
        };
        let primitive = &checked.functions[&name];
        if wrapper.returns != primitive.returns
            || wrapper.fails != primitive.fails
            || wrapper.fails.len() != 1
            || !wrapper.uses.is_empty()
            || !primitive.uses.is_empty()
            || wrapper.type_parameters != primitive.type_parameters
            || wrapper.parameters.len() != primitive.parameters.len()
            || !wrapper
                .parameters
                .iter()
                .zip(&primitive.parameters)
                .all(|(w, p)| w.mode == Ownership::Ref && p.mode == Ownership::Ref && w.ty == p.ty)
            || arguments.len() != self.definition.parameters.len()
            || !arguments
                .iter()
                .zip(&self.definition.parameters)
                .all(|(arg, param)| {
                    param.mode == Ownership::Ref
                        && param.default.is_none()
                        && arg.mode == Ownership::Ref
                        && arg.label.is_none()
                        && matches!(&arg.value.kind, ExprKind::Name(n) if n == &param.name)
                })
        {
            return Ok(false);
        }
        self.guard();
        let ty = checked.types.get(&operand.id).cloned();
        let Called::Owned(value) = self.call(callee, arguments, Start::Sync, ty)? else {
            return Err(error("expected owned primitive Result"));
        };
        let present = self.unless(value.clone());
        self.void("pear_fail", vec![CTX, Str("missing owned value".into())]);
        self.join(present);
        self.output(value, false);
        self.leave(EXIT);
        Ok(true)
    }

    pub(super) fn called(&mut self, call: Called) -> Value {
        let value = match call {
            Called::Owned(v) => v,
            Called::Scalar(v) => self.box_scalar(v),
            Called::Record(v, l) => self.box_record(v, &l),
        };
        self.owned(value)
    }
    fn invoke_callback(&mut self, callback: Arg, count: Arg, argv: Arg, fallible: bool) -> Called {
        // A function with no errors can satisfy a fallible callback type.
        // Its own result (including an Err used as data) is a success.
        let widen =
            fallible.then(|| self.int("pear_function_infallible", vec![CTX, callback.clone()]));
        let value = self.ptr("pear_invoke", vec![CTX, callback, count, argv]);
        let Some(widen) = widen else {
            return Called::Owned(value);
        };
        let raw = self.saved(value);
        let done = self.block();
        self.branch(S(raw), false, done);
        self.branch(widen, false, done);
        let ok = self.ptr("pear_result", vec![Int(1), S(raw)]);
        self.set(raw, ok);
        self.join(done);
        Called::Owned(S(raw))
    }
    pub(super) fn callable(&mut self, name: &str, output: Option<Type>) -> Result<String> {
        if self.catalog.definitions.contains_key(name) {
            return Ok(name.into());
        }
        let signature = self.catalog.checked.functions.get(name);
        let mut params = signature
            .map(|f| {
                f.parameters
                    .iter()
                    .map(|p| parameter(&p.name, p.mode))
                    .collect()
            })
            .unwrap_or_default();
        let (key, body) = if self.catalog.effect_operation(name).is_some() {
            let signature = signature.ok_or_else(|| error("missing effect operation signature"))?;
            let result = output.unwrap_or_else(|| {
                if signature.fails.is_empty() {
                    return signature.returns.clone();
                }
                let err = if signature.fails.len() == 1 {
                    signature.fails[0].clone()
                } else {
                    Type::Named(
                        pear_core::types::ERROR_UNION_NAME.into(),
                        signature.fails.clone(),
                    )
                };
                Type::Result(Box::new(signature.returns.clone()), Box::new(err))
            });
            let key = if signature.type_parameters.is_empty() {
                format!("$effect-value:{name}")
            } else {
                format!("$effect-value:{name}:{result}")
            };
            (key, Body::Effect(name.into(), result))
        } else if matches!(name, "Ok" | "Err") {
            params = vec![parameter("payload", Ownership::Take)];
            (format!("$constructor:{name}"), Body::Result(name == "Ok"))
        } else {
            let target = pear_runtime::primitive_target(name).unwrap_or(name);
            (name.to_owned(), Body::Primitive(target.into()))
        };
        self.catalog
            .insert(&self.definition.module, key.clone(), vec![], body, params);
        Ok(key)
    }

    fn task_group(&mut self, start: Start) -> Result<Slot> {
        if let Some(group) = self.scopes.iter().skip(1).rev().find_map(|s| s.group) {
            return Ok(group);
        }
        if start != Start::Async {
            return Err(error("spawn is outside a task scope"));
        }
        let group = if let Some(group) = self.scopes[0].group {
            group
        } else {
            let group = self.nullable();
            self.scopes[0].group = Some(group);
            self.all_scopes[0].group = Some(group);
            group
        };
        let end = self.unless(S(group));
        self.op(Op::Call {
            dst: Some(group),
            name: "pear_scope_enter".into(),
            args: vec![CTX],
        });
        self.guard();
        self.join(end);
        Ok(group)
    }

    pub(super) fn effect(
        &mut self,
        effect: &str,
        operation: &str,
        n: usize,
        argv: Arg,
        ty: &Type,
    ) -> Result<Arg> {
        let mut args = vec![
            CTX,
            Str(effect.into()),
            Str(operation.into()),
            Size(n),
            argv,
        ];
        let function = if effect == "std.files.Files" {
            "pear_effect_call"
        } else {
            let signature = self
                .catalog
                .checked
                .functions
                .get(&format!("{effect}.{operation}"))
                .ok_or_else(|| error("missing effect operation signature"))?;
            let takes = signature
                .parameters
                .iter()
                .any(|p| p.mode == Ownership::Take);
            if takes {
                if signature.parameters.len() != n {
                    return Err(error("effect argument count mismatch"));
                }
                args.push(Str(signature
                    .parameters
                    .iter()
                    .map(|p| mode_code(p.mode))
                    .collect()));
            }
            args.push(Arg::Global(self.boundaries.add(self.catalog.checked, ty)?));
            if takes {
                "pear_effect_call_owned"
            } else {
                "pear_effect_call_typed"
            }
        };
        Ok(self.ptr(function, args))
    }

    fn ui(&mut self, op: &str, args: &[Argument]) -> Result<Called> {
        let array = self.saved(Zero(Ty::Array(Tuple::Ui, args.len())));
        let mut fields = Vec::with_capacity(args.len());
        for arg in args {
            let (field, v) =
                if arg.mode == Ownership::Ref && self.catalog.scalar_expression(&arg.value) {
                    (1, self.scalar(&arg.value)?)
                } else {
                    (0, self.expr(&arg.value)?.code)
                };
            fields.push((field, v));
        }
        for (i, (field, v)) in fields.into_iter().enumerate() {
            self.insert(array, v, &[i as u32, field]);
        }
        Ok(Called::Owned(self.ptr(
            "pear_ui_args",
            vec![CTX, opcode(op)?, Size(args.len()), Addr(array)],
        )))
    }

    fn argument(&mut self, expr: &Expr, ty: &Storage, start: Start) -> Result<Arg> {
        match ty {
            Storage::Scalar => self.scalar(expr),
            Storage::Record(layout) => self.record(expr, layout),
            Storage::Boxed
                if start != Start::Sync
                    && !self
                        .catalog
                        .checked
                        .types
                        .get(&expr.id)
                        .is_some_and(|ty| self.catalog.copyable(ty)) =>
            {
                // A task can borrow a temporary, including the receiver of a
                // field access. Its owner must live until the group joins.
                let frame = self
                    .scopes
                    .iter()
                    .rev()
                    .find(|s| s.group.is_some())
                    .unwrap_or(&self.scopes[0])
                    .frame;
                let current = self.owner_frame();
                self.scopes.last_mut().unwrap().temporaries = frame;
                let value = self.expr(expr)?;
                self.scopes.last_mut().unwrap().temporaries = current;
                Ok(value.code)
            }
            Storage::Boxed => Ok(self.expr(expr)?.code),
        }
    }

    // A block in a later argument can end a loan. Only keep the global's
    // address across a direct, capture-free call with simple read operands.
    fn preserves_global(&self, arg: &Argument) -> bool {
        let call = match &arg.value.kind {
            ExprKind::Try(value) => &value.kind,
            kind => kind,
        };
        let ExprKind::Call {
            callee, arguments, ..
        } = call
        else {
            return false;
        };
        let simple = |value: &Expr| matches!(value.kind, ExprKind::Name(_) | ExprKind::Literal(_));
        let Some(function) = self
            .call_name(callee)
            .and_then(|name| self.catalog.definitions.get(&name))
        else {
            return false;
        };
        arg.mode == Ownership::Ref
            && match &callee.kind {
                ExprKind::Name(_) => true,
                ExprKind::Member { value, .. } => simple(value),
                _ => false,
            }
            && arguments
                .iter()
                .all(|a| a.mode == Ownership::Ref && simple(&a.value))
            && matches!(function.body, Body::Function(_))
            && self.catalog.signature(function).is_some_and(|f| {
                f.uses.is_empty()
                    && f.call_contracts.is_empty()
                    && f.type_parameters.is_empty()
                    && f.parameters
                        .iter()
                        .all(|p| p.mode == Ownership::Ref && !matches!(p.ty, Type::Function(_)))
            })
    }

    pub(super) fn call(
        &mut self,
        callee: &Expr,
        arguments: &[Argument],
        start: Start,
        result: Option<Type>,
    ) -> Result<Called> {
        let called = self.emit_call(callee, arguments, start, result)?;
        self.invalidate_places();
        Ok(called)
    }

    fn emit_call(
        &mut self,
        callee: &Expr,
        arguments: &[Argument],
        start: Start,
        result: Option<Type>,
    ) -> Result<Called> {
        let mut name = self.call_name(callee);
        if name.is_none()
            && let ExprKind::Name(n) = &callee.kind
            && matches!(n.as_str(), "Ok" | "Err")
        {
            name = Some(n.clone());
        }
        let sync = start == Start::Sync;
        let constructor = matches!(name.as_deref(), Some("Ok" | "Err"));
        if sync
            && name.as_deref() == Some("len")
            && !self.catalog.definitions.contains_key("len")
            && let [arg] = arguments
        {
            if let Some((_, _, n)) = self.records(&arg.value)? {
                return Ok(Called::Scalar(Arg::Scalar(3, n as u64)));
            }
            let v = self.expr(&arg.value)?;
            let size = self.invoke(Ty::Size, "pear_length", vec![CTX, v.code]);
            self.guard();
            return Ok(Called::Scalar(self.tagged(3, size)));
        }
        if sync && constructor {
            let [arg] = arguments else {
                return Err(error("result constructor requires one payload"));
            };
            let payload = if arg.mode == Ownership::Take {
                self.take(&arg.value)?
            } else {
                self.input(&arg.value)?
            };
            let payload = self.transfer(&payload);
            return Ok(Called::Owned(self.ptr(
                "pear_result",
                vec![Int(i64::from(name.as_deref() == Some("Ok"))), payload],
            )));
        }
        if sync
            && let Some(("pear_ui_op", op)) = name.as_deref().and_then(direct_primitive)
            && arguments.iter().all(|a| a.mode != Ownership::Take)
            && arguments
                .iter()
                .any(|a| matches!(self.local(&a.value).map(|v| &v.owner), Some(Owner::Scalar)))
        {
            return self.ui(op, arguments);
        }
        let definition = name.as_ref().and_then(|n| self.catalog.definitions.get(n));
        let user_call = definition.is_some();
        let direct = definition
            .filter(|_| sync && !self.resumable)
            .map(|f| self.catalog.abi(f));
        let params = definition
            .map(|d| {
                d.parameters
                    .iter()
                    .map(|p| p.name.clone())
                    .collect::<Vec<_>>()
            })
            .or_else(|| match self.catalog.checked.types.get(&callee.id) {
                Some(Type::Function(sig)) => {
                    Some(sig.parameters.iter().map(|p| p.name.clone()).collect())
                }
                _ => None,
            });
        let storage = |i: usize| {
            direct
                .as_ref()
                .and_then(|abi| abi.parameters.get(i))
                .unwrap_or(&Storage::Boxed)
        };
        // Admit the group before constructing any arguments that it might
        // have to destroy on an admission failure. Start only after evaluation.
        let group = if sync {
            None
        } else {
            Some(self.task_group(start)?)
        };
        let fallible_callback = name.is_none()
            && matches!(
                self.catalog.checked.types.get(&callee.id),
                Some(Type::Function(signature)) if !signature.fails.is_empty()
            );
        let callback = if name.is_none() {
            Some(self.argument(callee, &Storage::Boxed, start)?)
        } else {
            None
        };
        let mut args = vec![];
        let mut moves = vec![];
        if let (Some(n), ExprKind::Member { value, .. }) = (&name, &callee.kind)
            && self
                .catalog
                .checked
                .functions
                .get(n)
                .and_then(|f| f.parameters.first())
                .is_some_and(|p| p.name == "self")
            && self.catalog.checked.types.contains_key(&value.id)
        {
            if self.catalog.checked.functions[n].parameters[0].mode == Ownership::Take {
                moves.push((0, self.take(value)?));
                args.push(Null);
            } else {
                args.push(self.argument(value, storage(0), start)?);
            }
        }
        let mut positional = args.len();
        if let Some(params) = &params {
            for i in positional..params.len() {
                args.push(self.omitted(storage(i)));
            }
        }
        for (index, arg) in arguments.iter().enumerate() {
            let i = if let (Some(label), Some(params)) = (&arg.label, &params) {
                params
                    .iter()
                    .position(|p| p == label)
                    .ok_or_else(|| error(format!("unknown argument label {label}")))?
            } else {
                positional += 1;
                positional - 1
            };
            let value = if arg.mode == Ownership::Take || constructor {
                let value = if arg.mode == Ownership::Take {
                    self.take(&arg.value)?
                } else {
                    self.input(&arg.value)?
                };
                moves.push((i, value));
                Null
            } else if direct.is_some()
                && arg.mode == Ownership::Mut
                && matches!(storage(i), Storage::Boxed)
                && let [last] = &arguments[index + 1..]
                && self.preserves_global(last)
            {
                let value = self.expr(&arg.value)?;
                if matches!(value.owner, Owner::Global(_)) {
                    S(self.saved(value.code))
                } else {
                    value.code
                }
            } else {
                self.argument(&arg.value, storage(i), start)?
            };
            if params.is_some() {
                *args
                    .get_mut(i)
                    .ok_or_else(|| error("checked call has too many arguments"))? = value;
            } else {
                args.push(value);
            }
        }
        // Finish all checked lookups before transferring any owned arguments.
        for arg in callback.iter().chain(&args) {
            self.refresh(arg);
        }
        self.guard();
        let mut target = None;
        if let (Some(n), Some(abi)) = (&name, &direct) {
            if args.len() != abi.parameters.len() {
                return Err(error(format!("wrong argument count for {n}")));
            }
            let ready = self.int("pear_ready", vec![CTX]);
            self.branch(ready, false, EXIT);
            if self.lazy && n != &self.definition.name {
                let address = self.ptr("pear_resolve_direct", vec![CTX, Str(n.clone())]);
                self.branch(address.clone(), false, EXIT);
                target = Some(address);
            }
        }
        for (i, value) in moves {
            args[i] = self.transfer(&value);
        }
        if let (Some(n), Some(abi)) = (&name, direct) {
            args.insert(0, CTX);
            let ty = abi.result.ty();
            let v = if let Some(callee) = target {
                let dst = self.slot(ty);
                self.op(Op::Indirect { dst, callee, args });
                S(dst)
            } else {
                self.invoke(ty, &format!("{}_d", symbol(n)), args)
            };
            return Ok(match abi.result {
                Storage::Boxed => Called::Owned(v),
                Storage::Scalar => {
                    self.guard();
                    Called::Scalar(v)
                }
                Storage::Record(layout) => {
                    self.guard();
                    Called::Record(v, layout)
                }
            });
        }
        let count = Size(args.len());
        let argv = self.array(&args);
        if let Some(group) = group {
            let (entry, callee) = match (start, name) {
                (Start::Async, Some(name)) => ("pear_async", Str(self.callable(&name, result)?)),
                (Start::Spawn, Some(name)) => ("pear_spawn", Str(self.callable(&name, result)?)),
                (Start::Async, None) => ("pear_async_invoke", callback.unwrap()),
                (Start::Spawn, None) => ("pear_spawn_invoke", callback.unwrap()),
                _ => unreachable!(),
            };
            let task = self.ptr(entry, vec![CTX, S(group), callee, count, argv]);
            if fallible_callback {
                let done = self.block();
                self.branch(task.clone(), false, done);
                self.void("pear_task_widen", vec![CTX, task.clone()]);
                self.join(done);
            }
            return Ok(Called::Owned(task));
        }
        let Some(name) = name else {
            return Ok(self.invoke_callback(callback.unwrap(), count, argv, fallible_callback));
        };
        let raw = if user_call {
            self.ptr("pear_call", vec![CTX, Str(name), count, argv])
        } else if let Some((effect, operation)) = self.catalog.effect_operation(&name) {
            let result = result.ok_or_else(|| error("checked effect call has no result type"))?;
            self.effect(&effect, &operation, args.len(), argv, &result)?
        } else if let Some((entry, op)) = direct_primitive(&name)
            && !(self.resumable && op == "PEAR_DATA_REMOVE")
        {
            self.ptr(entry, vec![CTX, opcode(op)?, count, argv])
        } else {
            self.ptr(
                "pear_builtin",
                vec![
                    CTX,
                    Str(pear_runtime::primitive_target(&name)
                        .unwrap_or(&name)
                        .into()),
                    count,
                    argv,
                ],
            )
        };
        Ok(Called::Owned(raw))
    }
}

// Enumeration order is the compiler ABI in pear_scalar.h, not source registration order.
fn opcode(op: &str) -> Result<Arg> {
    for (prefix, names) in [
        (
            "PEAR_JSON_",
            "FIELD ITEM ROOT NEXT KIND EMIT NUMBER BOOL STRING INT FLOAT",
        ),
        (
            "PEAR_BUILDER_",
            "CREATE APPEND APPEND_BYTES TO_TEXT TO_BYTES DRAIN_BYTES",
        ),
        (
            "PEAR_DATA_",
            "GET PUT CONTAINS APPEND TEXT SLICE_BYTES PACKED_INT PACKED_NAT REMOVE",
        ),
        (
            "PEAR_UI_OP_",
            "open close next pass enter leave slot end_slot place action fired fire ran restore keep key rows reuse column row stack scroll lazy_column spacer divider text heading status progress button input checkbox switch_control slider canvas end_canvas rect circle line paint_text rgb signal tree audit find click type_text press_key screenshot root_required read_signal end_row gpu_draw paint_vector paint_image",
        ),
    ] {
        if let Some(name) = op.strip_prefix(prefix)
            && let Some(id) = names.split_ascii_whitespace().position(|n| n == name)
        {
            return Ok(Int(id as i64));
        }
    }
    Err(error(format!("unknown primitive opcode {op}")))
}
