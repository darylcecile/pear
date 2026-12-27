use super::*;

impl Lower<'_> {
    pub(super) fn loop_body(&mut self, body: &mut Block, out: &mut Vec<Stmt>) -> Result<()> {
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
        if falls_through(body) {
            body.statements.push(at.command("leave", vec![]));
        }
        Ok(())
    }

    pub(super) fn indexed(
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
        let idx = if mutable {
            format!("$mut_index${site}")
        } else {
            format!("$index${site}")
        };
        if index.as_ref() == Some(&item) {
            return Err(error(
                "P616",
                &stmt.span,
                "Give the row and its index different names.",
            ));
        }
        let named = expression_path(&iterable).is_some();
        self.expression(&mut iterable)?;
        let list = if named {
            self.scope
                .lists
                .insert(root_name(&iterable).unwrap().into());
            iterable
        } else if mutable {
            return Err(error(
                "P616",
                &iterable.span,
                "Give the mutable list a name before the loop.",
            ));
        } else {
            let name = format!("$items${site}");
            out.push(at.bind(&name, false, iterable));
            at.name(&name)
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
        let len = at.call(len_name, vec![arg(Ref, at.place(&list))]);
        let lazy_row = lazy.is_some();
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
            inner.push(at.bind(&item, false, at.index(at.place(&list), at.name(&idx))));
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
        let exit = if lazy_row && self.direct_children(&body, &BTreeSet::new()) != Some(1) {
            let group = self.fresh();
            inner.push(at.bind(
                &format!("$row_slot${group}"),
                false,
                at.ui("slot", vec![arg(Mut, at.name(UI)), arg(Ref, at.nat(group))]),
            ));
            Exit::LazyRow(group)
        } else {
            Exit::Row
        };
        self.exits.push(exit);
        self.block(&mut body)?;
        if falls_through(&body) {
            body.statements.extend(self.close(&at, false));
        }
        self.exits.pop();
        inner.append(&mut body.statements);
        dest.push(at.stmt(StmtKind::While {
            condition: at.binary(at.name(&cursor), "<", end),
            body: at.block(inner),
        }));
        self.after_loop(&at, dest);
        self.scope = outer;
        Ok(())
    }

    // A custom view or a content slot can place any number of children.
    // Only omit the group when every path places the same known number.
    fn direct_children(&self, body: &Block, locals: &BTreeSet<String>) -> Option<usize> {
        let mut locals = locals.clone();
        let mut count = 0;
        for stmt in &body.statements {
            count += match &stmt.kind {
                StmtKind::Widget { call, .. } | StmtKind::Expression(call) => {
                    self.child_expression(call, &locals)?
                }
                StmtKind::Binding { pattern, value, .. } => {
                    let n = self.child_expression(value, &locals)?;
                    pattern_names(pattern, &mut |name| {
                        locals.insert(name.into());
                    });
                    n
                }
                StmtKind::Assignment { target, value, .. } => {
                    self.child_expression(target, &locals)?
                        + self.child_expression(value, &locals)?
                }
                StmtKind::If {
                    condition,
                    then_block,
                    else_block,
                } => {
                    let then = self.direct_children(then_block, &locals)?;
                    let other = else_block
                        .as_ref()
                        .map_or(Some(0), |b| self.direct_children(b, &locals))?;
                    if then != other {
                        return None;
                    }
                    self.child_expression(condition, &locals)? + then
                }
                StmtKind::Scope(body) => self.direct_children(body, &locals)?,
                _ => return None,
            };
        }
        Some(count)
    }

    fn child_expression(&self, e: &Expr, locals: &BTreeSet<String>) -> Option<usize> {
        if let ExprKind::Match { value, arms } = &e.kind {
            let input = self.child_expression(value, locals)?;
            let mut count = None;
            for arm in arms {
                let mut scope = locals.clone();
                pattern_names(&arm.pattern, &mut |n| {
                    scope.insert(n.into());
                });
                if arm
                    .guard
                    .as_ref()
                    .is_some_and(|g| self.child_expression(g, &scope) != Some(0))
                {
                    return None;
                }
                let children = self.direct_children(&arm.body, &scope)?;
                if count.replace(children).is_some_and(|n| n != children) {
                    return None;
                }
            }
            return Some(input + count?);
        }
        if let ExprKind::If {
            condition,
            then_block,
            else_block,
        } = &e.kind
        {
            let a = self.direct_children(then_block, locals)?;
            let b = else_block
                .as_ref()
                .map_or(Some(0), |b| self.direct_children(b, locals))?;
            return (a == b).then_some(self.child_expression(condition, locals)? + a);
        }
        if let ExprKind::Call {
            callee, arguments, ..
        } = &e.kind
        {
            if arguments.iter().any(|a| {
                !matches!(
                    a.value.kind,
                    ExprKind::ViewBlock(_) | ExprKind::Lambda { .. }
                ) && self.child_expression(&a.value, locals) != Some(0)
            }) {
                return None;
            }
            if root_name(callee).is_some_and(|n| locals.contains(n)) {
                return Some(0);
            }
            if matches!(&callee.kind, ExprKind::Name(n) if self.scope.slots.get(n) == Some(&Slot::Content))
            {
                return None;
            }
            if let Some(widget) = self.resolve(callee).and_then(|n| self.widgets.get(&n)) {
                return widget.builtin.then_some(1);
            }
            return self.child_expression(callee, locals);
        }
        let mut plain = true;
        flow::visit_expression(e, &mut |e| {
            if matches!(
                e.kind,
                ExprKind::If { .. } | ExprKind::Match { .. } | ExprKind::ViewBlock(_)
            ) {
                plain = false;
            }
        });
        plain.then_some(0)
    }
}

pub(super) fn lazy_error(span: &Span) -> Box<Diagnostic> {
    error(
        "P616",
        span,
        "LazyColumn needs one `for item in items` loop over a list.",
    )
}
