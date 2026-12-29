use pear_core::{Diagnostic, Severity, Span, ast::*};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Linter {
    scopes: Vec<BTreeMap<String, Option<usize>>>,
    imports: Vec<(String, Span, bool)>,
    stages: BTreeSet<String>,
}

/// Report each unused import binding. Ranges cover its import statement.
pub fn lint(program: &Program) -> Vec<Diagnostic> {
    let mut linter = Linter::default();
    linter.statements(&program.statements);
    for site in &program.annotations {
        let head = site.name.split('.').next().unwrap();
        for (name, _, used) in &mut linter.imports {
            if name == head {
                *used = true;
            }
        }
    }
    linter
        .imports
        .into_iter()
        .filter(|(_, _, used)| !used)
        .map(|(name, span, _)| {
            let mut diagnostic = Diagnostic::error("P601", format!("Unused import: {name}."), span);
            diagnostic.severity = Severity::Warning;
            diagnostic
        })
        .collect()
}

impl Linter {
    fn bind(&mut self, name: &str) {
        self.scopes
            .last_mut()
            .expect("lint scope")
            .insert(name.into(), None);
    }

    fn reference(&mut self, name: &str) {
        let name = name.split('.').next().unwrap_or(name);
        for scope in self.scopes.iter().rev() {
            if let Some(binding) = scope.get(name) {
                if let Some(index) = binding {
                    self.imports[*index].2 = true;
                }
                break;
            }
        }
    }

    fn pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Name(name) => self.bind(name),
            PatternKind::Tuple(patterns) => {
                patterns.iter().for_each(|pattern| self.pattern(pattern))
            }
            PatternKind::Variant { name, arguments } => {
                self.reference(name);
                arguments.iter().for_each(|pattern| self.pattern(pattern));
            }
            _ => {}
        }
    }

    fn annotation(&mut self, annotation: &TypeExpr) {
        if let Some(function) = &annotation.function {
            for (_, parameter) in &function.parameters {
                self.annotation(parameter);
            }
            self.annotation(&function.returns);
            if let Some(effect) = &function.uses {
                self.reference(effect);
            }
            if let Some(error) = &function.fails {
                self.annotation(error);
            }
            return;
        }
        self.reference(&annotation.name);
        annotation
            .arguments
            .iter()
            .for_each(|argument| self.annotation(argument));
        if let Some(predicate) = &annotation.refinement {
            self.scopes.push(BTreeMap::from([("self".into(), None)]));
            self.expression(predicate);
            self.scopes.pop();
        }
    }

    fn parameters(&mut self, parameters: &[Parameter]) {
        for parameter in parameters {
            if let Some(annotation) = &parameter.annotation {
                self.annotation(annotation);
            }
            if let Some(default) = &parameter.default {
                self.expression(default);
            }
            self.bind(&parameter.name);
        }
    }

    fn function(&mut self, function: &FunctionDecl) {
        self.scopes.push(BTreeMap::new());
        function
            .type_parameters
            .iter()
            .for_each(|name| self.bind(name));
        self.parameters(&function.parameters);
        if let Some(annotation) = &function.return_type {
            self.annotation(annotation);
        }
        function
            .fails
            .iter()
            .for_each(|annotation| self.annotation(annotation));
        function.uses.iter().for_each(|name| self.reference(name));
        if let Some(body) = &function.body {
            self.statements(&body.statements);
        }
        self.scopes.pop();
    }

    fn statements(&mut self, statements: &[Stmt]) {
        self.scopes.push(BTreeMap::new());
        for statement in statements {
            let name = match &statement.kind {
                StmtKind::Function(function) | StmtKind::View(ViewDecl { function, .. }) => {
                    Some(&function.name)
                }
                StmtKind::Class(class) => Some(&class.name),
                StmtKind::Type(declaration) => Some(&declaration.name),
                StmtKind::Effect(effect) => Some(&effect.name),
                StmtKind::State(state) => {
                    self.stages.insert(state.start.name.clone());
                    for transition in &state.transitions {
                        self.stages.insert(transition.source.name.clone());
                        self.stages.insert(transition.target.name.clone());
                    }
                    Some(&state.name)
                }
                _ => None,
            };
            if let Some(name) = name {
                self.bind(name);
            }
        }
        for statement in statements {
            match &statement.kind {
                StmtKind::Import(import) => {
                    let names = if import.names.is_empty() {
                        vec![import.alias.clone().unwrap_or_else(|| {
                            import.module.split('.').next().unwrap_or("").into()
                        })]
                    } else {
                        import.names.clone()
                    };
                    for name in names {
                        let index = self.imports.len();
                        self.imports
                            .push((name.clone(), statement.span.clone(), false));
                        self.scopes
                            .last_mut()
                            .expect("lint scope")
                            .insert(name, Some(index));
                    }
                }
                StmtKind::Expression(value) => self.expression(value),
                StmtKind::Binding {
                    pattern,
                    value,
                    annotation,
                    ..
                } => {
                    if let Some(annotation) = annotation {
                        self.annotation(annotation);
                    }
                    self.expression(value);
                    self.pattern(pattern);
                }
                StmtKind::Assignment { target, value, .. } => {
                    self.expression(target);
                    self.expression(value);
                }
                StmtKind::Return(value) => {
                    if let Some(value) = value {
                        self.expression(value);
                    }
                }
                StmtKind::If {
                    condition,
                    then_block,
                    else_block,
                } => {
                    self.expression(condition);
                    self.statements(&then_block.statements);
                    if let Some(block) = else_block {
                        self.statements(&block.statements);
                    }
                }
                StmtKind::Repeat {
                    count: condition,
                    body,
                }
                | StmtKind::While { condition, body } => {
                    self.expression(condition);
                    self.statements(&body.statements);
                }
                StmtKind::For {
                    pattern,
                    iterable,
                    body,
                } => {
                    self.expression(iterable);
                    self.scopes.push(BTreeMap::new());
                    self.pattern(pattern);
                    self.statements(&body.statements);
                    self.scopes.pop();
                }
                StmtKind::ViewFor {
                    item,
                    index,
                    iterable,
                    key,
                    body,
                    ..
                } => {
                    self.expression(iterable);
                    self.scopes.push(BTreeMap::new());
                    self.bind(item);
                    if let Some(index) = index {
                        self.bind(index);
                    }
                    if let Some(key) = key {
                        self.expression(key);
                    }
                    self.statements(&body.statements);
                    self.scopes.pop();
                }
                StmtKind::Widget { call, children } => {
                    self.expression(call);
                    self.statements(&children.statements);
                }
                StmtKind::Provide {
                    effect,
                    provider,
                    body,
                } => {
                    self.reference(effect);
                    self.expression(provider);
                    self.statements(&body.statements);
                }
                StmtKind::Scope(body) => self.statements(&body.statements),
                StmtKind::Function(function) | StmtKind::View(ViewDecl { function, .. }) => {
                    self.function(function)
                }
                StmtKind::Type(declaration) => {
                    self.scopes.push(BTreeMap::new());
                    declaration
                        .type_parameters
                        .iter()
                        .for_each(|name| self.bind(name));
                    self.annotation(&declaration.target);
                    self.scopes.pop();
                }
                StmtKind::Class(class) => {
                    self.scopes.push(BTreeMap::from([("self".into(), None)]));
                    class
                        .type_parameters
                        .iter()
                        .for_each(|name| self.bind(name));
                    for field in &class.fields {
                        self.annotation(&field.annotation);
                        if let Some(value) = &field.default {
                            self.expression(value);
                        }
                    }
                    for function in class
                        .methods
                        .iter()
                        .chain(&class.constructor)
                        .chain(&class.destructor)
                    {
                        self.function(function);
                    }
                    self.scopes.pop();
                }
                StmtKind::ValuePrototype { name, value, .. } => {
                    self.expression(value);
                    self.bind(name);
                }
                StmtKind::TypePrototype {
                    target, methods, ..
                } => {
                    self.annotation(target);
                    methods.iter().for_each(|function| self.function(function));
                }
                StmtKind::Effect(effect) => effect
                    .operations
                    .iter()
                    .for_each(|function| self.function(function)),
                StmtKind::State(state) => {
                    state
                        .start
                        .arguments
                        .iter()
                        .for_each(|value| self.expression(value));
                    for transition in &state.transitions {
                        self.scopes.push(BTreeMap::new());
                        transition
                            .source
                            .bindings
                            .iter()
                            .for_each(|name| self.bind(name));
                        self.parameters(&transition.parameters);
                        if let Some(guard) = &transition.guard {
                            self.expression(guard);
                        }
                        transition
                            .target
                            .arguments
                            .iter()
                            .for_each(|value| self.expression(value));
                        self.scopes.pop();
                    }
                }
                StmtKind::Model(model) => {
                    self.reference(&model.state);
                    for property in &model.properties {
                        self.scopes.push(BTreeMap::new());
                        self.property(&property.predicate);
                        self.scopes.pop();
                    }
                }
                StmtKind::Break | StmtKind::Continue => {}
            }
        }
        self.scopes.pop();
    }

    fn property(&mut self, expression: &Expr) {
        if let ExprKind::Call {
            callee, arguments, ..
        } = &expression.kind
            && let ExprKind::Name(name) = &callee.kind
            && self.stages.contains(name)
        {
            for argument in arguments {
                if let ExprKind::Name(name) = &argument.value.kind {
                    self.bind(name);
                } else {
                    self.expression(&argument.value);
                }
            }
        } else if let ExprKind::Binary { left, right, .. } = &expression.kind {
            self.property(left);
            self.property(right);
        } else if let ExprKind::Unary { operand, .. } = &expression.kind {
            self.property(operand);
        } else {
            self.expression(expression);
        }
    }

    fn expression(&mut self, expression: &Expr) {
        match &expression.kind {
            ExprKind::Name(name) => self.reference(name),
            ExprKind::Tuple(items) | ExprKind::List(items) | ExprKind::Set(items) => {
                items.iter().for_each(|item| self.expression(item))
            }
            ExprKind::Map(items) => items.iter().for_each(|(key, value)| {
                self.expression(key);
                self.expression(value);
            }),
            ExprKind::Unary { operand, .. }
            | ExprKind::Try(operand)
            | ExprKind::Async(operand)
            | ExprKind::Spawn(operand)
            | ExprKind::Await(operand) => self.expression(operand),
            ExprKind::Binary { left, right, .. } => {
                self.expression(left);
                self.expression(right);
            }
            ExprKind::CompareChain { operands, .. } => {
                operands.iter().for_each(|operand| self.expression(operand))
            }
            ExprKind::Call {
                callee,
                arguments,
                type_arguments,
            } => {
                self.expression(callee);
                arguments
                    .iter()
                    .for_each(|argument| self.expression(&argument.value));
                type_arguments
                    .iter()
                    .for_each(|annotation| self.annotation(annotation));
            }
            ExprKind::Member { value, .. } => self.expression(value),
            ExprKind::Index { value, index } => {
                self.expression(value);
                self.expression(index);
            }
            ExprKind::With { value, fields } => {
                self.expression(value);
                fields.iter().for_each(|(_, value)| self.expression(value));
            }
            ExprKind::Match { value, arms } => {
                self.expression(value);
                for arm in arms {
                    self.scopes.push(BTreeMap::new());
                    self.pattern(&arm.pattern);
                    if let Some(guard) = &arm.guard {
                        self.expression(guard);
                    }
                    self.statements(&arm.body.statements);
                    self.scopes.pop();
                }
            }
            ExprKind::If {
                condition,
                then_block,
                else_block,
            } => {
                self.expression(condition);
                self.statements(&then_block.statements);
                if let Some(block) = else_block {
                    self.statements(&block.statements);
                }
            }
            ExprKind::Lambda {
                parameters,
                body,
                return_type,
            } => {
                self.scopes.push(BTreeMap::new());
                self.parameters(parameters);
                if let Some(annotation) = return_type {
                    self.annotation(annotation);
                }
                self.statements(&body.statements);
                self.scopes.pop();
            }
            ExprKind::ViewBlock(body) => self.statements(&body.statements),
            ExprKind::Literal(_) => {}
        }
    }
}
