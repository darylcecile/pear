use super::*;

impl Lower<'_> {
    pub(super) fn root(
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
        let [statement] = block.statements.as_mut_slice() else {
            return Err(bad());
        };
        let root = match &statement.kind {
            StmtKind::Expression(call) | StmtKind::Widget { call, .. } => call,
            _ => return Err(bad()),
        };
        let ExprKind::Call {
            callee,
            arguments: inputs,
            ..
        } = &root.kind
        else {
            return Err(bad());
        };
        let Some(canonical) = self.resolve(callee) else {
            return Err(bad());
        };
        if !self.widgets.contains_key(&canonical) {
            return Err(bad());
        }
        if let Some(input) = inputs.iter().find(|a| a.mode == Take) {
            return Err(error(
                "P611",
                &input.value.span,
                "A root may run many times. Pass an input by reference or use `mut`, not `take`.",
            ));
        }
        self.reference("std.ui.Ui");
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
            let mut title = arguments.pop().unwrap();
            if title.mode != Ref || title.label.as_ref().is_some_and(|l| l != "title") {
                return Err(bad());
            }
            self.expression(&mut title.value)?;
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
        let outer = self.scope.clone();
        let outer_exits = std::mem::take(&mut self.exits);
        self.scope.build = true;
        self.scope.root_pass = true;
        self.block(&mut block)?;
        self.scope = outer;
        self.exits = outer_exits;
        // A handler exits this pass, not the surrounding Pear function. A
        // one-iteration loop gives inline root actions a normal checked exit.
        let loan = at.expr(ExprKind::Unary {
            operator: "mut".into(),
            operand: Box::new(at.name(&window)),
        });
        let pass = at.stmt(StmtKind::While {
            condition: at.ui("pass", vec![ui()]),
            body: at.block(vec![
                at.bind(UI, true, loan),
                at.command("enter", vec![arg(Ref, at.nat(site)), arg(Ref, at.nat(0))]),
                at.bind(
                    ROOT_DONE,
                    true,
                    at.expr(ExprKind::Literal(Literal::Bool(false))),
                ),
                at.stmt(StmtKind::Repeat {
                    count: at.nat(1),
                    body: block,
                }),
                at.command("leave", vec![]),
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
