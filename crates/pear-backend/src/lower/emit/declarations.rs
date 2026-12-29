use super::*;
impl Emitter<'_, '_> {
    pub(super) fn lambda(
        &mut self,
        expression: &Expr,
        parameters: &[Parameter],
        body: &Block,
        return_type: &Option<TypeExpr>,
    ) -> Result<Value> {
        let mut bound: BTreeSet<_> = parameters
            .iter()
            .map(|parameter| parameter.name.clone())
            .collect();
        let mut free = BTreeSet::new();
        free_block(body, &mut bound, &mut free);
        if free
            .iter()
            .any(|name| self.definition.fields.contains(name))
        {
            free.insert("self".into());
        }
        let captures: Vec<_> = self
            .locals
            .iter()
            .filter(|(name, _)| free.contains(*name))
            .map(|(name, local)| (name.clone(), local.clone()))
            .collect();
        // Share local ordinals across direct and resumable lowering. Offsets
        // change when an unrelated declaration moves in the source file.
        let lambdas = self
            .catalog
            .lambdas
            .entry(self.definition.name.clone())
            .or_default();
        let next = lambdas.len();
        let ordinal = lambdas.entry(expression.id).or_insert(next);
        let name = format!("{}.__lambda_{ordinal}", self.definition.name);
        let mut declaration_parameters: Vec<_> = captures
            .iter()
            .map(|(name, _)| parameter(name, Ownership::Ref))
            .collect();
        declaration_parameters.extend_from_slice(parameters);
        let function = FunctionDecl {
            name: name.clone(),
            parameters: declaration_parameters.clone(),
            body: Some(body.clone()),
            return_type: return_type.clone(),
            uses: vec![],
            fails: vec![],
            exported: false,
            type_parameters: vec![],
            span: expression.span.clone(),
        };
        self.catalog.insert(
            &self.definition.module,
            name.clone(),
            self.definition.fields.clone(),
            Body::Lambda(function, expression.id),
            declaration_parameters,
        );
        let captures = captures
            .into_iter()
            .map(|(_, local)| self.boxed_value(local.value).code)
            .collect::<Vec<_>>();
        let array = self.array(&captures);
        Ok(self.owned_call(
            "pear_function_borrowed",
            vec![CTX, Str(name), Size(captures.len()), array],
        ))
    }

    pub(super) fn declaration(&mut self) -> Result<()> {
        let def = self.definition;
        match &def.body {
            Body::Function(f) | Body::Lambda(f, _) => {
                let block = f
                    .body
                    .as_ref()
                    .ok_or_else(|| error(format!("function {} has no implementation", def.name)))?;
                if !self.forward_result(block)? {
                    self.statements(block, true, false)?;
                }
            }
            Body::Script(block, initializers) => {
                for name in initializers {
                    self.owned_call("pear_call", vec![CTX, Str(name.clone()), Size(0), Null]);
                }
                self.statements(block, false, true)?;
            }
            Body::Constructor(class) => self.constructor(class)?,
            Body::State(state) => {
                let v = self.state_value(state, &state.start)?;
                self.return_value(v, false);
            }
            Body::Event(state, event) => self.event(state, event)?,
            Body::Refinement(predicate) => {
                let success = self.condition(predicate)?;
                let failed = self.block();
                self.branch(success, false, failed);
                let this = self.locals["self"].value.code.clone();
                let copy = self.ptr("pear_clone", vec![CTX, this]);
                let result = self.owned_call("pear_result", vec![Int(1), copy]);
                self.return_value(result, false);
                self.start(failed);
                let msg = self.text(&format!("value does not satisfy {}", def.name));
                let names = self.names(&["message".into()]);
                let args = self.array(&[msg.code]);
                let payload = self.ptr(
                    "pear_object",
                    vec![
                        CTX,
                        Str("std.data.RefinementError".into()),
                        Size(1),
                        names,
                        args,
                        Null,
                    ],
                );
                let result = self.owned_call("pear_result", vec![Int(0), payload]);
                self.return_value(result, false);
            }
            Body::Result(ok) => {
                let payload = self.locals["payload"].value.clone();
                let moved = self.transfer(&payload);
                let value = self.owned_call("pear_result", vec![Int(i64::from(*ok)), moved]);
                self.return_value(value, true);
            }
            Body::Effect(..) | Body::Primitive(_) => {
                let args = def
                    .parameters
                    .iter()
                    .map(|p| {
                        let v = self.locals[&p.name].value.clone();
                        if p.mode == Ownership::Take {
                            self.transfer(&v)
                        } else {
                            v.code
                        }
                    })
                    .collect::<Vec<_>>();
                let argv = self.array(&args);
                let raw = match &def.body {
                    Body::Effect(name, ty) => {
                        let (effect, op) = self
                            .catalog
                            .effect_operation(name)
                            .ok_or_else(|| error("unknown effect operation"))?;
                        self.effect(&effect, &op, args.len(), argv, ty)?
                    }
                    Body::Primitive(target) => self.ptr(
                        "pear_builtin",
                        vec![CTX, Str(target.clone()), Size(args.len()), argv],
                    ),
                    _ => unreachable!(),
                };
                let v = self.owned(raw);
                self.return_value(v, false);
            }
        }
        Ok(())
    }
    fn constructor(&mut self, class: &ClassDecl) -> Result<()> {
        let def = self.definition;
        if matches!(self.abi.result, Storage::Record(_)) {
            let out = self.out;
            for (i, field) in def.fields.iter().enumerate() {
                let v = self.locals[field].value.code.clone();
                self.insert(out, v, &[0, i as u32]);
            }
            return Ok(());
        }
        let mut values = vec![];
        for field in &def.fields {
            let v = if let Some(local) = self.locals.get(field) {
                local.value.clone()
            } else if let Some(default) = class
                .fields
                .iter()
                .find(|f| f.name == *field)
                .and_then(|f| f.default.as_ref())
            {
                self.expr(default)?
            } else {
                self.owned_call("pear_unit", vec![])
            };
            values.push(v);
        }
        let destructor = if class.destructor.is_some() {
            let callback = format!("{}_destruct", symbol(&def.name));
            self.boundaries.helpers.insert(
                callback.clone(),
                boundary::drop_callback(&format!("{}.destruct", def.name))?,
            );
            Arg::Global(callback)
        } else {
            Null
        };
        let names = self.names(&def.fields);
        let argv = self.transfer_array(&values);
        let value = self.owned_call(
            "pear_object_owned",
            vec![
                CTX,
                Str(def.name.clone()),
                Size(values.len()),
                names,
                argv,
                destructor,
            ],
        );
        self.locals.insert(
            "self".into(),
            Local {
                value: value.clone(),
                mutable_parameter: true,
                readonly_parameter: false,
            },
        );
        if let Some(body) = class.constructor.as_ref().and_then(|c| c.body.as_ref()) {
            self.statements(body, false, false)?;
        }
        self.return_value(value, false);
        Ok(())
    }

    fn state_value(&mut self, state: &StateDecl, target: &StateTarget) -> Result<Value> {
        let stage = self.text(&target.name);
        let args = target
            .arguments
            .iter()
            .map(|e| self.expr(e))
            .collect::<Result<Vec<_>>>()?;
        self.refresh_values(&args);
        let args = args
            .into_iter()
            .map(|v| self.copy_or_move(&v))
            .collect::<Vec<_>>();
        let array = self.array(&args);
        let payload = self.owned_call(
            "pear_sequence_owned",
            vec![CTX, Int(7), Size(args.len()), array],
        );
        let names = self.names(&["__stage".into(), "__payload".into()]);
        let args = self.transfer_array(&[stage, payload]);
        let name = format!("{}.{}", self.definition.module, state.name);
        Ok(self.owned_call(
            "pear_object_owned",
            vec![CTX, Str(name), Size(2), names, args, Null],
        ))
    }

    fn event(&mut self, state: &StateDecl, event: &str) -> Result<()> {
        let original = self.locals["self"].value.clone();
        let guarded = state
            .transitions
            .iter()
            .any(|t| t.event == event && t.guard.is_some());
        for transition in state.transitions.iter().filter(|t| t.event == event) {
            let next = self.block();
            let source = &transition.source;
            let stage = self.ptr(
                "pear_field",
                vec![CTX, original.code.clone(), Str("__stage".into())],
            );
            let matches = self.int(
                "pear_is_text",
                vec![stage, Str(source.name.clone()), Size(source.name.len())],
            );
            self.branch(matches, false, next);
            let locals = self.locals.clone();
            if let Some(guard) = &transition.guard {
                let payload = self.ptr(
                    "pear_field",
                    vec![CTX, original.code.clone(), Str("__payload".into())],
                );
                for (i, name) in source.bindings.iter().enumerate() {
                    let item = self.item(payload.clone(), i, false);
                    self.bind_name(name, Self::borrow(item));
                }
                let ok = self.condition(guard)?;
                let success = self.unless(ok);
                let v = self.transfer(&original);
                let refusal = self.owned_call("pear_result", vec![Int(0), v]);
                self.return_value(refusal, false);
                self.start(success);
            }
            let payload = self.owned_call(
                "pear_field_take",
                vec![CTX, original.code.clone(), Str("__payload".into())],
            );
            for (i, name) in source.bindings.iter().enumerate() {
                let item = self.item(payload.code.clone(), i, true);
                let v = self.owned(item);
                self.bind_name(name, v);
            }
            let mut target = self.state_value(state, &transition.target)?;
            if guarded {
                let moved = self.transfer(&target);
                target = self.owned_call("pear_result", vec![Int(1), moved]);
            }
            self.return_value(target, false);
            self.locals = locals;
            self.start(next);
        }
        self.fail("invalid typestate transition");
        let dead = self.block();
        self.start(dead);
        Ok(())
    }
}
