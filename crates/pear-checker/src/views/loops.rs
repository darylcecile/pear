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
        body.statements.push(at.command("leave", vec![]));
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
        let idx = format!("$index${site}");
        if index.as_ref() == Some(&item) {
            return Err(error(
                "P616",
                &stmt.span,
                "Give the row and its index different names.",
            ));
        }
        self.expression(&mut iterable)?;
        let list = if let Some(path) = expression_path(&iterable) {
            self.scope
                .lists
                .insert(root_name(&iterable).unwrap().into());
            path
        } else if mutable {
            return Err(error(
                "P616",
                &iterable.span,
                "Give the mutable list a name before the loop.",
            ));
        } else {
            let name = format!("$items${site}");
            out.push(at.bind(&name, false, iterable));
            name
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
        let len = at.call(len_name, vec![arg(Ref, at.path(&list))]);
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
            inner.push(at.bind(&item, false, at.index(at.path(&list), at.name(&idx))));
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
        self.exits.push(Exit::Row);
        self.block(&mut body)?;
        self.exits.pop();
        inner.append(&mut body.statements);
        inner.push(at.command("leave", vec![]));
        dest.push(at.stmt(StmtKind::While {
            condition: at.binary(at.name(&cursor), "<", end),
            body: at.block(inner),
        }));
        self.after_loop(&at, dest);
        self.scope = outer;
        Ok(())
    }
}

pub(super) fn lazy_error(span: &Span) -> Box<Diagnostic> {
    error(
        "P616",
        span,
        "LazyColumn needs one `for item in items` loop over a list.",
    )
}
