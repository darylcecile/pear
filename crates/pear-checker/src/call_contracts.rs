use crate::*;
use declarations::substitute;
use pear_runtime::BuiltinBound;

impl Checker {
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
            self.dependency(&implementation);
            self.dependency(&format!("{effect}.{operation}"));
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
            let Type::Function(actual) =
                substitute(&Type::Function(Box::new(function)), &substitutions)
            else {
                unreachable!()
            };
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
            self.observe_effects(&actual.uses, &provider.span);
        }
    }

    pub(crate) fn widen_numeric_arguments(
        &self,
        name: Option<&str>,
        substitutions: &mut BTreeMap<String, Type>,
    ) {
        if let Some(bounds) = name.and_then(|name| self.builtin_bounds.get(name)) {
            for (variable, bounds) in bounds {
                if bounds.contains(&BuiltinBound::Numeric)
                    && let Some(ty) = substitutions.get_mut(variable)
                {
                    *ty = self.base_type(ty);
                }
            }
        }
    }

    pub(crate) fn check_builtin_bounds(
        &mut self,
        name: Option<&str>,
        substitutions: &BTreeMap<String, Type>,
        arguments: &[Argument],
        span: &Span,
    ) {
        let Some(name) = name else { return };
        for (variable, bounds) in self.builtin_bounds.get(name).cloned().unwrap_or_default() {
            let Some(ty) = substitutions.get(&variable) else {
                continue;
            };
            let base = self.base_type(ty);
            for bound in bounds {
                let valid = match bound {
                    BuiltinBound::Numeric => base.is_numeric(),
                    BuiltinBound::Ordered => {
                        base.is_numeric() || matches!(base, Type::String | Type::Bytes)
                    }
                    BuiltinBound::Copyable => !self.linear_type(ty),
                };
                if !valid {
                    self.error(
                        "P101",
                        format!("`{name}` requires {variable} to be {bound:?}; found {ty}."),
                        span,
                    );
                }
            }
        }
        if name == "len" || name == "std.data.contains" {
            let Some(collection) = substitutions.get("T") else {
                return;
            };
            let key = match collection {
                Type::Named(name, arguments) if ["List", "Set", "Map"].contains(&name.as_str()) => {
                    arguments.first().cloned()
                }
                Type::String => Some(Type::String),
                Type::Bytes if name == "len" => Some(Type::Nat),
                Type::Tuple(_) if name == "len" => Some(Type::Unit),
                _ => None,
            };
            if let Some(key) = key {
                if name == "std.data.contains"
                    && let Some(argument) =
                        arguments.iter().enumerate().find_map(|(index, argument)| {
                            argument
                                .label
                                .as_deref()
                                .map_or(index == 1, |label| label == "key")
                                .then_some(argument)
                        })
                {
                    let actual = self.result.types[&argument.value.id].clone();
                    self.expect(&key, &actual, &argument.value);
                }
            } else {
                self.error(
                    "P101",
                    format!(
                        "`{name}` requires a supported collection or string; found {collection}."
                    ),
                    span,
                );
            }
        }
    }

    pub(crate) fn task_identity(&self, expression: &Expr) -> Option<u64> {
        match &expression.kind {
            ExprKind::Spawn(_) => Some(expression.id.0),
            ExprKind::Call { callee, .. } if matches!(self.result.types.get(&callee.id), Some(Type::Function(function)) if function.call_contracts.contains("std.concurrency.thread")) => {
                Some(expression.id.0)
            }
            ExprKind::Try(value) => self.task_identity(value),
            _ => self.place(expression).and_then(|(_, binding)| binding.task),
        }
    }

    pub(crate) fn finish_task(&mut self, value: &Expr) {
        if let Some(task) = self.task_identity(value) {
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
