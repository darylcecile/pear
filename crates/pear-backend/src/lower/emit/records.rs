//! Small records use the same checked, tagged fields as scalar locals.
//! The public entry still takes and returns ordinary PearValue owners.
use super::*;
use crate::lower::analysis::{Node, walk_block};
use crate::lower::facts::RecordLayout;

// Each function compiles separately, but the saved C also combines all functions.
pub(super) const DECLARATIONS: &str = "\
#ifndef PEAR_RECORDS
#define PEAR_RECORDS
typedef struct PearRecord1 { PearScalar fields[1]; int frozen; } PearRecord1;
typedef struct PearRecord2 { PearScalar fields[2]; int frozen; } PearRecord2;
typedef struct PearRecord3 { PearScalar fields[3]; int frozen; } PearRecord3;
typedef struct PearRecord4 { PearScalar fields[4]; int frozen; } PearRecord4;
#endif
";

impl Storage {
    pub(super) fn c_type(&self) -> String {
        match self {
            Self::Boxed => "PearValue *".into(),
            Self::Scalar => "PearScalar ".into(),
            Self::Record(layout) => layout.c_type(),
        }
    }
}

impl RecordLayout {
    fn c_type(&self) -> String {
        format!("PearRecord{} ", self.fields.len())
    }

    fn metadata(&self) -> String {
        let fields = self.fields.iter().map(|f| quoted(f)).collect::<Vec<_>>();
        format!(
            "{},{},(const char *[]){{{}}}",
            quoted(&self.name),
            fields.len(),
            fields.join(",")
        )
    }

    pub(super) fn boxed(&self, value: &str) -> String {
        format!(
            "pear_box_fields(ctx,{},{value}.fields,{value}.frozen)",
            self.metadata()
        )
    }

    pub(super) fn unbox(&self, target: &str, value: &str) -> String {
        format!(
            "{target}.frozen=pear_unbox_fields(ctx,{value},{},{target}.fields);",
            self.metadata()
        )
    }

    fn position(&self, name: &str) -> Result<usize> {
        self.fields
            .iter()
            .position(|f| f == name)
            .ok_or_else(|| error(format!("missing checked field {}.{name}", self.name)))
    }
}

/// Keep a local list on the stack only when all reads use its length or
/// elements directly. A capture, alias, or unknown call needs the normal owner.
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
            ExprKind::Lambda { .. } | ExprKind::Spawn(_) => {
                free_expr(expression, &BTreeSet::new(), &mut escaped)
            }
            _ => {}
        },
        _ => {}
    });
    escaped
}

impl Emitter<'_, '_> {
    // A boxed struct is still a value. It must outlive replacement of its
    // source (including a class field or list item) without borrowing it.
    pub(super) fn struct_copy(&mut self, expression: &Expr) -> Result<Value> {
        let value = self.expr(expression)?;
        if self
            .catalog
            .checked
            .types
            .get(&expression.id)
            .is_some_and(|t| self.catalog.is_struct(t))
            && (is_place(expression)
                || matches!(&expression.kind, ExprKind::Unary { operator, .. } if operator == "ref" || operator == "mut"))
        {
            return Ok(self.owned(format!("pear_clone(ctx,{})", value.code)));
        }
        Ok(value)
    }

    pub(super) fn record_variable(&mut self, layout: &Layout) -> String {
        let name = self.fresh("record");
        writeln!(self.declarations, "{}{name};", layout.c_type()).unwrap();
        name
    }

    fn local_value(&self, expression: &Expr) -> Option<&Value> {
        if !matches!(expression.kind, ExprKind::Name(_)) {
            return None;
        }
        let symbol = self.catalog.checked.symbols.get(&expression.id)?;
        Some(&self.locals.get(symbol)?.value)
    }

    pub(super) fn raw_record(&self, expression: &Expr) -> Option<(String, Layout)> {
        let value = self.local_value(expression)?;
        let Owner::Record(layout) = &value.owner else {
            return None;
        };
        Some((value.code.clone(), layout.clone()))
    }

    pub(super) fn record_field(&mut self, expression: &Expr) -> Result<Option<Scalar>> {
        let (source, position) = match &expression.kind {
            ExprKind::Name(_) => {
                let Some(name) = self
                    .catalog
                    .checked
                    .symbols
                    .get(&expression.id)
                    .and_then(|s| s.strip_prefix("self."))
                else {
                    return Ok(None);
                };
                let Some(Local {
                    value:
                        Value {
                            owner: Owner::Record(layout),
                            code,
                        },
                    ..
                }) = self.locals.get("self")
                else {
                    return Ok(None);
                };
                (code.clone(), layout.position(name)?)
            }
            ExprKind::Member { value, name } => {
                let Some(layout) = self.catalog.record_expression(value) else {
                    return Ok(None);
                };
                let Some(position) = layout.fields.iter().position(|f| f == name) else {
                    return Ok(None);
                };
                if is_place(value) && self.raw_record(value).is_none() && !self.record_index(value)
                {
                    return Ok(None);
                }
                (self.record(value, &layout)?, position)
            }
            _ => return Ok(None),
        };
        Ok(Some(Scalar {
            code: format!("{source}.fields[{position}]"),
            ready: true,
        }))
    }

    /// Evaluate a record once. An indirect call or an ordinary boxed place
    /// crosses back into direct storage here, without moving its owner.
    pub(super) fn record(&mut self, expression: &Expr, layout: &Layout) -> Result<String> {
        if let Some((code, _)) = self.raw_record(expression) {
            return Ok(code);
        }
        let value = match &expression.kind {
            ExprKind::Call {
                callee, arguments, ..
            } => {
                let ty = self.catalog.checked.types.get(&expression.id).cloned();
                match self.call(callee, arguments, false, ty)? {
                    Called::Record(code, _) => return Ok(code),
                    other => self.called(other),
                }
            }
            ExprKind::With { value, fields } => {
                let source = self.record(value, layout)?;
                let result = self.record_variable(layout);
                self.line(format!("{result}={source};{result}.frozen=0;"));
                for index in 0..layout.fields.len() {
                    self.line(format!("{result}.fields[{index}].frozen=0;"));
                }
                for (name, replacement) in fields {
                    let position = layout.position(name)?;
                    let value = self.scalar(replacement)?;
                    self.store_scalar(&format!("{result}.fields[{position}]"), &value);
                }
                return Ok(result);
            }
            ExprKind::Index { value, index } if self.record_index(expression) => {
                let (items, _, count) = self.records(value)?.unwrap();
                let position = self.fresh("position");
                let index = self.scalar(index)?;
                writeln!(self.declarations, "uint64_t {position};").unwrap();
                self.line(format!(
                    "{position}=pear_scalar_to_nat(ctx,{});",
                    index.code
                ));
                self.guard();
                self.line(format!("if({position}>={count}){{pear_fail(ctx,\"index out of bounds\");goto pear_exit;}}"));
                return Ok(format!("{items}[{position}]"));
            }
            ExprKind::If {
                condition,
                then_block,
                else_block: Some(other),
            } => {
                let result = self.record_variable(layout);
                let tail = Tail::Record(result.clone(), layout.clone());
                let condition = self.condition(condition)?;
                self.line(format!("if({condition}){{"));
                self.run_block(then_block, None, None, &tail)?;
                self.line("}else{");
                self.run_block(other, None, None, &tail)?;
                self.line("}");
                return Ok(result);
            }
            ExprKind::Match { value, arms } => {
                let result = self.record_variable(layout);
                self.match_arms(value, arms, &Tail::Record(result.clone(), layout.clone()))?;
                return Ok(result);
            }
            _ => self.expr(expression)?,
        };
        let result = self.record_variable(layout);
        self.line(layout.unbox(&result, &value.code));
        self.guard();
        Ok(result)
    }

    pub(super) fn bind_record(&mut self, name: &str, code: &str, layout: Layout) {
        if self.boxed.contains(name) {
            let value = self.owned(layout.boxed(code));
            self.bind_name(name, value);
        } else {
            let local = self.record_variable(&layout);
            self.line(format!("{local}={code};"));
            self.bind_name(
                name,
                Value {
                    code: local,
                    owner: Owner::Record(layout),
                },
            );
        }
    }

    fn literal_layout(&self, expression: &Expr) -> Option<Layout> {
        let ExprKind::List(items) = &expression.kind else {
            return None;
        };
        let Type::Named(name, args) = self.catalog.checked.types.get(&expression.id)? else {
            return None;
        };
        let [item] = args.as_slice() else {
            return None;
        };
        let layout = self.catalog.layout(item)?;
        // Bound stack use; larger or escaping lists use the normal runtime.
        (name == "List" && layout.is_struct && items.len() <= 64).then_some(layout)
    }

    pub(super) fn record_index(&self, expression: &Expr) -> bool {
        matches!(&expression.kind, ExprKind::Index { value, .. }
            if matches!(self.local_value(value).map(|v| &v.owner), Some(Owner::Records(..)))
                || self.literal_layout(value).is_some())
    }

    pub(super) fn records(&mut self, expression: &Expr) -> Result<Option<(String, Layout, usize)>> {
        if let Some(Value {
            code,
            owner: Owner::Records(layout, count),
        }) = self.local_value(expression)
        {
            return Ok(Some((code.clone(), layout.clone(), *count)));
        }
        let Some(layout) = self.literal_layout(expression) else {
            return Ok(None);
        };
        let ExprKind::List(items) = &expression.kind else {
            unreachable!()
        };
        let array = self.fresh("records");
        writeln!(
            self.declarations,
            "{}{array}[{}];",
            layout.c_type(),
            items.len().max(1)
        )
        .unwrap();
        for (index, item) in items.iter().enumerate() {
            let value = self.record(item, &layout)?;
            self.line(format!("{array}[{index}]={value};"));
        }
        Ok(Some((array, layout, items.len())))
    }
}
