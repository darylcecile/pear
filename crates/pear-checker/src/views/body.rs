use super::*;

fn layout_exit(span: &Span) -> Box<Diagnostic> {
    error(
        "P615",
        span,
        "This exit leaves an open layout or child block. Use `if` instead.",
    )
}

pub(super) fn action_tail_error(span: &Span) -> Box<Diagnostic> {
    error(
        "P614",
        span,
        "Move the Action call to the end, outside any loop, because the caller's action runs after this handler ends.",
    )
}

impl Lower<'_> {
    pub(super) fn local(&mut self, name: &str, span: &Span) -> Result<()> {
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

    pub(super) fn block(&mut self, block: &mut Block) -> Result<()> {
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

    pub(super) fn statements(&mut self, stmts: &mut Vec<Stmt>, level: Level) -> Result<()> {
        let outer = self.scope.action_position;
        let mut input = std::mem::take(stmts).into_iter().peekable();
        while let Some(mut stmt) = input.next() {
            let at = At(&stmt.span);
            let build = self.scope.build;
            let in_view = build || self.scope.action;
            if self.scope.action {
                self.scope.action_position = if outer == ActionPosition::Loop
                    || matches!(
                        stmt.kind,
                        StmtKind::For { .. } | StmtKind::Repeat { .. } | StmtKind::While { .. }
                    ) {
                    ActionPosition::Loop
                } else if input.peek().map_or(outer == ActionPosition::Tail, |s| {
                    matches!(s.kind, StmtKind::Return(None))
                }) {
                    ActionPosition::Tail
                } else {
                    ActionPosition::Work
                };
            }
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
                    self.expression_inner(e)?;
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
                    if in_view {
                        if build && self.exits.iter().any(|e| matches!(e, Exit::Slot)) {
                            return Err(layout_exit(&stmt.span));
                        }
                        if e.is_some() {
                            return Err(error(
                                "P615",
                                &stmt.span,
                                "A view or action returns no value. Use `return` on its own.",
                            ));
                        }
                        stmts.extend(self.finish(&at));
                        break;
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
                    if self.scope.action && !matches!(self.exits.last(), Some(Exit::Loop)) {
                        return Err(error(
                            "P102",
                            &stmt.span,
                            "Loop control requires an enclosing loop.",
                        ));
                    }
                    if build && matches!(self.exits.last(), Some(Exit::Slot)) {
                        return Err(layout_exit(&stmt.span));
                    }
                    if self.scope.root_pass
                        && self.exits.iter().all(|exit| matches!(exit, Exit::Slot))
                    {
                        return Err(error(
                            "P617",
                            &stmt.span,
                            "Do not leave the draw loop from a root argument. Use a named view.",
                        ));
                    }
                    stmts.extend(self.close(&at, false));
                    stmts.push(stmt);
                    break;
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
            let after_loop = self.scope.root_pass
                && matches!(
                    stmt.kind,
                    StmtKind::For { .. } | StmtKind::Repeat { .. } | StmtKind::While { .. }
                );
            if after_loop {
                let span = stmt.span.clone();
                stmts.push(stmt);
                self.after_loop(&At(&span), stmts);
            } else {
                let done = in_view && !statement_falls_through(&stmt);
                stmts.push(stmt);
                if done {
                    break;
                }
            }
        }
        self.scope.action_position = outer;
        Ok(())
    }

    pub(super) fn write(&self, e: &Expr) -> Result<()> {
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

    pub(super) fn expression(&mut self, e: &mut Expr) -> Result<()> {
        let outer = self.scope.action_position;
        if outer == ActionPosition::Tail {
            self.scope.action_position = ActionPosition::Work;
        }
        let result = self.expression_inner(e);
        self.scope.action_position = outer;
        result
    }

    fn expression_inner(&mut self, e: &mut Expr) -> Result<()> {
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
                    e.kind = at.index(at.place(list), at.name(index)).kind;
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
            ExprKind::Async(_) | ExprKind::Spawn(_) | ExprKind::Await(_)
                if self.scope.build || self.scope.pure_callback =>
            {
                return Err(error(
                    "P610",
                    span,
                    "A view cannot run tasks while building. Move the task into an action.",
                ));
            }
            ExprKind::Try(v)
            | ExprKind::Async(v)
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
                if self.scope.action
                    && matches!(&callee.kind, ExprKind::Name(n) if self.scope.slots.get(n) == Some(&Slot::Action))
                {
                    return Err(action_tail_error(span));
                }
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
                self.scope.root_pass = false;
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
