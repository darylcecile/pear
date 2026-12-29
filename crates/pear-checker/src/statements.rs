use crate::*;
use ownership::Loan;

#[derive(Clone)]
pub(crate) struct BlockResult {
    pub ty: Type,
    pub falls_through: bool,
    pub task: Option<u64>,
}

impl Checker {
    pub(crate) fn check_function(&mut self, name: &str, module: &str, function: &FunctionDecl) {
        let Some(body) = &function.body else {
            if !name
                .rsplit_once('.')
                .is_some_and(|(parent, _)| self.effects.contains_key(parent))
            {
                self.error(
                    "P101",
                    "Only effect operations may omit their body.",
                    &function.span,
                );
            }
            return;
        };
        self.module = module.into();
        self.environment = self.globals.get(module).cloned().unwrap_or_default();
        // Capture availability is checked at each call, not at the script's final state.
        self.environment.moved.clear();
        self.environment.definitely_moved.clear();
        self.environment.loans.clear();
        self.environment.scopes.push(BTreeMap::new());
        self.task_scopes.clear();
        self.provided_effects.clear();
        self.future_names.clear();
        self.loop_depth = 0;
        self.loop_frames.clear();
        self.generics = function.type_parameters.iter().cloned().collect();
        let mut signature = self.result.functions[name].clone();
        let lifecycle = self.forwarded_lifecycle(function, &signature);
        let forwarding_lifecycle = !lifecycle.is_empty();
        if forwarding_lifecycle {
            signature.call_contracts.extend(lifecycle);
            self.result.functions.insert(name.into(), signature.clone());
        }
        self.context = Some(FunctionContext {
            signature: signature.clone(),
            first_local: self.next_identity,
            exported: function.exported,
            observed_uses: BTreeSet::new(),
            observed_fails: BTreeSet::new(),
            dependencies: BTreeSet::new(),
            captures: BTreeMap::new(),
            inferred_return: None,
            inferred_contracts: BTreeSet::new(),
            forwarding_lifecycle,
        });
        for parameter in &signature.parameters {
            let mut binding =
                self.make_binding(parameter.ty.clone(), parameter.mode == Ownership::Mut);
            binding.permission = parameter.mode;
            binding.borrowed = parameter.mode != Ownership::Take && !self.is_copy(&parameter.ty);
            self.environment.insert(parameter.name.clone(), binding);
        }
        if let Some(receiver) = self.environment.get("self").cloned() {
            let parent = name.rsplit_once('.').unwrap().0;
            for (field, (ty, mutable)) in self.fields.get(parent).cloned().unwrap_or_default() {
                let mut binding = receiver.clone();
                binding.ty = ty;
                binding.mutable = mutable;
                binding.place.projections.push(field.clone());
                self.environment.insert(field, binding);
            }
        }
        if self.has_views
            && self.emit
            && function
                .parameters
                .first()
                .is_some_and(|p| p.name == "$ui$")
        {
            views::protect_inputs(self);
        }
        for parameter in &function.parameters {
            if let Some(default) = &parameter.default {
                let actual = self.expression(default);
                let expected = self.environment.get(&parameter.name).unwrap().ty.clone();
                self.expect(&expected, &actual, default);
            }
        }
        let outcome = self.check_statements(&body.statements, &body.span, false, true, Some(0));
        if outcome.falls_through {
            if let Some(Stmt {
                kind: StmtKind::Expression(expression),
                ..
            }) = body.statements.last()
            {
                self.check_return(expression, &outcome.ty);
            } else if signature.returns != Type::Unit {
                self.error(
                    "P101",
                    format!(
                        "Function `{name}` may finish without returning {}.",
                        signature.returns
                    ),
                    &body.span,
                );
            }
        }
        let context = self.context.take().unwrap();
        let mut resolved = signature;
        resolved.call_contracts.extend(context.inferred_contracts);
        // A declared list stays as written so that a later pass can report what it omits.
        if !function.exported && function.uses.is_empty() {
            resolved.uses.extend(context.observed_uses);
        }
        self.record_captures(name, &mut resolved, context.captures);
        if !function.exported {
            if function.fails.is_empty() {
                resolved.fails.extend(context.observed_fails);
            }
            resolved.fails.sort();
            resolved.fails.dedup();
        }
        self.result.functions.insert(name.into(), resolved);
        if self.emit {
            self.result
                .dependencies
                .insert(format!("body:{name}"), context.dependencies.clone());
            self.result.dependencies.insert(
                format!("type:{name}"),
                context
                    .dependencies
                    .into_iter()
                    .filter(|dependency| !dependency.starts_with("body:"))
                    .collect(),
            );
        }
        self.environment = Environment::default();
    }

    pub(crate) fn record_captures(
        &mut self,
        name: &str,
        signature: &mut FunctionType,
        captures: BTreeMap<String, Ownership>,
    ) {
        self.has_capturing_destructors |=
            name.ends_with(".destruct") && (!captures.is_empty() || !signature.uses.is_empty());
        if !captures.is_empty() {
            signature.call_contracts.insert(name.into());
        }
        self.function_captures.insert(name.into(), captures);
        if !self.emit {
            return;
        }
        let captures = &self.function_captures[name];
        for (tag, mode) in [
            ("ref", Ownership::Ref),
            ("mut", Ownership::Mut),
            ("take", Ownership::Take),
        ] {
            let key = format!("capture:{tag}:{name}");
            self.result.dependencies.remove(&key);
            let globals = captures
                .iter()
                .filter(|(_, capture)| **capture == mode)
                .map(|(global, _)| global.clone())
                .collect::<BTreeSet<_>>();
            if !globals.is_empty() {
                self.result.dependencies.insert(key, globals);
            }
        }
    }

    pub(crate) fn check_block(
        &mut self,
        block: &Block,
        scoped: bool,
        use_tail: bool,
    ) -> BlockResult {
        self.check_statements(&block.statements, &block.span, scoped, use_tail, None)
    }

    pub(crate) fn check_statements(
        &mut self,
        statements: &[Stmt],
        span: &Span,
        scoped: bool,
        use_tail: bool,
        group: Option<usize>,
    ) -> BlockResult {
        if scoped {
            self.environment.scopes.push(BTreeMap::new());
        }
        let mut outcome = BlockResult {
            ty: Type::Unit,
            falls_through: true,
            task: None,
        };
        for (index, statement) in statements.iter().enumerate() {
            if !outcome.falls_through {
                break;
            }
            // Last-use analysis only diagnoses overlapping loans. Captures
            // and moves are recorded at each access, independently of loans.
            if self.emit {
                let mut future = flow::names(&statements[index + 1..]);
                for inherited in &self.future_names {
                    future.extend(inherited.iter().cloned());
                }
                self.future_names.push(future);
            }
            outcome = self.statement(statement, use_tail && index + 1 == statements.len());
            if self.emit {
                let future = self.future_names.pop().unwrap();
                self.release_last_uses(&future);
                self.result.types.insert(statement.id, outcome.ty.clone());
            } else {
                self.environment.loans.retain(|loan| loan.task.is_some());
            }
        }
        if outcome.falls_through
            && let Some(depth) = group
        {
            if use_tail && self.returns_error(&outcome.ty) {
                self.environment.unobserved.clear();
            }
            self.join_groups(depth);
        }
        if outcome.falls_through && !self.environment.pending_results.is_empty() {
            for binding in self.environment.scopes.last().unwrap().values() {
                if let Some(diagnostic) = self.environment.pending_results.remove(&binding.identity)
                {
                    self.result.diagnostics.push(diagnostic);
                }
            }
        }
        if self.has_capturing_destructors && outcome.falls_through {
            let tail = match statements.last().map(|s| &s.kind) {
                Some(StmtKind::Expression(value)) if use_tail => Some(value),
                _ => None,
            };
            let drops = self.local_destructors(self.environment.scopes.len() - 1, tail);
            self.check_drop(drops, span);
        }
        if scoped {
            self.end_scope(span);
        }
        outcome
    }

    pub(crate) fn drop_on_exit(
        &mut self,
        depth: usize,
        owner_depth: usize,
        returned: Option<&Expr>,
        span: &Span,
    ) {
        let mut drops = self.local_destructors(depth, returned);
        drops.extend(self.unfinished_owners[owner_depth..].iter().cloned());
        if depth == 0 {
            // Group cleanup precedes owner cleanup, also on a `try` error edge.
            self.environment.loans.clear();
        }
        self.check_drop(drops, span);
    }

    fn local_destructors(&self, depth: usize, returned: Option<&Expr>) -> BTreeSet<String> {
        let returned = returned.and_then(|value| self.place(value));
        self.environment.scopes[depth..]
            .iter()
            .flat_map(|scope| scope.values())
            .filter(|binding| {
                binding.global.is_none()
                    && !binding.borrowed
                    && binding.permission == Ownership::Take
                    && !self.environment.definitely_moved.contains(&binding.place)
                    && returned
                        .as_ref()
                        .is_none_or(|(place, _)| place != &binding.place)
            })
            .flat_map(|binding| self.destructors(&binding.ty))
            .collect()
    }

    pub(crate) fn end_scope(&mut self, span: &Span) {
        let owners = self
            .environment
            .scopes
            .last()
            .into_iter()
            .flat_map(|scope| scope.iter())
            .filter(|(_, binding)| !binding.borrowed && binding.place.root == binding.identity)
            .map(|(name, binding)| (binding.place.root, (name, binding)))
            .collect::<BTreeMap<_, _>>();
        for loan in &self.environment.loans {
            let (Some(task), Some((name, owner))) = (loan.task, owners.get(&loan.place.root))
            else {
                continue;
            };
            if loan.mode == Ownership::Take
                || (loan.mode == Ownership::Ref && !self.linear_type(&owner.ty))
            {
                continue;
            }
            if let Some(site) = self.async_sites.get(&task) {
                let position = owner.declaration.unwrap_or(span.start);
                let message = format!(
                    "This task can outlive `{name}` declared at {}:{}. Await it before this block ends or use a shorter `scope`.",
                    position.line, position.column,
                );
                self.error("P203", message, &site.clone());
            } else {
                self.error("P203", "A task borrow outlives the owner's lexical scope. Await the task before this block ends.", span);
            }
            break;
        }
        self.environment.pop();
    }

    pub(crate) fn result_obligation(&self, value: &Expr, ty: &Type) -> Option<Diagnostic> {
        if !self.emit {
            return None;
        }
        let subject = if assertion_result(ty) {
            "an assertion result"
        } else if self.awaited_results.contains(&value.id) {
            "an awaited result"
        } else {
            return None;
        };
        Some(Diagnostic::error(
            "P302",
            format!("Do not discard {subject}. Use `try`, return it, or handle it with `match`."),
            value.span.clone(),
        ))
    }

    fn statement(&mut self, statement: &Stmt, use_value: bool) -> BlockResult {
        let mut result = BlockResult {
            ty: Type::Unit,
            falls_through: true,
            task: None,
        };
        if (self.context.is_some() || self.environment.scopes.len() > 1)
            && matches!(
                statement.kind,
                StmtKind::Import(_)
                    | StmtKind::Function(_)
                    | StmtKind::Type(_)
                    | StmtKind::Class(_)
                    | StmtKind::Effect(_)
                    | StmtKind::State(_)
                    | StmtKind::Model(_)
                    | StmtKind::TypePrototype { .. }
            )
        {
            self.error(
                "P102",
                "This declaration requires module scope. Use a lambda for a local function.",
                &statement.span,
            );
            return result;
        }
        match &statement.kind {
            StmtKind::Expression(expression) => {
                result.ty = if use_value {
                    self.result_expression(expression)
                } else {
                    self.expression(expression)
                };
                if use_value && matches!(result.ty, Type::Task(_)) {
                    result.task = self.task_identity(expression);
                }
            }
            StmtKind::Binding {
                pattern,
                value,
                annotation,
                mutable,
            } => {
                let mut ty = self.result_expression(value);
                let obligation = self.result_obligation(value, &ty);
                if let Some(annotation) = annotation {
                    let expected = self.resolve_type(annotation);
                    self.expect(&expected, &ty, value);
                    ty = expected;
                }
                self.bind_pattern(pattern, &ty, *mutable, Some(value));
                if let Some(diagnostic) = obligation {
                    if let PatternKind::Name(name) = &pattern.kind {
                        let id = self.environment.get(name).unwrap().identity;
                        self.environment.pending_results.insert(id, diagnostic);
                    } else {
                        self.result.diagnostics.push(diagnostic);
                    }
                }
            }
            StmtKind::Assignment {
                target,
                value,
                operator,
            } => {
                if self.environment.row_changes.is_some() && operator != "=" {
                    // Compound assignment evaluates the target to read it, then again to store.
                    self.place_type(target);
                }
                let actual = self.result_expression(value);
                self.assign(target, value, &actual, operator, operator == "=");
            }
            StmtKind::Return(expression) => {
                if let Some(expression) = expression {
                    let ty = self.result_expression(expression);
                    self.check_return(expression, &ty);
                    // A definite body error wins over every child error.
                    if self.returns_error(&ty) {
                        self.environment.unobserved.clear();
                    }
                } else if self
                    .context
                    .as_ref()
                    .is_some_and(|context| context.signature.returns != Type::Unit)
                {
                    self.error("P101", "Return needs a value.", &statement.span);
                }
                self.result
                    .diagnostics
                    .extend(std::mem::take(&mut self.environment.pending_results).into_values());
                self.join_groups(0);
                if self.has_capturing_destructors {
                    self.drop_on_exit(0, 0, expression.as_ref(), &statement.span);
                }
                result.ty = Type::Never;
                result.falls_through = false;
            }
            StmtKind::If {
                condition,
                then_block,
                else_block,
            } => {
                result = self.branch(condition, then_block, else_block.as_ref(), None);
                if result.falls_through {
                    result.ty = Type::Unit;
                }
            }
            StmtKind::Repeat { count, body } => {
                let ty = self.expression(count);
                self.expect(&Type::Nat, &ty, count);
                let before = self.environment.clone();
                let count = match refinement::evaluate(count, None) {
                    Some(refinement::Constant::Integer(n)) => Some(n),
                    _ => None,
                };
                self.check_loop(body, None, count, None);
                if count == Some(0) {
                    self.environment = before;
                }
            }
            StmtKind::While { condition, body } => {
                if self.has_views && self.emit {
                    views::record_root(self, condition, body);
                }
                self.check_loop(body, None, None, Some(condition));
            }
            StmtKind::For {
                pattern,
                iterable,
                body,
            } => {
                let collection = self.expression(iterable);
                let element = match &collection {
                    Type::Named(name, arguments)
                        if ["List", "Set", "Iterator"].contains(&name.as_str())
                            && arguments.len() == 1 =>
                    {
                        arguments[0].clone()
                    }
                    Type::Named(name, arguments) if name == "Map" && arguments.len() == 2 => {
                        Type::Tuple(arguments.clone())
                    }
                    Type::String => Type::String,
                    Type::Bytes => Type::Nat,
                    Type::Unknown => Type::Unknown,
                    _ => {
                        self.error(
                            "P101",
                            "A for loop requires an iterable value.",
                            &iterable.span,
                        );
                        Type::Unknown
                    }
                };
                self.check_loop(body, Some((pattern, &element)), None, None);
            }
            StmtKind::Break | StmtKind::Continue => {
                if self.loop_depth == 0 {
                    self.error(
                        "P102",
                        "Loop control requires an enclosing loop.",
                        &statement.span,
                    );
                }
                if let Some(frame) = self.loop_frames.last() {
                    self.join_groups(frame.scope_depth + 1);
                }
                if self.has_capturing_destructors
                    && let Some(frame) = self.loop_frames.last()
                {
                    self.drop_on_exit(frame.scope_depth, frame.owner_depth, None, &statement.span);
                }
                if let Some(frame) = self.loop_frames.last_mut() {
                    if matches!(statement.kind, StmtKind::Break) {
                        frame.breaks.push(self.environment.clone());
                    } else {
                        frame.continues.push(self.environment.clone());
                    }
                }
                result.falls_through = false;
                result.ty = Type::Never;
            }
            StmtKind::Provide {
                effect,
                provider,
                body,
            } => {
                let effect = self.resolve_effect(effect, &statement.span);
                let ty = self.expression(provider);
                let previous = self.provided_effects.clone();
                if let Some(effect) = effect {
                    self.result.symbols.insert(statement.id, effect.clone());
                    self.provided_effects
                        .insert(effect.clone(), ProviderOperations::new());
                    self.check_provider(&effect, &ty, provider);
                }
                result = self.check_block(body, true, false);
                self.provided_effects = previous;
            }
            StmtKind::Scope(body) => {
                let group = self.environment.scopes.len() + 1;
                self.task_scopes.push(group);
                result =
                    self.check_statements(&body.statements, &body.span, true, false, Some(group));
                self.task_scopes.pop();
                result.ty = Type::Unit;
            }
            StmtKind::ValuePrototype { name, value, .. } => {
                let ty = self.expression(value);
                let mut binding = self.make_binding(ty, false);
                self.borrow_binding(value, &mut binding);
                binding.frozen = true;
                if self.context.is_none() && self.environment.scopes.len() <= 1 {
                    binding.global = Some(format!("{}.{}", self.module, name));
                }
                self.environment.insert(name.clone(), binding);
            }
            StmtKind::Type(alias) => {
                if let Some(predicate) = &alias.target.refinement {
                    let old = self.environment.clone();
                    self.environment.scopes.push(BTreeMap::new());
                    let mut base = alias.target.clone();
                    base.refinement = None;
                    let ty = self.resolve_type(&base);
                    let binding = self.make_binding(ty, false);
                    self.environment.insert("self".into(), binding);
                    let ty = self.expression(predicate);
                    self.expect(&Type::Bool, &ty, predicate);
                    self.environment = old;
                }
            }
            StmtKind::Class(class) => self.check_class(class, &statement.span),
            StmtKind::State(state) => self.check_state(state, &statement.span),
            StmtKind::Model(model) => self.check_model(model, &statement.span),
            StmtKind::Widget { .. } | StmtKind::ViewFor { .. } | StmtKind::View(_) => {
                self.error(
                    "P699",
                    "Internal error: view statement reached checking before lowering.",
                    &statement.span,
                );
            }
            StmtKind::Import(_)
            | StmtKind::Function(_)
            | StmtKind::TypePrototype { .. }
            | StmtKind::Effect(_) => {}
        }
        result
    }

    pub(crate) fn bind_pattern(
        &mut self,
        pattern: &Pattern,
        ty: &Type,
        mutable: bool,
        value: Option<&Expr>,
    ) {
        match &pattern.kind {
            PatternKind::Name(name) => {
                if self
                    .environment
                    .scopes
                    .last()
                    .is_some_and(|scope| scope.contains_key(name))
                {
                    self.error(
                        "P112",
                        format!("`{name}` is already bound in this block."),
                        &pattern.span,
                    );
                }
                let mut binding = self.make_binding(ty.clone(), mutable);
                binding.declaration = Some(pattern.span.start);
                if self.context.is_none() && self.environment.scopes.len() <= 1 {
                    binding.global = Some(format!("{}.{}", self.module, name));
                }
                if let Some(value) = value {
                    self.borrow_binding(value, &mut binding);
                    binding.task = self.task_identity(value).or(binding.task);
                    for capture in self.callable_local_captures(ty) {
                        if !binding.captures.contains(&capture) {
                            binding.captures.push(capture.clone());
                            self.environment.loans.push(Loan {
                                place: capture,
                                mode: Ownership::Ref,
                                borrower: binding.identity,
                                task: None,
                            });
                        }
                    }
                }
                self.environment.insert(name.clone(), binding);
            }
            PatternKind::Tuple(patterns) => {
                if let Type::Tuple(types) = ty {
                    if patterns.len() != types.len() {
                        self.error(
                            "P101",
                            "Tuple pattern length does not match the value.",
                            &pattern.span,
                        );
                    }
                    for (index, (pattern, ty)) in patterns.iter().zip(types).enumerate() {
                        let item = value.and_then(|value| match &value.kind {
                            ExprKind::Tuple(items) => items.get(index),
                            _ => None,
                        });
                        let projection = value.filter(|value| !matches!(&value.kind, ExprKind::Tuple(_)) && !matches!(&value.kind, ExprKind::Unary { operator, .. } if operator == "take"))
                            .map(|value| Expr::new(ExprKind::Index { value: Box::new(value.clone()), index: Box::new(Expr::new(ExprKind::Literal(Literal::Nat(index as u64)), value.span.clone())) }, value.span.clone()));
                        self.bind_pattern(pattern, ty, mutable, item.or(projection.as_ref()));
                    }
                } else {
                    self.error(
                        "P101",
                        "A tuple pattern requires a tuple value.",
                        &pattern.span,
                    );
                }
            }
            PatternKind::Variant { name, arguments } => {
                let payload = match (name.as_str(), ty) {
                    ("Ok", Type::Result(ok, _)) => Some(ok.as_ref()),
                    ("Err", Type::Result(_, error)) => Some(error.as_ref()),
                    _ => None,
                };
                if let Some(payload) = payload {
                    if arguments.len() != 1 {
                        self.error(
                            "P101",
                            "Result patterns need one payload binding.",
                            &pattern.span,
                        );
                    }
                    if let Some(argument) = arguments.first() {
                        self.bind_pattern(argument, payload, mutable, value);
                    }
                } else {
                    self.error(
                        "P101",
                        format!("Pattern `{name}` does not match {ty}."),
                        &pattern.span,
                    );
                }
            }
            PatternKind::Literal(literal) => {
                let expression =
                    Expr::new(ExprKind::Literal(literal.clone()), pattern.span.clone());
                let actual = self.expression(&expression);
                self.expect(ty, &actual, &expression);
            }
            PatternKind::Wildcard => {
                if self.has_capturing_destructors && value.is_none_or(|e| self.place(e).is_none()) {
                    self.check_drop(self.destructors(ty), &pattern.span);
                }
            }
        }
    }

    pub(crate) fn branch(
        &mut self,
        condition: &Expr,
        then_block: &Block,
        else_block: Option<&Block>,
        expression: Option<NodeId>,
    ) -> BlockResult {
        let use_tail = expression.is_some();
        let ty = self.expression(condition);
        self.expect(&Type::Bool, &ty, condition);
        let before = self.environment.clone();
        let action = self
            .has_views
            .then(|| views::action_row_changes(self, condition))
            .flatten();
        let checks_rows = action.is_some();
        if let Some(changes) = action {
            self.environment.row_changes = Some(changes);
        }
        let a = self.check_block(then_block, true, use_tail);
        if checks_rows {
            self.view_calls.row_uses.clear();
        }
        let after_a = self.environment.clone();
        self.environment = before.clone();
        let b = else_block
            .map(|block| self.check_block(block, true, use_tail))
            .unwrap_or(BlockResult {
                ty: Type::Unit,
                falls_through: true,
                task: None,
            });
        let after_b = self.environment.clone();
        self.environment = before;
        let mut branches = vec![];
        let mut handles = vec![];
        if a.falls_through {
            branches.push(after_a);
            handles.push(a.task);
        }
        if b.falls_through {
            branches.push(after_b);
            handles.push(b.task);
        }
        let ty = self.join_types(&a.ty, &b.ty, &condition.span);
        if let Some(id) = expression
            && matches!(ty, Type::Task(_))
        {
            self.record_task_choice(id.0, &branches, &handles);
        }
        self.environment.join(&branches);
        BlockResult {
            ty,
            falls_through: a.falls_through || b.falls_through,
            task: None,
        }
    }

    fn check_loop(
        &mut self,
        body: &Block,
        binding: Option<(&Pattern, &Type)>,
        count: Option<i128>,
        condition: Option<&Expr>,
    ) {
        let first_row_use = self.view_calls.row_uses.len();
        // The next iteration evaluates the condition before it enters the body.
        self.loop_frames.push(LoopFrame {
            scope_depth: self.environment.scopes.len() + 1,
            owner_depth: self.unfinished_owners.len(),
            ..LoopFrame::default()
        });
        if let Some(condition) = condition {
            let ty = self.expression(condition);
            self.expect(&Type::Bool, &ty, condition);
        }
        let before = self.environment.clone();
        self.loop_depth += 1;
        self.environment.scopes.push(BTreeMap::new());
        if let Some((pattern, ty)) = binding {
            self.bind_pattern(pattern, ty, false, None);
        }
        self.future_names.push(flow::names(&body.statements));
        let outcome = self.check_block(body, true, false);
        self.future_names.pop();
        self.end_scope(&body.span);
        let after = self.environment.clone();
        let frame = self.loop_frames.pop().unwrap();
        let mut continuing = frame.continues;
        if outcome.falls_through {
            continuing.push(after);
        }
        if !matches!(count, Some(0 | 1)) {
            if before.row_changes.is_some() {
                views::check_row_back_edge(self, first_row_use, &continuing);
            }
            if let Some(site) = continuing
                .iter()
                .flat_map(|edge| &edge.loans)
                .find_map(|loan| {
                    let site = self.async_sites.get(&loan.task?)?;
                    if loan.mode == Ownership::Take || before.loans.contains(loan) {
                        return None;
                    }
                    frame
                        .writes
                        .iter()
                        .any(|write| write.overlaps(&loan.place))
                        .then_some(site)
                })
            {
                self.error("P204", "The next iteration can change this value while the task still borrows it. Await the task or use a `scope` inside the loop.", &site.clone());
            }
            for edge in &continuing {
                for (id, diagnostic) in &edge.pending_results {
                    if !before.pending_results.contains_key(id)
                        && before
                            .scopes
                            .iter()
                            .flat_map(|s| s.values())
                            .any(|b| b.identity == *id)
                    {
                        self.result.diagnostics.push(diagnostic.clone());
                    }
                }
            }
            let carried = continuing.iter().any(|edge| {
                edge.moved.difference(&before.moved).any(|place| {
                    before
                        .scopes
                        .iter()
                        .flat_map(|scope| scope.values())
                        .any(|binding| binding.place.root == place.root)
                })
            });
            if carried {
                self.error("P201", "A loop may use a value taken during a previous iteration. Reinitialize it on every continuing path.", &body.span);
            }
            let changing_state = continuing.iter().any(|edge| {
                before
                    .scopes
                    .iter()
                    .flat_map(|scope| scope.iter())
                    .any(|(name, binding)| {
                        matches!(binding.ty, Type::State { .. })
                            && edge.get(name).is_some_and(|after| after.ty != binding.ty)
                    })
            });
            if changing_state {
                self.error(
                    "P401",
                    "A continuing loop cannot assume the initial typestate after changing it.",
                    &body.span,
                );
            }
        }
        let mut exits = vec![before.clone()];
        if count.is_some_and(|n| n > 0) {
            // Keep the existing conservative ownership edge, but the body runs at least once.
            exits[0].pending_results.clear();
            exits[0].unobserved.clear();
            exits[0].loans.retain(|loan| loan.task.is_none());
        }
        exits.extend(frame.breaks);
        exits.extend(continuing);
        let visible = before
            .scopes
            .iter()
            .flat_map(|scope| scope.values())
            .map(|binding| binding.identity)
            .collect::<BTreeSet<_>>();
        for edge in &mut exits {
            edge.pending_results.retain(|id, diagnostic| {
                if visible.contains(id) {
                    return true;
                }
                self.result.diagnostics.push(diagnostic.clone());
                false
            });
            edge.scopes.truncate(before.scopes.len());
            edge.loans
                .retain(|loan| loan.task.is_some() || visible.contains(&loan.borrower));
        }
        self.environment = before.clone();
        self.environment.join(&exits);
        self.loop_depth -= 1;
    }

    fn assign(
        &mut self,
        target: &Expr,
        value: &Expr,
        actual: &Type,
        operator: &str,
        deferred_rhs: bool,
    ) {
        if let ExprKind::Tuple(targets) = &target.kind {
            if let Type::Tuple(types) = actual {
                if targets.len() != types.len() {
                    self.error("P101", "Tuple assignment length mismatch.", &target.span);
                }
                for (index, (target, ty)) in targets.iter().zip(types).enumerate() {
                    let component = match &value.kind {
                        ExprKind::Tuple(items) => items.get(index).unwrap_or(value),
                        _ => value,
                    };
                    // Tuple unpacking copies the components before it evaluates any target.
                    self.assign(target, component, ty, operator, false);
                }
            } else {
                self.error(
                    "P101",
                    "Tuple assignment requires tuple values.",
                    &value.span,
                );
            }
            return;
        }
        let expected = self.place_type(target);
        if deferred_rhs {
            views::recheck_row_place(self, value);
        }
        let Some((place, binding)) = self.place(target) else {
            self.error(
                "P200",
                "Assignment requires a writable binding, field, or index.",
                &target.span,
            );
            return;
        };
        if self.emit
            && let Some(previous) = self.environment.pending_results.remove(&binding.identity)
        {
            self.result.diagnostics.push(previous);
        }
        if let Some(diagnostic) = self.result_obligation(value, actual) {
            if matches!(target.kind, ExprKind::Name(_))
                && place.projections.is_empty()
                && (binding.global.is_none() || self.context.is_none())
            {
                self.environment
                    .pending_results
                    .insert(binding.identity, diagnostic);
            } else {
                self.result.diagnostics.push(diagnostic);
            }
        }
        if let ExprKind::Name(_) = target.kind
            && !binding.mutable
        {
            self.error("P200", "A let binding cannot be reassigned.", &target.span);
        }
        if operator != "=" {
            let left = self.base_type(&expected);
            if !left.is_numeric() && !(operator == "+=" && left == Type::String) {
                self.error(
                    "P101",
                    "Compound assignment requires compatible arithmetic values.",
                    &target.span,
                );
            }
            self.access(target, Ownership::Ref);
            if operator == "+=" && left == Type::String && is_secret(&self.base_type(actual)) {
                self.warn_redacted(&value.span);
            } else {
                self.expect(&left, actual, value);
            }
            self.check_compound_refinement(&expected, target, value, operator);
        }
        self.access_for_write(target, &place, &binding);
        if self.has_capturing_destructors && !self.environment.definitely_moved.contains(&place) {
            self.check_drop(self.destructors(&expected), &target.span);
        }
        let stage_update = matches!((&expected,actual),(Type::State {machine:a,..},Type::State {machine:b,..}) if a==b)
            && matches!(target.kind, ExprKind::Name(_));
        if !stage_update && operator == "=" {
            self.expect(&expected, actual, value);
        }
        if self.linear_type(actual)
            && self.place(value).is_some()
            && !matches!(&value.kind, ExprKind::Unary { operator, .. } if operator == "take")
        {
            self.error(
                "P203",
                "Assignment cannot copy a linear owner. Transfer it with take.",
                &value.span,
            );
        }
        if self.has_local_captures(actual) {
            self.error(
                "P203",
                "A capturing callable cannot escape through assignment.",
                &value.span,
            );
        }
        if self.carries_task(actual) {
            self.error(
                "P206",
                "A task handle cannot be assigned outside its declaring scope.",
                &value.span,
            );
        }
        if let Some((_, source)) = self.place(value)
            && (source.borrowed && !self.is_copy(actual) || !source.captures.is_empty())
        {
            self.error(
                "P203",
                "A borrowed value cannot escape through assignment. Make an independent copy.",
                &value.span,
            );
        }
        self.environment
            .moved
            .retain(|moved| !place.contains(moved));
        self.environment
            .definitely_moved
            .retain(|moved| !place.contains(moved));
        if stage_update
            && let ExprKind::Name(name) = &target.kind
            && let Some(binding) = self.environment.get_mut(name)
        {
            binding.ty = actual.clone();
        }
    }

    fn access_for_write(&mut self, target: &Expr, place: &ownership::Place, binding: &Binding) {
        let saved = self.environment.moved.clone();
        self.environment
            .moved
            .retain(|moved| !place.contains(moved));
        self.access(target, Ownership::Mut);
        self.environment.moved = saved;
        if let ExprKind::Member { value, name } = &target.kind
            && !binding.frozen
        {
            let ty = self
                .result
                .types
                .get(&value.id)
                .cloned()
                .unwrap_or_else(|| binding.ty.clone());
            if let Some(fields) = self.fields.get(&declarations::type_name(&ty))
                && fields.get(name).is_some_and(|(_, mutable)| !mutable)
            {
                self.error(
                    "P202",
                    format!("Field `{name}` is immutable."),
                    &target.span,
                );
            }
        }
    }

    fn returns_error(&self, actual: &Type) -> bool {
        matches!(actual, Type::Result(ok, _) if **ok == Type::Never)
            && self.context.as_ref().is_some_and(|context| {
                !matches!(context.signature.returns, Type::Result(..) | Type::Unknown)
            })
    }

    pub(crate) fn check_return(&mut self, expression: &Expr, actual: &Type) {
        if self.has_local_captures(actual) {
            self.error(
                "P203",
                "A capturing callable cannot outlive its local owners.",
                &expression.span,
            );
        }
        if self.carries_task(actual)
            && !self
                .context
                .as_ref()
                .is_some_and(|context| context.forwarding_lifecycle)
        {
            self.error(
                "P206",
                "A task handle cannot escape its task group. Use `scope` to wait for the task before returning.",
                &expression.span,
            );
            return;
        }
        if let Some((_, binding)) = self.place(expression) {
            if binding.borrowed && !self.is_copy(actual) || !binding.captures.is_empty() {
                self.error(
                    "P203",
                    "A borrowed value or capturing closure cannot outlive its owner.",
                    &expression.span,
                );
            }
        }
        if let ExprKind::Lambda {
            body, parameters, ..
        } = &expression.kind
        {
            let parameters = parameters
                .iter()
                .map(|parameter| &parameter.name)
                .collect::<BTreeSet<_>>();
            if flow::names(&body.statements)
                .iter()
                .filter(|name| !parameters.contains(name))
                .filter_map(|name| self.environment.get(name))
                .any(|binding| !self.is_copy(&binding.ty))
            {
                self.error(
                    "P203",
                    "A returned closure cannot retain a borrowed local capture.",
                    &expression.span,
                );
            }
        }
        let Some(context) = &self.context else {
            return;
        };
        if context.signature.returns == Type::Unknown {
            let inferred = context
                .inferred_return
                .clone()
                .map(|old| self.join_types(&old, actual, &expression.span))
                .unwrap_or_else(|| actual.clone());
            self.context.as_mut().unwrap().inferred_return = Some(inferred);
            return;
        }
        let expected = context.signature.returns.clone();
        if !matches!(expected, Type::Result(_, _))
            && let Type::Result(ok, error) = actual
        {
            self.expect(&expected, ok, expression);
            self.propagate_errors(error, &expression.span);
        } else {
            self.expect(&expected, actual, expression);
        }
    }

    fn check_class(&mut self, class: &ClassDecl, span: &Span) {
        let canonical = format!("{}.{}", self.module, class.name);
        if !self.emit
            && class.constructor.is_none()
            && class.fields.iter().all(|field| field.default.is_none())
        {
            // A bodyless constructor has no captures to infer. A previous
            // revision may have had a body, so invalidate its cached summary.
            self.function_captures.remove(&canonical);
            return;
        }
        let before = self.environment.clone();
        self.environment.pending_results.clear();
        self.environment.unobserved.clear();
        self.environment.moved.clear();
        self.environment.definitely_moved.clear();
        self.environment.loans.clear();
        let before_context = self.context.take();
        let mut signature = self.result.functions[&canonical].clone();
        let mut body_signature = signature.clone();
        body_signature.returns = Type::Unit;
        self.context = Some(FunctionContext {
            signature: body_signature,
            first_local: self.next_identity,
            exported: class.exported,
            observed_uses: BTreeSet::new(),
            observed_fails: BTreeSet::new(),
            dependencies: BTreeSet::new(),
            captures: BTreeMap::new(),
            inferred_return: None,
            inferred_contracts: BTreeSet::new(),
            forwarding_lifecycle: false,
        });
        self.generics = class.type_parameters.iter().cloned().collect();
        let owners = self.unfinished_owners.len();
        for field in &class.fields {
            if let Some(default) = &field.default {
                let ty = self.owned_expression(default);
                self.hold_owner(&ty);
                let expected = self.fields[&canonical][&field.name].0.clone();
                self.expect(&expected, &ty, default);
            }
        }
        if let Some(constructor) = &class.constructor {
            self.environment.scopes.push(BTreeMap::new());
            for (parameter, declaration) in signature.parameters.iter().zip(&constructor.parameters)
            {
                if let Some(default) = &declaration.default {
                    let actual = self.owned_expression(default);
                    self.expect(&parameter.ty, &actual, default);
                }
                if !class.is_struct
                    && self.linear_type(&parameter.ty)
                    && parameter.mode != Ownership::Take
                    && !contains_type_variable(&parameter.ty)
                {
                    self.error(
                        "P203",
                        format!(
                            "Constructor field `{}` is linear and requires take.",
                            parameter.name
                        ),
                        &constructor.span,
                    );
                }
                let mut binding =
                    self.make_binding(parameter.ty.clone(), parameter.mode == Ownership::Mut);
                if class.is_struct {
                    binding.permission = Ownership::Ref;
                }
                self.environment.insert(parameter.name.clone(), binding);
            }
            let mut receiver = self.make_binding(
                Type::Named(
                    canonical.clone(),
                    class
                        .type_parameters
                        .iter()
                        .cloned()
                        .map(Type::Variable)
                        .collect(),
                ),
                true,
            );
            receiver.permission = Ownership::Mut;
            self.environment.insert("self".into(), receiver);
            if let Some(body) = &constructor.body {
                self.check_statements(&body.statements, &body.span, true, false, Some(0));
            }
        }
        self.join_groups(0);
        if let Some(destructor) = &class.destructor
            && (!destructor.parameters.is_empty()
                || destructor
                    .return_type
                    .as_ref()
                    .is_some_and(|ty| ty.name != "Unit")
                || !destructor.fails.is_empty())
        {
            self.error(
                "P101",
                "A destructor takes no explicit parameters, returns Unit, and cannot fail.",
                span,
            );
        }
        self.unfinished_owners.truncate(owners);
        self.environment = before;
        if let Some(context) = self.context.take() {
            signature.call_contracts.extend(context.inferred_contracts);
            self.record_captures(&canonical, &mut signature, context.captures);
            if !class.exported {
                signature.uses.extend(context.observed_uses);
                signature.fails.extend(context.observed_fails);
                signature.fails.sort();
                signature.fails.dedup();
            }
            if self.emit {
                self.result
                    .dependencies
                    .insert(format!("body:{canonical}"), context.dependencies);
            }
            self.result.functions.insert(canonical, signature);
        }
        self.context = before_context;
        self.generics.clear();
    }

    fn check_state(&mut self, state: &StateDecl, span: &Span) {
        let machine = format!("{}.{}", self.module, state.name);
        let mut stages: BTreeMap<String, Vec<Type>> = BTreeMap::new();
        stages.insert(state.start.name.clone(), vec![]);
        let before = self.environment.clone();
        let emit = self.emit;
        self.emit = false;
        for _ in 0..=state.transitions.len() {
            let old = stages.clone();
            for transition in &state.transitions {
                self.environment = before.clone();
                self.environment.scopes.push(BTreeMap::new());
                for parameter in &transition.parameters {
                    let ty = self.parameter_type(parameter).ty;
                    let binding = self.make_binding(ty, false);
                    self.environment.insert(parameter.name.clone(), binding);
                }
                for (index, name) in transition.source.bindings.iter().enumerate() {
                    let ty = stages
                        .get(&transition.source.name)
                        .and_then(|types| types.get(index))
                        .cloned()
                        .unwrap_or(Type::Unknown);
                    let binding = self.make_binding(ty, false);
                    self.environment.insert(name.clone(), binding);
                }
                let fields = transition
                    .target
                    .arguments
                    .iter()
                    .map(|value| self.expression(value))
                    .collect::<Vec<_>>();
                if !fields.contains(&Type::Unknown) {
                    stages.insert(transition.target.name.clone(), fields);
                }
            }
            if old == stages {
                break;
            }
        }
        self.emit = emit;
        for transition in &state.transitions {
            self.environment = before.clone();
            self.environment.scopes.push(BTreeMap::new());
            for parameter in &transition.parameters {
                let ty = self.parameter_type(parameter).ty;
                if self.linear_type(&ty) && parameter.mode != Ownership::Take {
                    self.error(
                        "P203",
                        "A linear event payload requires a take parameter.",
                        &parameter.span,
                    );
                }
                let binding = self.make_binding(ty, false);
                self.environment.insert(parameter.name.clone(), binding);
            }
            for (index, name) in transition.source.bindings.iter().enumerate() {
                let ty = stages
                    .get(&transition.source.name)
                    .and_then(|types| types.get(index))
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let binding = self.make_binding(ty, false);
                self.environment.insert(name.clone(), binding);
            }
            if let Some(guard) = &transition.guard {
                let ty = self.expression(guard);
                self.expect(&Type::Bool, &ty, guard);
                let mut impure = false;
                flow::visit_expression(guard, &mut |expression| {
                    if let Some(function) = self
                        .result
                        .symbols
                        .get(&expression.id)
                        .and_then(|name| self.result.functions.get(name))
                    {
                        impure |= !function.uses.is_empty() || !function.fails.is_empty();
                    }
                });
                if impure {
                    self.error(
                        "P401",
                        "State guards must be pure and cannot fail.",
                        &guard.span,
                    );
                }
            }
            let fields = transition
                .target
                .arguments
                .iter()
                .map(|value| {
                    let ty = self.owned_expression(value);
                    if self.linear_type(&ty) {
                        self.access(value, Ownership::Take);
                    }
                    let mut impure = false;
                    flow::visit_expression(value, &mut |expression| {
                        if let Some(function) = self
                            .result
                            .symbols
                            .get(&expression.id)
                            .and_then(|name| self.result.functions.get(name))
                        {
                            impure |= !function.uses.is_empty() || !function.fails.is_empty();
                        }
                    });
                    if impure {
                        self.error(
                            "P401",
                            "State target expressions must be pure and cannot fail.",
                            &value.span,
                        );
                    }
                    ty
                })
                .collect::<Vec<_>>();
            if self.has_capturing_destructors {
                // Payloads not transferred into the next stage are dropped by the event.
                let drops = self.local_destructors(before.scopes.len(), None);
                let event = format!("{machine}.{}", transition.event);
                if let Some(signature) = self.result.functions.get_mut(&event) {
                    signature.call_contracts.extend(drops);
                }
            }
            if let Some(old) = stages.insert(transition.target.name.clone(), fields.clone())
                && old != fields
                && !old.contains(&Type::Unknown)
                && !fields.contains(&Type::Unknown)
            {
                self.error(
                    "P401",
                    "All transitions into a stage must agree on its payload types.",
                    &transition.span,
                );
            }
            let dependencies = self.dependencies_in_transition(transition);
            self.result
                .dependencies
                .entry(format!("body:{machine}"))
                .or_default()
                .extend(dependencies);
        }
        for transition in &state.transitions {
            if !stages.contains_key(&transition.source.name) {
                self.error(
                    "P401",
                    format!("Unknown source stage `{}`.", transition.source.name),
                    &transition.span,
                );
            }
            if stages
                .get(&transition.source.name)
                .is_some_and(|types| types.len() != transition.source.bindings.len())
            {
                self.error(
                    "P401",
                    "State pattern payload count does not match the stage.",
                    &transition.span,
                );
            }
        }
        if !state.start.arguments.is_empty() {
            self.error(
                "P401",
                "The initial stage must not require an event payload.",
                span,
            );
        }
        self.state_fields.insert(machine, stages);
        self.environment = before;
    }

    fn dependencies_in_transition(&self, transition: &Transition) -> BTreeSet<String> {
        let mut dependencies = BTreeSet::new();
        if let Some(guard) = &transition.guard {
            flow::visit_expression(guard, &mut |expression| {
                if let Some(name) = self.result.symbols.get(&expression.id)
                    && self.result.functions.contains_key(name)
                {
                    dependencies.insert(format!("body:{name}"));
                }
            });
        }
        dependencies
    }

    fn check_model(&mut self, model: &ModelDecl, span: &Span) {
        let Some(machine) = self.canonical(&model.state) else {
            self.error(
                "P400",
                format!("Unknown model state `{}`.", model.state),
                span,
            );
            return;
        };
        let Some(Definition {
            kind: DefinitionKind::State(state),
            ..
        }) = self.definitions.get(&machine).cloned()
        else {
            self.error("P400", "A model must target a state machine.", span);
            return;
        };
        let mut dependencies = BTreeSet::from([format!("body:{machine}")]);
        let before = self.environment.clone();
        for property in &model.properties {
            self.environment = before.clone();
            self.environment.scopes.push(BTreeMap::new());
            if property.kind != "always" {
                self.error(
                    "P400",
                    format!("Unsupported model property `{}`.", property.kind),
                    &property.span,
                );
            }
            flow::visit_expression(&property.predicate, &mut |expression| {
                if let Some(path) = expression_path(expression) {
                    if let Some(canonical) = self.canonical(&path) {
                        if self.result.functions.contains_key(&canonical) {
                            dependencies.insert(format!("body:{canonical}"));
                        }
                        self.result.symbols.insert(expression.id, canonical);
                    } else if state.transitions.iter().any(|transition| {
                        transition.target.name == path || transition.source.name == path
                    }) || path == state.start.name
                    {
                        self.result
                            .symbols
                            .insert(expression.id, format!("{machine}.{path}"));
                    }
                }
            });
            let mut stage_calls = vec![];
            flow::visit_expression(&property.predicate, &mut |expression| {
                if let ExprKind::Call {
                    callee, arguments, ..
                } = &expression.kind
                    && let ExprKind::Name(name) = &callee.kind
                    && let Some(types) = self
                        .state_fields
                        .get(&machine)
                        .and_then(|stages| stages.get(name))
                        .cloned()
                {
                    stage_calls.push((name.clone(), types, arguments.clone()));
                }
            });
            for (name, fields, arguments) in stage_calls {
                let mut function = signature(Type::Bool);
                for (index, ty) in fields.iter().enumerate() {
                    function.parameters.push(ParameterType {
                        name: format!("field{index}"),
                        ty: ty.clone(),
                        mode: Ownership::Ref,
                    });
                    if let Some(Argument {
                        value:
                            Expr {
                                kind: ExprKind::Name(binding_name),
                                ..
                            },
                        ..
                    }) = arguments.get(index)
                    {
                        let binding = self.make_binding(ty.clone(), false);
                        self.environment.insert(binding_name.clone(), binding);
                    }
                }
                let mut binding = self.make_binding(Type::Function(Box::new(function)), false);
                binding.global = Some(format!("{machine}.{name}"));
                self.environment.insert(name, binding);
            }
            let ty = self.expression(&property.predicate);
            self.expect(&Type::Bool, &ty, &property.predicate);
        }
        self.environment = before;
        self.result.dependencies.insert(
            format!("proof:{}.{}", self.module, model.name),
            dependencies,
        );
    }
}
