use super::*;

fn canvas_argument<'a>(args: &'a [Argument], name: &str, position: usize) -> Option<&'a Expr> {
    args.iter()
        .enumerate()
        .find(|(i, a)| a.label.as_deref().map_or(*i == position, |n| n == name))
        .map(|(_, a)| &a.value)
}

fn canvas_name(at: &At, args: &mut Vec<Argument>) -> Result<()> {
    let label = canvas_argument(args, "label", 2);
    let unnamed = label.is_none_or(|e| matches!(refinement::evaluate(e, None), Some(refinement::Constant::String(s)) if s.trim().is_empty()));
    let decorative = canvas_argument(args, "decorative", 4)
        .is_some_and(|e| matches!(e.kind, ExprKind::Literal(Literal::Bool(true))));
    if unnamed && !decorative {
        return Err(error(
            "P614",
            at.0,
            "Give Canvas a label or set `decorative: true`. The value must be the literal `true`.",
        ));
    }
    if label.is_none() {
        args.push(Argument {
            label: Some("label".into()),
            ..arg(
                Ref,
                at.expr(ExprKind::Literal(Literal::String(String::new()))),
            )
        });
    }
    Ok(())
}

impl Lower<'_> {
    pub(super) fn call(
        &mut self,
        e: &mut Expr,
        children: Option<Block>,
        out: &mut Vec<Stmt>,
    ) -> Result<bool> {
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
            if *slot == Slot::Action && self.scope.action_position != ActionPosition::Tail {
                return Err(body::action_tail_error(&e.span));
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
        if canonical == "std.ui.Canvas" {
            canvas_name(&at, arguments)?;
            if canvas_argument(arguments, "draw", 3).is_some() {
                return self.canvas(e, site, out);
            }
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
                    self.scope.action_position = ActionPosition::Tail;
                    self.block(body)?;
                    self.scope.action_position = ActionPosition::Work;
                    self.scope.action = false;
                    self.scope.build = true;
                    if falls_through(body) {
                        body.statements.extend(self.finish(&pos));
                    }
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
}
