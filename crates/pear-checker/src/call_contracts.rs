use crate::*;
use declarations::substitute;
use pear_runtime::BuiltinBound;

pub(crate) const THREAD: &str = "pear.runtime.concurrency.thread";
pub(crate) const JOIN: &str = "pear.runtime.concurrency.join";

impl Checker {
    fn contract_bounds(&self, name: &str) -> BTreeMap<String, BTreeSet<BuiltinBound>> {
        if let Some(encoded) = name.strip_prefix("$bound:")
            && let Some((bound, variable)) = encoded.split_once(':')
        {
            let bound = match bound {
                "Numeric" => BuiltinBound::Numeric,
                "Ordered" => BuiltinBound::Ordered,
                "Copyable" => BuiltinBound::Copyable,
                _ => return BTreeMap::new(),
            };
            return BTreeMap::from([(variable.into(), BTreeSet::from([bound]))]);
        }
        self.builtin_bounds.get(name).cloned().unwrap_or_default()
    }

    fn require_bound(
        &mut self,
        ty: &Type,
        bound: BuiltinBound,
        variable: &str,
        callee: Option<&str>,
        span: &Span,
    ) {
        if let Type::Variable(variable) = ty
            && let Some(context) = &mut self.context
            && context.signature.type_parameters.contains(variable)
        {
            context
                .inferred_contracts
                .insert(format!("$bound:{bound:?}:{variable}"));
            return;
        }
        if bound == BuiltinBound::Copyable {
            let members = match ty {
                Type::Named(name, arguments) if ["List", "Set", "Map"].contains(&name.as_str()) => {
                    arguments.clone()
                }
                Type::Tuple(arguments) => arguments.clone(),
                Type::Result(ok, error) => vec![*ok.clone(), *error.clone()],
                _ => vec![],
            };
            if !members.is_empty() {
                for member in members {
                    self.require_bound(&member, bound, variable, callee, span);
                }
                return;
            }
        }
        let base = self.base_type(ty);
        let valid = match bound {
            BuiltinBound::Numeric => base.is_numeric(),
            BuiltinBound::Ordered => {
                base.is_numeric() || matches!(base, Type::String | Type::Bytes)
            }
            BuiltinBound::Copyable => !self.linear_type(ty),
        };
        if !valid {
            let subject = callee.map_or_else(|| "This call".into(), |name| format!("`{name}`"));
            self.error(
                "P101",
                format!("{subject} requires {variable} to be {bound:?}; found {ty}."),
                span,
            );
        }
    }

    /// Only a whole-body, parameter-for-parameter delegate can transfer the
    /// caller's task group. Arbitrary functions cannot return local task handles.
    pub(crate) fn forwarded_lifecycle(
        &self,
        function: &FunctionDecl,
        signature: &FunctionType,
    ) -> BTreeSet<String> {
        let Some(body) = &function.body else {
            return BTreeSet::new();
        };
        let [statement] = body.statements.as_slice() else {
            return BTreeSet::new();
        };
        let expression = match &statement.kind {
            StmtKind::Expression(expression) | StmtKind::Return(Some(expression)) => expression,
            _ => return BTreeSet::new(),
        };
        let expression = match &expression.kind {
            ExprKind::Try(value) => value.as_ref(),
            _ => expression,
        };
        let ExprKind::Call {
            callee,
            arguments,
            type_arguments,
        } = &expression.kind
        else {
            return BTreeSet::new();
        };
        let Some(target) = expression_path(callee)
            .and_then(|path| self.canonical(&path))
            .and_then(|name| self.result.functions.get(&name))
        else {
            return BTreeSet::new();
        };
        if !(target.call_contracts.contains(THREAD) || target.call_contracts.contains(JOIN))
            || !type_arguments.is_empty()
            || target.type_parameters.len() != signature.type_parameters.len()
            || arguments.len() != signature.parameters.len()
        {
            return BTreeSet::new();
        }
        let substitutions = target
            .type_parameters
            .iter()
            .cloned()
            .zip(
                signature
                    .type_parameters
                    .iter()
                    .cloned()
                    .map(Type::Variable),
            )
            .collect();
        let Type::Function(target) =
            substitute(&Type::Function(Box::new(target.clone())), &substitutions)
        else {
            unreachable!()
        };
        if target.returns != signature.returns
            || target.parameters.len() != signature.parameters.len()
            || !target.parameters.iter().zip(&signature.parameters).zip(arguments).all(
                |((target, parameter), argument)| {
                    target.ty == parameter.ty && target.mode == parameter.mode
                        && argument.mode == parameter.mode && argument.label.is_none()
                        && matches!(&argument.value.kind, ExprKind::Name(name) if *name == parameter.name)
                },
            )
        {
            return BTreeSet::new();
        }
        target
            .call_contracts
            .intersection(&BTreeSet::from([THREAD.into(), JOIN.into()]))
            .cloned()
            .collect()
    }

    pub(crate) fn check_provider(&mut self, effect: &str, ty: &Type, provider: &Expr) {
        if *ty == Type::named("Replay") || *ty == Type::Unknown {
            return;
        }
        let Type::Named(name, arguments) = ty else {
            self.error(
                "P300",
                "An effect provider must be a class instance or Replay.",
                &provider.span,
            );
            return;
        };
        let Some(Definition {
            kind: DefinitionKind::Class(class),
            ..
        }) = self.definitions.get(name)
        else {
            self.error(
                "P300",
                "An effect provider must be a class instance or Replay.",
                &provider.span,
            );
            return;
        };
        let substitutions = class
            .type_parameters
            .iter()
            .cloned()
            .zip(arguments.iter().cloned())
            .collect::<BTreeMap<_, _>>();
        for (operation, required) in self.effects[effect].clone() {
            let implementation = format!("{name}.{operation}");
            let target = format!("{effect}.{operation}");
            self.dependency(&implementation);
            self.dependency(&target);
            let Some(function) = self.result.functions.get(&implementation).cloned() else {
                self.error(
                    "P300",
                    format!("Provider {name} is missing operation `{operation}`."),
                    &provider.span,
                );
                continue;
            };
            let mut substitutions = substitutions.clone();
            for (actual, expected) in function
                .type_parameters
                .iter()
                .zip(&required.type_parameters)
            {
                substitutions.insert(actual.clone(), Type::Variable(expected.clone()));
            }
            let mut actual = function;
            if !substitutions.is_empty() {
                let Type::Function(specialized) =
                    substitute(&Type::Function(Box::new(actual)), &substitutions)
                else {
                    unreachable!()
                };
                actual = *specialized;
            }
            let parameters = &actual.parameters[1..];
            if actual.type_parameters.len() != required.type_parameters.len()
                || parameters.len() != required.parameters.len()
                || !parameters
                    .iter()
                    .zip(&required.parameters)
                    .all(|(actual, expected)| {
                        actual.mode == expected.mode && actual.ty == expected.ty
                    })
                || if contains_type_variable(&required.returns) {
                    required.returns != actual.returns
                } else {
                    !self.compatible(&required.returns, &actual.returns)
                }
                || !actual.fails.iter().all(|error| {
                    required.fails.iter().any(|allowed| {
                        if contains_type_variable(allowed) {
                            allowed == error
                        } else {
                            self.compatible(allowed, error)
                        }
                    })
                })
            {
                self.error("P300", format!("Provider operation `{implementation}` does not conform to `{effect}.{operation}` (parameters, ownership, result, or errors)."), &provider.span);
            }
            let mut contracts = self.instantiated_drops(&actual, &substitutions);
            if actual.call_contracts.contains(&implementation) || !actual.uses.is_empty() {
                contracts.insert(implementation);
            }
            if !contracts.is_empty() {
                // A direct call uses the lexical provider. A caller outside this
                // block can dispatch to any implementation of this operation.
                self.result
                    .functions
                    .get_mut(&target)
                    .unwrap()
                    .call_contracts
                    .extend(contracts.iter().cloned());
                self.provided_effects
                    .get_mut(effect)
                    .unwrap()
                    .insert(operation, contracts);
            }
            self.observe_effects(&actual.uses, &provider.span);
        }
    }

    pub(crate) fn widen_numeric_arguments(
        &self,
        name: Option<&str>,
        substitutions: &mut BTreeMap<String, Type>,
    ) {
        if let Some(name) = name {
            let bounds = self.contract_bounds(name);
            for (variable, bounds) in bounds {
                if bounds.contains(&BuiltinBound::Numeric)
                    && let Some(ty) = substitutions.get_mut(&variable)
                {
                    *ty = self.base_type(ty);
                }
            }
        }
    }

    pub(crate) fn check_builtin_bounds(
        &mut self,
        name: Option<&str>,
        callee: Option<&str>,
        substitutions: &BTreeMap<String, Type>,
        arguments: &[Argument],
        span: &Span,
    ) {
        let Some(name) = name else { return };
        for (variable, bounds) in self.contract_bounds(name) {
            let Some(ty) = substitutions.get(&variable) else {
                continue;
            };
            for bound in bounds {
                self.require_bound(ty, bound, &variable, callee, span);
            }
        }
        let collection_contract = match name {
            "len" => Some(("T", None)),
            "pear.runtime.data.contains" => Some(("T", Some("K"))),
            _ => name
                .strip_prefix("$contains:")
                .and_then(|pair| pair.split_once(':'))
                .map(|(collection, key)| (collection, Some(key)))
                .or_else(|| {
                    name.strip_prefix("$length:")
                        .map(|collection| (collection, None))
                }),
        };
        if let Some((variable, key_variable)) = collection_contract {
            let Some(collection) = substitutions.get(variable) else {
                return;
            };
            if let Type::Variable(variable) = collection
                && let Some(context) = &mut self.context
                && context.signature.type_parameters.contains(variable)
            {
                if let Some(key_variable) = key_variable {
                    if let Some(Type::Variable(key)) = substitutions.get(key_variable) {
                        context
                            .inferred_contracts
                            .insert(format!("$contains:{variable}:{key}"));
                    } else {
                        self.error("P101", "Generic membership needs a generic key type.", span);
                    }
                } else {
                    context
                        .inferred_contracts
                        .insert(format!("$length:{variable}"));
                }
                return;
            }
            let key = match collection {
                Type::Named(name, arguments) if ["List", "Set", "Map"].contains(&name.as_str()) => {
                    arguments.first().cloned()
                }
                Type::String => Some(Type::String),
                Type::Bytes if key_variable.is_none() => Some(Type::Nat),
                Type::Tuple(_) if key_variable.is_none() => Some(Type::Unit),
                _ => None,
            };
            if let Some(key) = key {
                if let Some(key_variable) = key_variable
                    && let Some(actual) = substitutions.get(key_variable)
                {
                    if let Some(argument) = arguments
                        .iter()
                        .find(|argument| self.result.types.get(&argument.value.id) == Some(actual))
                    {
                        self.expect(&key, actual, &argument.value);
                    } else if !self.compatible(&key, actual) {
                        self.error(
                            "P101",
                            format!("Expected collection key {key}; found {actual}."),
                            span,
                        );
                    }
                }
            } else {
                let subject = callee.map_or_else(|| "This call".into(), |name| format!("`{name}`"));
                self.error(
                    "P101",
                    format!(
                        "{subject} requires a supported collection or string; found {collection}."
                    ),
                    span,
                );
            }
        }
    }

    pub(crate) fn task_identity(&self, expression: &Expr) -> Option<u64> {
        match &expression.kind {
            ExprKind::Spawn(_) | ExprKind::Async(_) => Some(expression.id.0),
            ExprKind::If { .. } | ExprKind::Match { .. }
                if self.task_choices.contains_key(&expression.id.0) =>
            {
                Some(expression.id.0)
            }
            ExprKind::Call { callee, .. } if matches!(self.result.types.get(&callee.id), Some(Type::Function(function)) if function.call_contracts.contains(THREAD)) => {
                Some(expression.id.0)
            }
            ExprKind::Try(value) => self.task_identity(value),
            _ => self.place(expression).and_then(|(_, binding)| binding.task),
        }
    }

    fn selected_tasks(&self, task: u64) -> BTreeSet<u64> {
        self.task_choices
            .get(&task)
            .cloned()
            .unwrap_or_else(|| BTreeSet::from([task]))
    }

    // Awaiting a branch result observes a task only if every path on
    // which that task remains live also returns its handle.
    pub(crate) fn record_task_choice(
        &mut self,
        id: u64,
        branches: &[Environment],
        handles: &[Option<u64>],
    ) {
        let choices = handles
            .iter()
            .map(|handle| {
                handle
                    .map(|task| self.selected_tasks(task))
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>();
        let mut selected = choices.iter().flatten().copied().collect::<BTreeSet<_>>();
        for (branch, choice) in branches.iter().zip(&choices) {
            selected.retain(|task| {
                choice.contains(task)
                    || (!branch.unobserved.contains_key(task)
                        && !branch.loans.iter().any(|loan| loan.task == Some(*task)))
            });
        }
        self.task_choices.insert(id, selected);
    }

    pub(crate) fn finish_task(&mut self, value: &Expr) {
        let Some(handle) = self.task_identity(value) else {
            return;
        };
        for task in self.selected_tasks(handle) {
            self.environment.unobserved.remove(&task);
            if let Some(next) = self.spawning {
                for loan in &mut self.environment.loans {
                    if loan.task == Some(task) {
                        loan.task = Some(next);
                    }
                }
            } else {
                self.environment
                    .loans
                    .retain(|loan| loan.task != Some(task));
            }
        }
    }

    // Depth zero is the implicit group. A loop exit only joins written
    // scopes inside the loop; a function exit joins all its groups.
    pub(crate) fn join_groups(&mut self, depth: usize) {
        let exits = |task: &u64| {
            self.task_groups
                .get(task)
                .is_some_and(|group| *group >= depth)
        };
        self.environment
            .loans
            .retain(|loan| !loan.task.as_ref().is_some_and(exits));
        let pending = self
            .environment
            .unobserved
            .keys()
            .copied()
            .filter(exits)
            .collect::<Vec<_>>();
        for task in pending {
            let errors = self.environment.unobserved.remove(&task).unwrap();
            self.propagate_errors(&errors, &self.async_sites[&task].clone());
        }
    }

    pub(crate) fn callable_local_captures(&self, ty: &Type) -> Vec<ownership::Place> {
        match ty {
            Type::Function(function) => function
                .call_contracts
                .iter()
                .filter_map(|contract| self.closure_captures.get(contract))
                .flatten()
                .cloned()
                .collect(),
            Type::Named(_, arguments) | Type::Tuple(arguments) => arguments
                .iter()
                .flat_map(|ty| self.callable_local_captures(ty))
                .collect(),
            Type::Result(ok, error) => [ok.as_ref(), error.as_ref()]
                .into_iter()
                .flat_map(|ty| self.callable_local_captures(ty))
                .collect(),
            _ => vec![],
        }
    }

    pub(crate) fn has_local_captures(&self, ty: &Type) -> bool {
        let globals = self
            .globals
            .values()
            .flat_map(|environment| environment.scopes.iter())
            .chain(self.environment.scopes.iter())
            .flat_map(|scope| scope.values())
            .filter(|binding| binding.global.is_some())
            .map(|binding| binding.place.root)
            .collect::<BTreeSet<_>>();
        self.callable_local_captures(ty)
            .iter()
            .any(|place| !globals.contains(&place.root))
    }
}
