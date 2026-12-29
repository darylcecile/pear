use super::*;
use crate::lower::analysis::{Node, walk_block};
pub(super) fn list_escapes(catalog: &Catalog<'_>, body: &Block) -> BTreeSet<String> {
    let mut direct = BTreeSet::new();
    let mut escaped = BTreeSet::new();
    walk_block(body, false, &mut |node, _| match node {
        Node::Statement(Stmt {
            kind: StmtKind::For { iterable, .. },
            ..
        }) => {
            direct.insert(iterable.id);
        }
        Node::Expression(expression) => match &expression.kind {
            ExprKind::Index { value, .. } => {
                direct.insert(value.id);
            }
            ExprKind::Call {
                callee, arguments, ..
            } if catalog
                .checked
                .symbols
                .get(&callee.id)
                .is_some_and(|s| s == "len")
                && matches!(catalog.checked.types.get(&callee.id), Some(Type::Function(sig)) if sig.call_contracts.contains("len"))
                && let [argument] = arguments.as_slice() =>
            {
                direct.insert(argument.value.id);
            }
            ExprKind::Name(name)
                if !direct.contains(&expression.id)
                    && matches!(catalog.checked.types.get(&expression.id), Some(Type::Named(t, _)) if t == "List") =>
            {
                escaped.insert(name.clone());
            }
            ExprKind::Lambda { .. } | ExprKind::Async(_) | ExprKind::Spawn(_) => {
                free_expr(expression, &BTreeSet::new(), &mut escaped)
            }
            _ => {}
        },
        _ => {}
    });
    escaped
}

impl Graph {
    pub(super) fn omitted(&mut self, storage: &Storage) -> Arg {
        match storage {
            Storage::Scalar => Arg::Scalar(-2, 0),
            Storage::Record(_) => {
                let slot = self.saved(Zero(storage.ty()));
                self.insert(slot, Arg::Scalar(-2, 0), &[0, 0]);
                S(slot)
            }
            Storage::Boxed => Null,
        }
    }
    pub(super) fn box_scalar(&mut self, value: Arg) -> Arg {
        let address = self.address(value);
        self.ptr("pear_ir_box", vec![address])
    }
    pub(super) fn box_record(&mut self, record: Arg, layout: &Layout) -> Arg {
        let frozen = self.extract(Ty::Int, record.clone(), &[1]);
        let ptr = self.address(record);
        let names = self.names(&layout.fields);
        self.ptr(
            "pear_box_fields",
            vec![
                CTX,
                Str(layout.name.clone()),
                Size(layout.fields.len()),
                names,
                ptr,
                frozen,
            ],
        )
    }
    pub(super) fn unbox_record(&mut self, value: Arg, layout: &Layout) -> Arg {
        let n = layout.fields.len();
        let record = self.saved(Zero(Ty::Record(n)));
        let names = self.names(&layout.fields);
        let frozen = self.int(
            "pear_unbox_fields",
            vec![
                CTX,
                value,
                Str(layout.name.clone()),
                Size(n),
                names,
                Addr(record),
            ],
        );
        self.insert(record, frozen, &[1]);
        S(record)
    }
}

impl Emitter<'_, '_> {
    pub(super) fn local(&self, expr: &Expr) -> Option<&Value> {
        if !matches!(expr.kind, ExprKind::Name(_)) {
            return None;
        }
        let symbol = self.catalog.checked.symbols.get(&expr.id)?;
        Some(&self.locals.get(symbol)?.value)
    }
    pub(super) fn raw_record(&self, expr: &Expr) -> Option<(Arg, Layout)> {
        let value = self.local(expr)?;
        let Owner::Record(layout) = &value.owner else {
            return None;
        };
        Some((value.code.clone(), layout.clone()))
    }
    pub(super) fn record_field(&mut self, expr: &Expr) -> Result<Option<Arg>> {
        let (source, layout, field) = match &expr.kind {
            ExprKind::Name(_) => {
                let Some(field) = self
                    .catalog
                    .checked
                    .symbols
                    .get(&expr.id)
                    .and_then(|s| s.strip_prefix("self."))
                else {
                    return Ok(None);
                };
                let Some(Local {
                    value:
                        Value {
                            code,
                            owner: Owner::Record(layout),
                        },
                    ..
                }) = self.locals.get("self")
                else {
                    return Ok(None);
                };
                (code.clone(), layout.clone(), field)
            }
            ExprKind::Member { value, name } => {
                let Some(layout) = self.catalog.record_expression(value) else {
                    return Ok(None);
                };
                if !layout.fields.contains(name)
                    || (is_place(value)
                        && self.raw_record(value).is_none()
                        && !self.record_index(value))
                {
                    return Ok(None);
                }
                (self.record(value, &layout)?, layout, name.as_str())
            }
            _ => return Ok(None),
        };
        let pos = layout
            .fields
            .iter()
            .position(|f| f == field)
            .ok_or_else(|| error(format!("missing record field {field}")))?;
        Ok(Some(self.extract(Ty::Scalar, source, &[0, pos as u32])))
    }
    pub(super) fn record(&mut self, expr: &Expr, layout: &Layout) -> Result<Arg> {
        if let Some((v, _)) = self.raw_record(expr) {
            return Ok(v);
        }
        let ty = Ty::Record(layout.fields.len());
        let value = match &expr.kind {
            ExprKind::With { value, fields } => {
                let source = self.record(value, layout)?;
                let slot = self.saved(source);
                self.insert(slot, Int(0), &[1]);
                for i in 0..layout.fields.len() {
                    self.insert(slot, Int(0), &[0, i as u32, 1]);
                }
                for (name, value) in fields {
                    let pos = layout
                        .fields
                        .iter()
                        .position(|f| f == name)
                        .ok_or_else(|| error("invalid record field"))?;
                    let value = self.scalar(value)?;
                    self.insert(slot, value, &[0, pos as u32]);
                }
                return Ok(S(slot));
            }
            ExprKind::Index { value, index } if self.record_index(expr) => {
                let (items, _, n) = self.records(value)?.unwrap();
                let index = self.scalar_number(index, false)?;
                let valid = self.binary(Bin::Lt, index.clone(), Wide(n as u64));
                let ok = self.unless(valid);
                self.fail("index out of bounds");
                self.start(ok);
                return Ok(self.load(ty, items, index));
            }
            ExprKind::Call {
                callee, arguments, ..
            } => {
                let result = self.catalog.checked.types.get(&expr.id).cloned();
                match self.call(callee, arguments, Start::Sync, result)? {
                    Called::Record(v, _) => return Ok(v),
                    other => self.called(other),
                }
            }
            ExprKind::If { .. } | ExprKind::Match { .. } => {
                let result = self.saved(Zero(ty));
                self.branches(expr, &Tail::Record(result, layout.clone()))?;
                return Ok(S(result));
            }
            _ => self.expr(expr)?,
        };
        let result = self.unbox_record(value.code, layout);
        self.guard();
        Ok(result)
    }
    fn literal_layout(&self, expr: &Expr) -> Option<Layout> {
        let ExprKind::List(items) = &expr.kind else {
            return None;
        };
        let Type::Named(name, args) = self.catalog.checked.types.get(&expr.id)? else {
            return None;
        };
        let layout = self.catalog.layout(args.first()?)?;
        (name == "List" && layout.is_struct && items.len() <= 64).then_some(layout)
    }
    pub(super) fn record_index(&self, expr: &Expr) -> bool {
        matches!(&expr.kind,ExprKind::Index{value,..} if matches!(self.local(value).map(|v|&v.owner),Some(Owner::Records(..)))||self.literal_layout(value).is_some())
    }
    pub(super) fn records(&mut self, expr: &Expr) -> Result<Option<(Arg, Layout, usize)>> {
        if let Some(Value {
            code,
            owner: Owner::Records(layout, n),
        }) = self.local(expr)
        {
            return Ok(Some((code.clone(), layout.clone(), *n)));
        }
        let Some(layout) = self.literal_layout(expr) else {
            return Ok(None);
        };
        let ExprKind::List(items) = &expr.kind else {
            unreachable!()
        };
        let array = self.saved(Zero(Ty::Array(
            Tuple::Record(layout.fields.len()),
            items.len().max(1),
        )));
        for (i, item) in items.iter().enumerate() {
            let value = self.record(item, &layout)?;
            self.op(Op::Store {
                ptr: Addr(array),
                index: Size(i),
                value,
            });
        }
        Ok(Some((Addr(array), layout, items.len())))
    }
}
