use crate::syntax::{Declarations, expression_name};
use pear_core::{ast::*, contracts::*, types::Type};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Value {
    Unit,
    Bool(bool),
    Int(i64),
    Nat(u64),
    String(String),
    Tuple(Vec<Value>),
}

impl std::fmt::Display for Value {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unit => write!(formatter, "()"),
            Self::Bool(value) => write!(formatter, "{value}"),
            Self::Int(value) => write!(formatter, "{value}"),
            Self::Nat(value) => write!(formatter, "{value}"),
            Self::String(value) => write!(formatter, "{value:?}"),
            Self::Tuple(values) => write!(
                formatter,
                "({})",
                values
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

type Environment = BTreeMap<String, Value>;
type Evaluation<T> = Result<T, String>;

fn boolean(value: Value) -> Evaluation<bool> {
    match value {
        Value::Bool(value) => Ok(value),
        _ => Err("A model condition is not Boolean.".into()),
    }
}

fn literal(value: &Literal) -> Evaluation<Value> {
    Ok(match value {
        Literal::Unit => Value::Unit,
        Literal::Bool(value) => Value::Bool(*value),
        Literal::Int(value) => Value::Int(*value),
        Literal::Nat(value) => Value::Nat(*value),
        Literal::String(value) => Value::String(value.clone()),
        Literal::Float(_) => return Err("Floating-point model expressions are unsupported.".into()),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct State {
    stage: String,
    values: Vec<Value>,
}

impl std::fmt::Display for State {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.stage)?;
        if !self.values.is_empty() {
            write!(
                formatter,
                "({})",
                self.values
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            )?;
        }
        Ok(())
    }
}

struct Engine<'a> {
    program: &'a CheckedProgram,
    declarations: &'a Declarations<'a>,
    stack: BTreeSet<String>,
    dependencies: BTreeSet<String>,
    fuel: usize,
}

impl Engine<'_> {
    fn tick(&mut self) -> Evaluation<()> {
        self.fuel = self
            .fuel
            .checked_sub(1)
            .ok_or("The model evaluation work limit was reached.")?;
        Ok(())
    }

    fn eval(
        &mut self,
        expression: &Expr,
        environment: &mut Environment,
        module: &str,
    ) -> Evaluation<Value> {
        self.tick()?;
        match &expression.kind {
            ExprKind::Literal(value) => literal(value),
            ExprKind::Name(name) => environment
                .get(name)
                .cloned()
                .ok_or_else(|| format!("Unknown model value: {name}.")),
            ExprKind::Tuple(items) => Ok(Value::Tuple(
                items
                    .iter()
                    .map(|item| self.eval(item, environment, module))
                    .collect::<Evaluation<_>>()?,
            )),
            ExprKind::Unary { operator, operand } => {
                let value = self.eval(operand, environment, module)?;
                match (operator.as_str(), value) {
                    ("not" | "!", Value::Bool(value)) => Ok(Value::Bool(!value)),
                    ("-", Value::Int(value)) => value
                        .checked_neg()
                        .map(Value::Int)
                        .ok_or("Model arithmetic overflow.".into()),
                    ("+", Value::Int(value)) => Ok(Value::Int(value)),
                    ("+", Value::Nat(value)) => Ok(Value::Nat(value)),
                    _ => Err(format!("Unsupported model unary operator: {operator}.")),
                }
            }
            ExprKind::Binary {
                left,
                operator,
                right,
            } => {
                let left = self.eval(left, environment, module)?;
                match operator.as_str() {
                    "and" | "&&" if !boolean(left.clone())? => return Ok(Value::Bool(false)),
                    "or" | "||" if boolean(left.clone())? => return Ok(Value::Bool(true)),
                    "implies" if !boolean(left.clone())? => return Ok(Value::Bool(true)),
                    _ => {}
                }
                let right = self.eval(right, environment, module)?;
                binary(left, operator, right)
            }
            ExprKind::CompareChain {
                operands,
                operators,
            } => {
                if operands.len() != operators.len() + 1 || operands.is_empty() {
                    return Err("Malformed model comparison.".into());
                }
                let mut left = self.eval(&operands[0], environment, module)?;
                for (operator, operand) in operators.iter().zip(&operands[1..]) {
                    let right = self.eval(operand, environment, module)?;
                    if !boolean(binary(left, operator, right.clone())?)? {
                        return Ok(Value::Bool(false));
                    }
                    left = right;
                }
                Ok(Value::Bool(true))
            }
            ExprKind::Call {
                callee, arguments, ..
            } => {
                let name = self
                    .program
                    .symbols
                    .get(&callee.id)
                    .cloned()
                    .or_else(|| {
                        expression_name(callee).map(|name| self.declarations.resolve(module, &name))
                    })
                    .ok_or("The model call has no resolved function.")?;
                self.dependencies.insert(format!("body:{name}"));
                let function = *self
                    .declarations
                    .functions
                    .get(&name)
                    .ok_or_else(|| format!("Unknown pure model function: {name}."))?;
                if !function.uses.is_empty()
                    || !function.fails.is_empty()
                    || function
                        .parameters
                        .iter()
                        .any(|parameter| parameter.mode != Ownership::Ref)
                    || self.program.functions.get(&name).is_some_and(|signature| {
                        !signature.uses.is_empty() || !signature.fails.is_empty()
                    })
                {
                    return Err(format!("Model function {name} is not pure and total."));
                }
                if function.parameters.len() != arguments.len()
                    || arguments
                        .iter()
                        .any(|argument| argument.mode != Ownership::Ref || argument.label.is_some())
                {
                    return Err("Unsupported model call arguments.".into());
                }
                let values = arguments
                    .iter()
                    .map(|argument| self.eval(&argument.value, environment, module))
                    .collect::<Evaluation<Vec<_>>>()?;
                if !self.stack.insert(name.clone()) {
                    return Err(format!("Recursive model function: {name}."));
                }
                let mut local = function
                    .parameters
                    .iter()
                    .map(|parameter| parameter.name.clone())
                    .zip(values)
                    .collect();
                let result = match &function.body {
                    Some(body) => self
                        .block(body, &mut local, self.declarations.module_of(&name))
                        .map(|(value, _)| value),
                    None => Err("A model function has no body.".into()),
                };
                self.stack.remove(&name);
                result
            }
            ExprKind::If {
                condition,
                then_block,
                else_block,
            } => {
                let selected = if boolean(self.eval(condition, environment, module)?)? {
                    Some(then_block)
                } else {
                    else_block.as_ref()
                };
                selected.map_or(Ok(Value::Unit), |block| {
                    self.block(block, &mut environment.clone(), module)
                        .and_then(expression_result)
                })
            }
            ExprKind::Match { value, arms } => {
                let value = self.eval(value, environment, module)?;
                for arm in arms {
                    let mut local = environment.clone();
                    if bind_pattern(&arm.pattern, &value, &mut local)?
                        && match &arm.guard {
                            Some(guard) => boolean(self.eval(guard, &mut local, module)?)?,
                            None => true,
                        }
                    {
                        return self
                            .block(&arm.body, &mut local, module)
                            .and_then(expression_result);
                    }
                }
                Err("No model match arm accepts this value.".into())
            }
            _ => Err("Unsupported model expression; no proof was made.".into()),
        }
    }

    fn block(
        &mut self,
        block: &Block,
        environment: &mut Environment,
        module: &str,
    ) -> Evaluation<(Value, bool)> {
        let mut value = Value::Unit;
        for statement in &block.statements {
            self.tick()?;
            match &statement.kind {
                StmtKind::Expression(expression) => {
                    value = self.eval(expression, environment, module)?
                }
                StmtKind::Return(expression) => {
                    return Ok((
                        expression.as_ref().map_or(Ok(Value::Unit), |expression| {
                            self.eval(expression, environment, module)
                        })?,
                        true,
                    ));
                }
                StmtKind::Binding {
                    pattern,
                    value: expression,
                    mutable: false,
                    ..
                } => {
                    let bound = self.eval(expression, environment, module)?;
                    if !bind_pattern(pattern, &bound, environment)? {
                        return Err("A model binding pattern did not match.".into());
                    }
                    value = Value::Unit;
                }
                StmtKind::If {
                    condition,
                    then_block,
                    else_block,
                } => {
                    let selected = if boolean(self.eval(condition, environment, module)?)? {
                        Some(then_block)
                    } else {
                        else_block.as_ref()
                    };
                    if let Some(block) = selected {
                        let (result, returned) =
                            self.block(block, &mut environment.clone(), module)?;
                        if returned {
                            return Ok((result, true));
                        }
                    }
                    value = Value::Unit;
                }
                _ => return Err("Unsupported statement in a pure model function.".into()),
            }
        }
        Ok((value, false))
    }

    fn property(
        &mut self,
        expression: &Expr,
        state: &State,
        stages: &BTreeSet<String>,
        environment: &mut Environment,
        module: &str,
    ) -> Evaluation<Value> {
        self.tick()?;
        if let ExprKind::Call {
            callee, arguments, ..
        } = &expression.kind
            && let Some(name) = expression_name(callee)
            && stages.contains(&name)
        {
            if name != state.stage {
                return Ok(Value::Bool(false));
            }
            if arguments.len() != state.values.len() {
                return Err("State property has an incorrect number of bindings.".into());
            }
            for (argument, value) in arguments.iter().zip(&state.values) {
                match &argument.value.kind {
                    ExprKind::Name(name) if name == "_" => {}
                    ExprKind::Name(name) => {
                        if environment
                            .insert(name.clone(), value.clone())
                            .is_some_and(|previous| previous != *value)
                        {
                            return Err(
                                "A property binds one name to different state values.".into()
                            );
                        }
                    }
                    _ => {
                        if self.eval(&argument.value, environment, module)? != *value {
                            return Ok(Value::Bool(false));
                        }
                    }
                }
            }
            return Ok(Value::Bool(true));
        }
        if let ExprKind::Name(name) = &expression.kind
            && stages.contains(name)
        {
            return Ok(Value::Bool(name == &state.stage));
        }
        if let ExprKind::Binary {
            left,
            operator,
            right,
        } = &expression.kind
            && matches!(operator.as_str(), "implies" | "and" | "or" | "&&" | "||")
        {
            let left = boolean(self.property(left, state, stages, environment, module)?)?;
            match operator.as_str() {
                "implies" if !left => return Ok(Value::Bool(true)),
                "and" | "&&" if !left => return Ok(Value::Bool(false)),
                "or" | "||" if left => return Ok(Value::Bool(true)),
                _ => {}
            }
            return self.property(right, state, stages, environment, module);
        }
        if let ExprKind::Unary { operator, operand } = &expression.kind
            && matches!(operator.as_str(), "not" | "!")
        {
            return Ok(Value::Bool(!boolean(self.property(
                operand,
                state,
                stages,
                environment,
                module,
            )?)?));
        }
        self.eval(expression, environment, module)
    }

    fn domain(
        &mut self,
        annotation: &TypeExpr,
        module: &str,
        limit: usize,
        visiting: &mut BTreeSet<String>,
    ) -> Evaluation<Vec<Value>> {
        let name = self.declarations.resolve(module, &annotation.name);
        let mut values = if annotation.name == "Bool" {
            vec![Value::Bool(false), Value::Bool(true)]
        } else if annotation.name == "Unit" {
            vec![Value::Unit]
        } else if matches!(annotation.name.as_str(), "Int" | "Nat")
            && let Some(predicate) = &annotation.refinement
        {
            let lower = if annotation.name == "Nat" {
                0
            } else {
                i128::from(i64::MIN)
            };
            let mut bounds = (lower, i128::from(i64::MAX));
            integer_bounds(predicate, &mut bounds);
            let count = (bounds.1 - bounds.0 + 1).max(0);
            if count > limit as i128 {
                return Err(
                    "The inline integer domain is unbounded or exceeds the state limit.".into(),
                );
            }
            (bounds.0..=bounds.1)
                .map(|value| {
                    if annotation.name == "Nat" {
                        Value::Nat(value as u64)
                    } else {
                        Value::Int(value as i64)
                    }
                })
                .collect()
        } else if let Some(refinement) = self
            .program
            .refinements
            .get(&name)
            .or_else(|| self.program.refinements.get(&annotation.name))
        {
            self.dependencies
                .insert(format!("type:{}", refinement.name));
            if !visiting.insert(name.clone()) {
                return Err("Recursive model parameter domain.".into());
            }
            let refinement_module = self.declarations.module_of(&refinement.name);
            let candidates = if matches!(refinement.base, Type::Int | Type::Nat) {
                refinement
                    .finite_values(limit)
                    .ok_or("The model parameter domain is unbounded or exceeds the state limit.")?
                    .map(|value| {
                        if refinement.base == Type::Nat {
                            Value::Nat(value as u64)
                        } else {
                            Value::Int(value)
                        }
                    })
                    .collect()
            } else if let Type::Named(base, arguments) = &refinement.base {
                if !arguments.is_empty() {
                    return Err("Generic model domains are unsupported.".into());
                }
                self.domain(&TypeExpr::named(base), refinement_module, limit, visiting)?
            } else if refinement.base == Type::Bool {
                vec![Value::Bool(false), Value::Bool(true)]
            } else {
                return Err("Unsupported model parameter domain.".into());
            };
            let mut accepted = vec![];
            for value in candidates {
                let mut environment = BTreeMap::from([("self".into(), value.clone())]);
                if boolean(self.eval(
                    &refinement.predicate,
                    &mut environment,
                    refinement_module,
                )?)? {
                    accepted.push(value);
                }
            }
            visiting.remove(&name);
            accepted
        } else {
            return Err(format!("No finite model domain for {}.", annotation.name));
        };
        if let Some(predicate) = &annotation.refinement {
            let mut accepted = vec![];
            for value in values {
                if boolean(self.eval(
                    predicate,
                    &mut BTreeMap::from([("self".into(), value.clone())]),
                    module,
                )?)? {
                    accepted.push(value);
                }
            }
            values = accepted;
        }
        Ok(values)
    }
}

fn expression_result((value, returned): (Value, bool)) -> Evaluation<Value> {
    if returned {
        Err("A nonlocal return inside a model expression is unsupported.".into())
    } else {
        Ok(value)
    }
}

fn integer_bounds(predicate: &Expr, bounds: &mut (i128, i128)) {
    fn number(expression: &Expr) -> Option<i128> {
        match &expression.kind {
            ExprKind::Literal(Literal::Int(value)) => Some(i128::from(*value)),
            ExprKind::Literal(Literal::Nat(value)) => Some(i128::from(*value)),
            ExprKind::Unary { operator, operand } if operator == "-" => {
                number(operand).map(|value| -value)
            }
            _ => None,
        }
    }
    fn comparison(left: &Expr, operator: &str, right: &Expr, bounds: &mut (i128, i128)) {
        if let ExprKind::Name(name) = &left.kind
            && name == "self"
            && let Some(value) = number(right)
        {
            match operator {
                "<" => bounds.1 = bounds.1.min(value - 1),
                "<=" => bounds.1 = bounds.1.min(value),
                ">" => bounds.0 = bounds.0.max(value + 1),
                ">=" => bounds.0 = bounds.0.max(value),
                "==" => {
                    bounds.0 = bounds.0.max(value);
                    bounds.1 = bounds.1.min(value);
                }
                _ => {}
            }
        } else if matches!(&right.kind, ExprKind::Name(name) if name == "self")
            && !matches!(&left.kind, ExprKind::Name(name) if name == "self")
        {
            let reversed = match operator {
                "<" => ">",
                "<=" => ">=",
                ">" => "<",
                ">=" => "<=",
                "==" => "==",
                _ => return,
            };
            comparison(right, reversed, left, bounds);
        }
    }
    match &predicate.kind {
        ExprKind::Binary {
            left,
            operator,
            right,
        } if matches!(operator.as_str(), "and" | "&&") => {
            integer_bounds(left, bounds);
            integer_bounds(right, bounds);
        }
        ExprKind::Binary {
            left,
            operator,
            right,
        } => comparison(left, operator, right, bounds),
        ExprKind::CompareChain {
            operands,
            operators,
        } if operands.len() == operators.len() + 1 => {
            for (pair, operator) in operands.windows(2).zip(operators) {
                comparison(&pair[0], operator, &pair[1], bounds);
            }
        }
        _ => {}
    }
}

fn bind_pattern(
    pattern: &Pattern,
    value: &Value,
    environment: &mut Environment,
) -> Evaluation<bool> {
    match &pattern.kind {
        PatternKind::Name(name) => {
            environment.insert(name.clone(), value.clone());
            Ok(true)
        }
        PatternKind::Wildcard => Ok(true),
        PatternKind::Literal(expected) => Ok(literal(expected)? == *value),
        PatternKind::Tuple(patterns) => {
            let Value::Tuple(values) = value else {
                return Ok(false);
            };
            if patterns.len() != values.len() {
                return Ok(false);
            }
            for (pattern, value) in patterns.iter().zip(values) {
                if !bind_pattern(pattern, value, environment)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        PatternKind::Variant { .. } => Err("Variant model values are unsupported.".into()),
    }
}

fn binary(left: Value, operator: &str, right: Value) -> Evaluation<Value> {
    fn number(value: &Value) -> Option<i128> {
        match value {
            Value::Int(value) => Some(i128::from(*value)),
            Value::Nat(value) => Some(i128::from(*value)),
            _ => None,
        }
    }
    let numeric = number(&left).zip(number(&right));
    let boolean_result = match operator {
        "==" => Some(numeric.map_or(left == right, |(left, right)| left == right)),
        "!=" => Some(numeric.map_or(left != right, |(left, right)| left != right)),
        "and" | "&&" => Some(boolean(left.clone())? && boolean(right.clone())?),
        "or" | "||" => Some(boolean(left.clone())? || boolean(right.clone())?),
        "implies" => Some(!boolean(left.clone())? || boolean(right.clone())?),
        _ => None,
    };
    if let Some(value) = boolean_result {
        return Ok(Value::Bool(value));
    }
    if let Some((left, right)) = numeric {
        match operator {
            "<" => return Ok(Value::Bool(left < right)),
            "<=" => return Ok(Value::Bool(left <= right)),
            ">" => return Ok(Value::Bool(left > right)),
            ">=" => return Ok(Value::Bool(left >= right)),
            _ => {}
        }
    }
    if let (Value::Nat(left), Value::Nat(right)) = (&left, &right) {
        let value = match operator {
            "+" => left.checked_add(*right),
            "-" => left.checked_sub(*right),
            "*" => left.checked_mul(*right),
            "/" => left.checked_div(*right),
            "%" => left.checked_rem(*right),
            "**" => u32::try_from(*right)
                .ok()
                .and_then(|right| left.checked_pow(right)),
            _ => return Err(format!("Unsupported natural model operator: {operator}.")),
        };
        return value
            .map(Value::Nat)
            .ok_or("Undefined or overflowing natural model arithmetic.".into());
    }
    if let (Value::Int(left), Value::Int(right)) = (left, right) {
        let value = match operator {
            "+" => left.checked_add(right),
            "-" => left.checked_sub(right),
            "*" => left.checked_mul(right),
            "/" => left.checked_div(right),
            "%" => left.checked_rem(right),
            "**" => u32::try_from(right)
                .ok()
                .and_then(|right| left.checked_pow(right)),
            _ => return Err(format!("Unsupported model operator: {operator}.")),
        };
        return value
            .map(Value::Int)
            .ok_or("Undefined or overflowing model arithmetic.".into());
    }
    Err(format!("Unsupported model operands for {operator}."))
}

/// Explore finite reachable states. Unknown expressions and exhausted budgets are incomplete.
pub fn verify(program: &CheckedProgram, limit: usize) -> Vec<ProofResult> {
    let declarations = Declarations::new(program);
    declarations
        .models
        .iter()
        .map(|(name, model)| verify_model(program, &declarations, name, model, limit))
        .collect()
}

pub(crate) fn verify_model(
    program: &CheckedProgram,
    declarations: &Declarations<'_>,
    name: &str,
    model: &ModelDecl,
    limit: usize,
) -> ProofResult {
    let mut result = ProofResult {
        name: name.into(),
        status: ProofStatus::Incomplete,
        states: 0,
        reachable: BTreeMap::new(),
        trace: vec![],
        reason: String::new(),
        required: model.required,
        dependencies: vec![],
    };
    let mut engine = Engine {
        program,
        declarations,
        stack: BTreeSet::new(),
        dependencies: BTreeSet::new(),
        fuel: limit.saturating_mul(1024),
    };
    let outcome = search(&mut engine, name, model, limit, &mut result);
    result.dependencies = engine.dependencies.into_iter().collect();
    if let Err(reason) = outcome {
        result.reason = reason;
    }
    result
}

fn search(
    engine: &mut Engine<'_>,
    name: &str,
    model: &ModelDecl,
    limit: usize,
    result: &mut ProofResult,
) -> Evaluation<()> {
    if !engine.program.is_ok() {
        return Err("Semantic errors prevent model verification.".into());
    }
    if limit == 0 {
        return Err("The state limit is zero.".into());
    }
    if model.properties.is_empty() {
        return Err("The model has no properties.".into());
    }
    if model
        .properties
        .iter()
        .any(|property| property.kind != "always")
    {
        return Err("Only always safety properties are supported.".into());
    }
    let module = engine.declarations.module_of(name);
    let state_name = engine.declarations.resolve(module, &model.state);
    engine.dependencies.insert(format!("body:{state_name}"));
    let state = *engine
        .declarations
        .states
        .get(&state_name)
        .ok_or_else(|| format!("Unknown state machine: {}.", model.state))?;
    let state_module = engine.declarations.module_of(&state_name);
    let stages: BTreeSet<_> = std::iter::once(state.start.name.clone())
        .chain(state.transitions.iter().flat_map(|transition| {
            [
                transition.source.name.clone(),
                transition.target.name.clone(),
            ]
        }))
        .collect();
    result.reachable = stages.iter().map(|stage| (stage.clone(), 0)).collect();
    let start = State {
        stage: state.start.name.clone(),
        values: state
            .start
            .arguments
            .iter()
            .map(|expression| engine.eval(expression, &mut Environment::new(), state_module))
            .collect::<Evaluation<_>>()?,
    };
    let mut domains = vec![];
    for transition in &state.transitions {
        let mut assignments = vec![Environment::new()];
        for parameter in &transition.parameters {
            let annotation = parameter
                .annotation
                .as_ref()
                .ok_or("A model event parameter has no finite type.")?;
            let values = engine.domain(annotation, state_module, limit, &mut BTreeSet::new())?;
            let mut expanded = vec![];
            for assignment in &assignments {
                for value in &values {
                    engine.tick()?;
                    if expanded.len() >= limit {
                        return Err("The event parameter product exceeds the state limit.".into());
                    }
                    let mut assignment = assignment.clone();
                    assignment.insert(parameter.name.clone(), value.clone());
                    expanded.push(assignment);
                }
            }
            assignments = expanded;
        }
        domains.push(assignments);
    }
    let mut paths = BTreeMap::from([(start.clone(), (None, start.to_string()))]);
    let mut pending = VecDeque::from([start.clone()]);
    result.reachable.insert(start.stage, 1);
    result.states = 1;
    while let Some(current) = pending.pop_front() {
        engine.tick()?;
        for property in &model.properties {
            if !boolean(engine.property(
                &property.predicate,
                &current,
                &stages,
                &mut Environment::new(),
                module,
            )?)? {
                result.status = ProofStatus::Violation;
                result.reason = "A reachable state violates an always property.".into();
                let mut cursor = &current;
                loop {
                    let (parent, step) = &paths[cursor];
                    result.trace.push(step.clone());
                    match parent {
                        Some(parent) => cursor = parent,
                        None => break,
                    }
                }
                result.trace.reverse();
                return Ok(());
            }
        }
        for (transition, assignments) in state
            .transitions
            .iter()
            .zip(&domains)
            .filter(|(transition, _)| transition.source.name == current.stage)
        {
            if transition.source.bindings.len() != current.values.len() {
                return Err("A transition has an incorrect number of state bindings.".into());
            }
            for assignment in assignments {
                engine.tick()?;
                let mut environment: Environment = transition
                    .source
                    .bindings
                    .iter()
                    .cloned()
                    .zip(current.values.iter().cloned())
                    .collect();
                environment.extend(assignment.clone());
                if let Some(guard) = &transition.guard
                    && !boolean(engine.eval(guard, &mut environment, state_module)?)?
                {
                    continue;
                }
                let next = State {
                    stage: transition.target.name.clone(),
                    values: transition
                        .target
                        .arguments
                        .iter()
                        .map(|expression| engine.eval(expression, &mut environment, state_module))
                        .collect::<Evaluation<_>>()?,
                };
                if paths.contains_key(&next) {
                    continue;
                }
                if paths.len() >= limit {
                    return Err(format!("The state limit of {limit} was reached."));
                }
                let arguments = transition
                    .parameters
                    .iter()
                    .map(|parameter| assignment[&parameter.name].to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let step = format!("{}({arguments}) -> {next}", transition.event);
                paths.insert(next.clone(), (Some(current.clone()), step));
                *result.reachable.entry(next.stage.clone()).or_default() += 1;
                result.states += 1;
                pending.push_back(next);
            }
        }
    }
    result.status = ProofStatus::Proved;
    let unreachable = result
        .reachable
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(stage, _)| format!("0 {stage} (unreachable)"))
        .collect::<Vec<_>>();
    result.reason = if unreachable.is_empty() {
        "Complete finite safety search. This does not prove liveness.".into()
    } else {
        format!(
            "Complete finite safety search; {}. This does not prove liveness.",
            unreachable.join(", ")
        )
    };
    Ok(())
}
