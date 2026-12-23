use crate::*;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Constant {
    Integer(i128),
    Float(f64),
    Bool(bool),
    String(String),
    Unit,
}

pub(crate) fn evaluate(expression: &Expr, self_value: Option<&Constant>) -> Option<Constant> {
    use Constant::*;
    match &expression.kind {
        ExprKind::Literal(value) => Some(match value {
            Literal::Unit => Unit,
            Literal::Bool(value) => Bool(*value),
            Literal::Int(value) => Integer(i128::from(*value)),
            Literal::Nat(value) => Integer(i128::from(*value)),
            Literal::Float(value) => Float(*value),
            Literal::String(value) => String(value.clone()),
        }),
        ExprKind::Name(name) if name == "self" => self_value.cloned(),
        ExprKind::Unary { operator, operand } => {
            match (operator.as_str(), evaluate(operand, self_value)?) {
                ("-", Integer(value)) => value.checked_neg().map(Integer),
                ("-", Float(value)) => Some(Float(-value)),
                ("+", value @ (Integer(_) | Float(_))) => Some(value),
                ("not" | "!", Bool(value)) => Some(Bool(!value)),
                _ => None,
            }
        }
        ExprKind::Binary {
            left,
            operator,
            right,
        } => {
            let left = evaluate(left, self_value)?;
            match (&left, operator.as_str()) {
                (Bool(false), "and") => return Some(Bool(false)),
                (Bool(true), "or") | (Bool(false), "implies") => return Some(Bool(true)),
                _ => {}
            }
            binary(&left, operator, &evaluate(right, self_value)?)
        }
        ExprKind::CompareChain {
            operands,
            operators,
        } if operands.len() == operators.len() + 1 => {
            let values = operands
                .iter()
                .map(|value| evaluate(value, self_value))
                .collect::<Option<Vec<_>>>()?;
            let mut result = true;
            for (index, operator) in operators.iter().enumerate() {
                let Bool(value) = binary(&values[index], operator, &values[index + 1])? else {
                    return None;
                };
                result &= value;
            }
            Some(Bool(result))
        }
        _ => None,
    }
}

fn binary(left: &Constant, operator: &str, right: &Constant) -> Option<Constant> {
    use Constant::*;
    match (left, operator, right) {
        (Integer(a), "+", Integer(b)) => a.checked_add(*b).map(Integer),
        (Integer(a), "-", Integer(b)) => a.checked_sub(*b).map(Integer),
        (Integer(a), "*", Integer(b)) => a.checked_mul(*b).map(Integer),
        (Integer(a), "/", Integer(b)) => a.checked_div(*b).map(Integer),
        (Integer(a), "%", Integer(b)) => a.checked_rem(*b).map(Integer),
        (Integer(a), "**", Integer(b)) => u32::try_from(*b)
            .ok()
            .and_then(|b| a.checked_pow(b))
            .map(Integer),
        (Integer(a), "<", Integer(b)) => Some(Bool(a < b)),
        (Integer(a), "<=", Integer(b)) => Some(Bool(a <= b)),
        (Integer(a), ">", Integer(b)) => Some(Bool(a > b)),
        (Integer(a), ">=", Integer(b)) => Some(Bool(a >= b)),
        (Bool(a), "and", Bool(b)) => Some(Bool(*a && *b)),
        (Bool(a), "or", Bool(b)) => Some(Bool(*a || *b)),
        (Bool(a), "implies", Bool(b)) => Some(Bool(!a || *b)),
        (a, "==", b) => Some(Bool(a == b)),
        (a, "!=", b) => Some(Bool(a != b)),
        (Float(a), "+", Float(b)) => Some(Float(a + b)),
        (Float(a), "-", Float(b)) => Some(Float(a - b)),
        (Float(a), "*", Float(b)) => Some(Float(a * b)),
        (Float(a), "/", Float(b)) if *b != 0.0 => Some(Float(a / b)),
        (Float(a), "<", Float(b)) => Some(Bool(a < b)),
        (Float(a), "<=", Float(b)) => Some(Bool(a <= b)),
        (Float(a), ">", Float(b)) => Some(Bool(a > b)),
        (Float(a), ">=", Float(b)) => Some(Bool(a >= b)),
        (String(a), "+", String(b)) => Some(String(format!("{a}{b}"))),
        _ => None,
    }
}

pub(crate) fn bounds(expression: &Expr) -> (Option<i64>, Option<i64>) {
    let mut result = (None, None);
    match &expression.kind {
        ExprKind::CompareChain {
            operands,
            operators,
        } => {
            for (index, operator) in operators.iter().enumerate() {
                if let (Some(left), Some(right)) = (operands.get(index), operands.get(index + 1)) {
                    merge(&mut result, comparison_bounds(left, operator, right));
                }
            }
        }
        ExprKind::Binary {
            left,
            operator,
            right,
        } if operator == "and" => {
            merge(&mut result, bounds(left));
            merge(&mut result, bounds(right));
        }
        ExprKind::Binary {
            left,
            operator,
            right,
        } => merge(&mut result, comparison_bounds(left, operator, right)),
        _ => {}
    }
    result
}

fn comparison_bounds(left: &Expr, operator: &str, right: &Expr) -> (Option<i64>, Option<i64>) {
    let is_self = |value: &Expr| matches!(&value.kind, ExprKind::Name(name) if name == "self");
    let (literal, operator) = if is_self(left) {
        (right, operator)
    } else if is_self(right) {
        (
            left,
            match operator {
                "<" => ">",
                "<=" => ">=",
                ">" => "<",
                ">=" => "<=",
                op => op,
            },
        )
    } else {
        return (None, None);
    };
    let Some(Constant::Integer(value)) = evaluate(literal, None) else {
        return (None, None);
    };
    let Ok(value) = i64::try_from(value) else {
        return (None, None);
    };
    match operator {
        "<=" => (None, Some(value)),
        "<" => (None, value.checked_sub(1)),
        ">=" => (Some(value), None),
        ">" => (value.checked_add(1), None),
        "==" => (Some(value), Some(value)),
        _ => (None, None),
    }
}

fn merge(target: &mut (Option<i64>, Option<i64>), other: (Option<i64>, Option<i64>)) {
    if let Some(lower) = other.0 {
        target.0 = Some(target.0.map_or(lower, |old| old.max(lower)));
    }
    if let Some(upper) = other.1 {
        target.1 = Some(target.1.map_or(upper, |old| old.min(upper)));
    }
}

fn literal_context_known(ty: &Type) -> bool {
    match ty {
        Type::Unknown | Type::Variable(_) => false,
        Type::Named(_, members) | Type::Tuple(members) => members.iter().all(literal_context_known),
        Type::Result(ok, error) => literal_context_known(ok) && literal_context_known(error),
        Type::Task(value) => literal_context_known(value),
        Type::Function(function) => {
            function
                .parameters
                .iter()
                .all(|parameter| literal_context_known(&parameter.ty))
                && literal_context_known(&function.returns)
                && function.fails.iter().all(literal_context_known)
        }
        _ => true,
    }
}

impl Checker {
    pub(crate) fn check_compound_refinement(
        &mut self,
        expected: &Type,
        target: &Expr,
        value: &Expr,
        operator: &str,
    ) {
        let Type::Named(name, _) = expected else {
            return;
        };
        let Some(refinement) = self.result.refinements.get(name).cloned() else {
            return;
        };
        let operator = operator.trim_end_matches('=');
        let right = evaluate(value, None);
        let identity = matches!(
            (operator, &right),
            ("+" | "-", Some(Constant::Integer(0))) | ("*" | "/", Some(Constant::Integer(1)))
        );
        let proven = identity
            || match (refinement.lower, refinement.upper, right) {
                (Some(lower), Some(upper), Some(right))
                    if i128::from(upper) - i128::from(lower) < 4096 =>
                {
                    (lower..=upper).all(|input| {
                        let input = Constant::Integer(i128::from(input));
                        if evaluate(&refinement.predicate, Some(&input))
                            == Some(Constant::Bool(false))
                        {
                            return true;
                        }
                        let Some(output) = binary(&input, operator, &right) else {
                            return false;
                        };
                        let fits = match (&refinement.base, &output) {
                            (Type::Int, Constant::Integer(value)) => i64::try_from(*value).is_ok(),
                            (Type::Nat, Constant::Integer(value)) => u64::try_from(*value).is_ok(),
                            _ => false,
                        };
                        fits && evaluate(&refinement.predicate, Some(&output))
                            == Some(Constant::Bool(true))
                    })
                }
                _ => false,
            };
        if !proven {
            let computed = Expr::new(
                ExprKind::Binary {
                    left: Box::new(target.clone()),
                    operator: operator.into(),
                    right: Box::new(value.clone()),
                },
                value.span.clone(),
            );
            let before = self.result.diagnostics.len();
            self.expect(expected, &refinement.base, &computed);
            if self.result.diagnostics.len() > before {
                let raw = self.source_text(value);
                let target_text = self.source_text(target);
                let result = format!("{target_text} {operator} ({raw})");
                let diagnostic = self.result.diagnostics.last_mut().unwrap();
                if let Some(edit) = &mut diagnostic.edit {
                    *edit = format!(
                        "{target_text} = {}",
                        edit.replacen(&format!(".check({raw})"), &format!(".check({result})"), 1)
                    );
                }
                diagnostic.span.start = target.span.start.clone();
                diagnostic.notes.push(
                    "Check the complete compound-assignment result, not only its right operand."
                        .into(),
                );
            }
        }
    }

    pub(crate) fn base_type(&self, ty: &Type) -> Type {
        if let Type::Named(name, _) = ty
            && let Some(refinement) = self.result.refinements.get(name)
        {
            return self.base_type(&refinement.base);
        }
        ty.clone()
    }

    pub(crate) fn compatible(&self, expected: &Type, actual: &Type) -> bool {
        if expected == actual
            || matches!(expected, Type::Unknown | Type::Variable(_))
            || matches!(actual, Type::Unknown | Type::Never)
        {
            return true;
        }
        match (expected, actual) {
            (
                Type::State {
                    machine: a,
                    stage: None,
                },
                Type::State { machine: b, .. },
            ) => a == b,
            (Type::Named(a, aa), Type::Named(b, bb)) => {
                a == b
                    && aa.len() == bb.len()
                    && aa.iter().zip(bb).all(|(a, b)| self.compatible(a, b))
            }
            (Type::Tuple(a), Type::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| self.compatible(a, b))
            }
            (Type::Result(a, b), Type::Result(c, d)) => {
                self.compatible(a, c) && self.compatible(b, d)
            }
            (Type::Task(a), Type::Task(b)) => self.compatible(a, b),
            (Type::Function(a), Type::Function(b)) => {
                b.call_contracts.is_subset(&a.call_contracts)
                    && a.parameters.len() == b.parameters.len()
                    && a.parameters.iter().zip(&b.parameters).all(|(a, b)| {
                        a.mode == b.mode
                            && if a.mode == Ownership::Mut {
                                a.ty == b.ty
                            } else {
                                self.compatible(&b.ty, &a.ty)
                            }
                    })
                    && self.compatible(&a.returns, &b.returns)
                    && b.uses.is_subset(&a.uses)
                    && b.fails.iter().all(|error| {
                        a.fails
                            .iter()
                            .any(|allowed| self.compatible(allowed, error))
                    })
            }
            (Type::Named(name, members), _) if name == ERROR_UNION_NAME => {
                members.iter().any(|member| self.compatible(member, actual))
            }
            (_, Type::Named(name, _)) if self.result.refinements.contains_key(name) => {
                self.compatible(expected, &self.result.refinements[name].base)
            }
            _ => false,
        }
    }

    pub(crate) fn expect(&mut self, expected: &Type, actual: &Type, expression: &Expr) -> bool {
        if let Some(valid) = self.expect_literal_members(expected, expression) {
            return valid;
        }
        if self.compatible(expected, actual) {
            return true;
        }
        if let Type::Named(name, _) = expected
            && let Some(refinement) = self.result.refinements.get(name).cloned()
        {
            if let Some(value) = evaluate(expression, None)
                && evaluate(&refinement.predicate, Some(&value)) == Some(Constant::Bool(true))
                && self.literal_fits(&refinement.base, expression)
            {
                self.result.types.insert(expression.id, expected.clone());
                return true;
            }
            if self.emit {
                let mut diagnostic = Diagnostic::error(
                    "P104",
                    format!("Expected {name}. Found {actual}."),
                    expression.span.clone(),
                );
                let permitted = self.context.as_ref().is_some_and(|context| {
                    context.signature.fails.iter().any(|error| {
                        self.compatible(error, &Type::named("std.data.RefinementError"))
                    })
                });
                let raw = self.source_text(expression);
                let short = self
                    .namespaces
                    .get(&self.module)
                    .and_then(|namespace| {
                        namespace
                            .names
                            .iter()
                            .find(|(_, value)| *value == name)
                            .map(|(key, _)| key.clone())
                    })
                    .unwrap_or_else(|| name.clone());
                diagnostic.edit = Some(if permitted {
                    format!("try {short}.check({raw})")
                } else {
                    format!(
                        "match {short}.check({raw}) {{ Ok(value) => value, Err(reason) => {{ /* handle refinement failure */ }} }}"
                    )
                });
                diagnostic.review = true;
                diagnostic.notes.push(format!(
                    "Rule: {}:{}.",
                    refinement.predicate.span.file, refinement.predicate.span.start.line
                ));
                self.result.diagnostics.push(diagnostic);
            }
            return false;
        }
        if self.literal_fits(expected, expression) {
            self.result.types.insert(expression.id, expected.clone());
            return true;
        }
        self.error(
            "P101",
            format!("Expected {expected}. Found {actual}."),
            &expression.span,
        );
        false
    }

    fn expect_literal_members(&mut self, expected: &Type, expression: &Expr) -> Option<bool> {
        if !literal_context_known(expected) {
            return None;
        }
        let members = match (expected, &expression.kind) {
            (Type::Named(name, types), ExprKind::List(items))
                if name == "List" && types.len() == 1 =>
            {
                items
                    .iter()
                    .map(|item| (item, &types[0]))
                    .collect::<Vec<_>>()
            }

            (Type::Named(name, types), ExprKind::Set(items))
                if name == "Set" && types.len() == 1 =>
            {
                items.iter().map(|item| (item, &types[0])).collect()
            }
            (Type::Named(name, types), ExprKind::Map(items))
                if name == "Map" && types.len() == 2 =>
            {
                items
                    .iter()
                    .flat_map(|(key, value)| [(key, &types[0]), (value, &types[1])])
                    .collect()
            }
            (Type::Tuple(types), ExprKind::Tuple(items)) if types.len() == items.len() => {
                items.iter().zip(types).collect()
            }
            _ => return None,
        };
        let mut valid = true;
        for (item, expected) in members {
            let actual = self
                .result
                .types
                .get(&item.id)
                .cloned()
                .unwrap_or(Type::Unknown);
            valid &= self.expect(expected, &actual, item);
        }
        if valid {
            self.contextual_literals.insert(expression.id);
            self.result.types.insert(expression.id, expected.clone());
        }
        Some(valid)
    }

    fn literal_fits(&self, expected: &Type, expression: &Expr) -> bool {
        match (expected, evaluate(expression, None)) {
            (Type::Nat, Some(Constant::Integer(value))) => u64::try_from(value).is_ok(),
            (Type::Int, Some(Constant::Integer(value))) => i64::try_from(value).is_ok(),
            (Type::Float, Some(Constant::Integer(_))) => true,
            (Type::String, Some(Constant::String(_)))
            | (Type::Bool, Some(Constant::Bool(_)))
            | (Type::Float, Some(Constant::Float(_))) => true,
            _ => false,
        }
    }
}
