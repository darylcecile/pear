use crate::*;
use declarations::{substitute, type_name};
use ownership::Loan;

impl Checker {
    pub(crate) fn expression(&mut self, expression: &Expr) -> Type {
        let ty = self.owned_expression(expression);
        if self.has_capturing_destructors {
            let drops = self.destructors(&ty);
            if !drops.is_empty() && self.place(expression).is_none() {
                self.check_drop(drops, &expression.span);
            }
        }
        ty
    }

    // An owned input transfers its temporaries into the new owner instead of dropping them.
    pub(crate) fn owned_expression(&mut self, expression: &Expr) -> Type {
        let ty = self.check_expression(expression);
        if !matches!(expression.kind, ExprKind::Name(_))
            && let Some(diagnostic) = self.result_obligation(expression, &ty)
        {
            self.result.diagnostics.push(diagnostic);
        }
        ty
    }

    // Until its enclosing call or literal completes, an input belongs to
    // neither the source binding nor the result. An early exit releases it.
    pub(crate) fn hold_owner(&mut self, ty: &Type) {
        if self.has_capturing_destructors {
            self.unfinished_owners.extend(self.destructors(ty));
        }
    }

    // Only these callers handle the Result or transfer it to another checked position.
    pub(crate) fn result_expression(&mut self, expression: &Expr) -> Type {
        let ty = self.check_expression(expression);
        if !self.environment.pending_results.is_empty()
            && matches!(ty, Type::Result(..))
            && let Some((_, binding)) = self.place(expression)
            && self
                .environment
                .pending_results
                .remove(&binding.identity)
                .is_some()
        {
            self.awaited_results.insert(expression.id);
        }
        ty
    }

    fn check_expression(&mut self, expression: &Expr) -> Type {
        let owners = self.unfinished_owners.len();
        let ty = match &expression.kind {
            ExprKind::ViewBlock(_) => {
                self.error(
                    "P699",
                    "Internal error: view block reached checking before lowering.",
                    &expression.span,
                );
                Type::Unknown
            }
            ExprKind::Literal(literal) => match literal {
                Literal::Unit => Type::Unit,
                Literal::Bool(_) => Type::Bool,
                Literal::Int(value) if *value < 0 => Type::Int,
                Literal::Int(_) | Literal::Nat(_) => Type::Nat,
                Literal::Float(value) => {
                    if !value.is_finite() {
                        self.error("P101", "Float literals must be finite.", &expression.span);
                    }
                    Type::Float
                }
                Literal::String(_) => Type::String,
            },
            ExprKind::Name(name) => self.name(expression, name),
            ExprKind::Tuple(items) => {
                let types = items
                    .iter()
                    .map(|item| {
                        let ty = self.owned_expression(item);
                        self.check_owned_input(item, &ty);
                        ty
                    })
                    .collect();
                views::recheck_row_operands(self, items.iter());
                Type::Tuple(types)
            }
            ExprKind::List(items) | ExprKind::Set(items) => {
                let name = if matches!(expression.kind, ExprKind::List(_)) {
                    "List"
                } else {
                    "Set"
                };
                let ty = self.collection_element(items.iter(), expression.id);
                views::recheck_row_operands(self, items.iter());
                Type::Named(name.into(), vec![ty])
            }
            ExprKind::Map(items) => {
                let (mut keys, mut values) = (Type::Never, Type::Never);
                for (key, value) in items {
                    keys = self.collection_item(key, keys, expression.id);
                    values = self.collection_item(value, values, expression.id);
                }
                views::recheck_row_operands(self, items.iter().flat_map(|(k, v)| [k, v]));
                Type::Named("Map".into(), vec![keys, values])
            }
            ExprKind::Unary { operator, operand } => self.unary(expression, operator, operand),
            ExprKind::Binary {
                left,
                operator,
                right,
            } => {
                let left_ty = self.expression(left);
                let before = self.environment.clone();
                let right_ty = self.expression(right);
                if ["and", "or", "implies"].contains(&operator.as_str()) {
                    let after = self.environment.clone();
                    self.environment = before.clone();
                    self.environment.join(&[before, after]);
                } else {
                    views::recheck_row_place(self, left);
                }
                self.binary(expression, left, &left_ty, operator, right, &right_ty)
            }
            ExprKind::CompareChain {
                operands,
                operators,
            } => {
                if operands.len() != operators.len() + 1 || operators.is_empty() {
                    self.error("P101", "Malformed comparison chain.", &expression.span);
                }
                let mut exits = Vec::new();
                let types = operands
                    .iter()
                    .enumerate()
                    .map(|(i, operand)| {
                        // A failed comparison skips all remaining operands, including awaits.
                        if i > 1 {
                            exits.push(self.environment.clone());
                        }
                        let ty = self.expression(operand);
                        if i > 0 {
                            views::recheck_row_place(self, &operands[i - 1]);
                        }
                        ty
                    })
                    .collect::<Vec<_>>();
                if !exits.is_empty() {
                    exits.push(self.environment.clone());
                    self.environment.join(&exits);
                }
                for (index, operator) in operators.iter().enumerate() {
                    if let (Some(left), Some(right)) =
                        (operands.get(index), operands.get(index + 1))
                    {
                        self.binary(
                            expression,
                            left,
                            &types[index],
                            operator,
                            right,
                            &types[index + 1],
                        );
                    }
                }
                Type::Bool
            }
            ExprKind::Call {
                callee,
                arguments,
                type_arguments,
            } => self.call(expression, callee, arguments, type_arguments),
            ExprKind::Member { value, name } => self.member(expression, value, name, true),
            ExprKind::Index { value, index } => self.index(expression, value, index, true),
            ExprKind::With { value, fields } => {
                let ty = self.expression(value);
                if self.has_ui
                    && self.module != "std.ui"
                    && views::opaque_ui_type(&type_name(&self.base_type(&ty)))
                {
                    self.error(
                        "P618",
                        "This UI value has private fields. Use `ui.set` to change a signal.",
                        &expression.span,
                    );
                }
                if self.any_resource(&ty, |resource| {
                    !matches!(resource, Resource::Destructor(_) | Resource::Task)
                }) {
                    self.error(
                        "P203",
                        "With cannot make an independent copy of a resource field.",
                        &value.span,
                    );
                }
                let known = self.fields.get(&type_name(&ty)).cloned();
                let mut seen = BTreeSet::new();
                for (name, value) in fields {
                    let actual = self.owned_expression(value);
                    self.hold_owner(&actual);
                    if !seen.insert(name) {
                        self.error(
                            "P112",
                            format!("Duplicate with field `{name}`."),
                            &value.span,
                        );
                    }
                    match known.as_ref().and_then(|fields| fields.get(name)) {
                        Some((expected, _)) => {
                            self.expect(expected, &actual, value);
                        }
                        None => {
                            self.error("P100", format!("No field `{name}` on {ty}."), &value.span)
                        }
                    }
                }
                if known.is_none() {
                    self.error("P101", "With requires a class object.", &expression.span);
                }
                views::recheck_row_operands(
                    self,
                    std::iter::once(value.as_ref()).chain(fields.iter().map(|(_, v)| v)),
                );
                ty
            }
            ExprKind::Try(value) => {
                let ty = self.result_expression(value);
                if let Type::Result(ok, errors) = ty {
                    if self.linear_type(&ok) || self.linear_type(&errors) {
                        self.access(value, Ownership::Take);
                    }
                    self.propagate_errors(&errors, &expression.span);
                    if self.has_capturing_destructors && *errors != Type::Never {
                        // Only the error edge leaves the function. Keep its captures, not its moves.
                        let success = self.environment.clone();
                        self.drop_on_exit(0, 0, None, &expression.span);
                        self.environment = success;
                    }
                    *ok
                } else {
                    self.error("P101", "Try requires a Result value.", &expression.span);
                    Type::Unknown
                }
            }
            ExprKind::Async(value) | ExprKind::Spawn(value) => {
                let asynchronous = matches!(expression.kind, ExprKind::Async(_));
                if !asynchronous && self.task_scopes.is_empty() {
                    self.error(
                        "P205",
                        "Spawn requires an active task scope.",
                        &expression.span,
                    );
                }
                if !matches!(value.kind, ExprKind::Call { .. }) {
                    if asynchronous {
                        let name = self.source_text(value);
                        self.error(
                            "P205",
                            format!("`async` requires a call. Use `async {name}()`."),
                            &expression.span,
                        );
                    } else {
                        self.error("P205", "Spawn requires a function call.", &value.span);
                    }
                }
                let task = expression.id.0;
                let old = self.spawning.replace(task);
                let depth = self.task_scopes.last().copied().unwrap_or(0);
                self.task_groups.insert(task, depth);
                if asynchronous {
                    self.async_sites.insert(task, expression.span.clone());
                }
                let result = if asynchronous {
                    self.check_expression(value)
                } else {
                    self.owned_expression(value)
                };
                self.spawning = old;
                Type::Task(Box::new(result))
            }
            ExprKind::Await(value) => {
                let ty = self.expression(value);
                self.finish_task(value);
                match ty {
                    Type::Task(result) => {
                        if self.linear_type(&result) {
                            self.access(value, Ownership::Take);
                        }
                        *result
                    }
                    _ => {
                        self.error("P101", "Await requires a task handle.", &expression.span);
                        Type::Unknown
                    }
                }
            }
            ExprKind::Match { value, arms } => self.match_expression(expression.id, value, arms),
            ExprKind::If {
                condition,
                then_block,
                else_block,
            } => {
                self.branch(
                    condition,
                    then_block,
                    else_block.as_ref(),
                    Some(expression.id),
                )
                .ty
            }
            ExprKind::Lambda {
                parameters,
                body,
                return_type,
            } => self.lambda(expression, parameters, body, return_type.as_ref()),
        };
        self.unfinished_owners.truncate(owners);
        if self.emit && matches!(&ty, Type::Result(_, errors) if **errors != Type::Never) {
            let awaited_tail = |block: &Block| {
                matches!(block.statements.last().map(|s| &s.kind),
                Some(StmtKind::Expression(value)) if self.awaited_results.contains(&value.id))
            };
            let awaited = match &expression.kind {
                ExprKind::Await(_) => true,
                ExprKind::If {
                    then_block,
                    else_block,
                    ..
                } => awaited_tail(then_block) || else_block.as_ref().is_some_and(awaited_tail),
                ExprKind::Match { arms, .. } => arms.iter().any(|arm| awaited_tail(&arm.body)),
                _ => false,
            };
            if awaited {
                self.awaited_results.insert(expression.id);
            }
        }
        self.result.types.insert(expression.id, ty.clone());
        ty
    }

    fn callable_type(&self, name: &str) -> Option<Type> {
        let function = self.result.functions.get(name)?;
        let declared = name
            .rsplit_once('.')
            .and_then(|(effect, op)| self.effects.get(effect)?.get(op));
        let mut signature = declared.unwrap_or(function).clone();
        // Provider choices belong to the call site, not to the type of a callback.
        if declared.is_some()
            && self.has_capturing_destructors
            && !signature.type_parameters.is_empty()
        {
            signature.call_contracts.extend(
                function
                    .call_contracts
                    .iter()
                    .filter(|target| target.starts_with("$drop:"))
                    .cloned(),
            );
        }
        Some(Type::Function(Box::new(signature)))
    }

    fn name(&mut self, expression: &Expr, name: &str) -> Type {
        if let Some(binding) = self.environment.get(name).cloned() {
            self.access(expression, Ownership::Ref);
            let resolved = if self
                .environment
                .get("self")
                .is_some_and(|receiver| receiver.place.root == binding.place.root)
                && name != "self"
                && !binding.place.projections.is_empty()
            {
                format!("self.{}", binding.place.projections.join("."))
            } else {
                binding.global.clone().unwrap_or_else(|| name.into())
            };
            self.symbol(expression, resolved);
            return binding.ty;
        }
        if let Some(canonical) = self.canonical(name) {
            self.visible(&canonical, &expression.span);
            self.symbol(expression, canonical.clone());
            self.dependency(&canonical);
            if let Some(function) = self.callable_type(&canonical) {
                return function;
            }
            if self.effects.contains_key(&canonical) {
                self.error(
                    "P101",
                    "An effect namespace is not a value.",
                    &expression.span,
                );
                return Type::Unknown;
            }
            if matches!(
                self.definitions
                    .get(&canonical)
                    .map(|definition| &definition.kind),
                Some(DefinitionKind::Alias(_))
            ) {
                self.error("P101", "A type alias is not a value.", &expression.span);
                return Type::Unknown;
            }
            if let Some(Definition { module, .. }) = self.definitions.get(&canonical)
                && let Some(binding) = self.globals.get(module).and_then(|environment| {
                    environment.get(canonical.rsplit('.').next().unwrap_or(name))
                })
            {
                let ty = binding.ty.clone();
                self.access(expression, Ownership::Ref);
                return ty;
            }
        }
        if let Some(module) = self
            .namespaces
            .get(&self.module)
            .and_then(|namespace| namespace.aliases.get(name))
            .cloned()
        {
            self.symbol(expression, module.clone());
            self.error(
                "P101",
                "A module namespace is not a value.",
                &expression.span,
            );
            return Type::Unknown;
        }
        self.error("P100", format!("Unknown name `{name}`."), &expression.span);
        Type::Unknown
    }

    fn collection_element<'a>(
        &mut self,
        items: impl Iterator<Item = &'a Expr>,
        literal: NodeId,
    ) -> Type {
        items.fold(Type::Never, |element, item| {
            self.collection_item(item, element, literal)
        })
    }

    fn collection_item(&mut self, item: &Expr, element: Type, literal: NodeId) -> Type {
        let ty = self.owned_expression(item);
        self.check_owned_input(item, &ty);
        let diagnostics = self.result.diagnostics.len();
        let element = self.join_types(&element, &ty, &item.span);
        // A later expected type can validate fresh literal members individually.
        let errors = self.result.diagnostics.split_off(diagnostics);
        if !errors.is_empty() {
            self.literal_inference_errors
                .entry(literal)
                .or_default()
                .extend(errors);
        }
        element
    }

    pub(crate) fn join_types(&mut self, a: &Type, b: &Type, span: &Span) -> Type {
        if a == &Type::Never {
            return b.clone();
        }
        if b == &Type::Never {
            return a.clone();
        }
        if let (Type::Function(a), Type::Function(b)) = (a, b) {
            let contracts = a.call_contracts.union(&b.call_contracts).cloned().collect();
            let mut a = a.clone();
            let mut b = b.clone();
            a.call_contracts = contracts;
            b.call_contracts = a.call_contracts.clone();
            let (a, b) = (Type::Function(a), Type::Function(b));
            if self.compatible(&a, &b) {
                return a;
            }
            if self.compatible(&b, &a) {
                return b;
            }
        }
        if self.compatible(a, b) {
            return a.clone();
        }
        if self.compatible(b, a) {
            return b.clone();
        }
        if let (Type::Result(a, b), Type::Result(c, d)) = (a, b) {
            return Type::Result(
                Box::new(self.join_types(a, c, span)),
                Box::new(self.join_types(b, d, span)),
            );
        }
        if let (Type::State { machine: a, .. }, Type::State { machine: b, .. }) = (a, b)
            && a == b
        {
            return Type::State {
                machine: a.clone(),
                stage: None,
            };
        }
        self.error(
            "P101",
            format!("Incompatible branch or collection types: {a} and {b}."),
            span,
        );
        Type::Unknown
    }

    fn unary(&mut self, expression: &Expr, operator: &str, operand: &Expr) -> Type {
        if ["take", "mut", "ref"].contains(&operator) {
            let ty = self.place_type(operand);
            let mode = match operator {
                "take" => Ownership::Take,
                "mut" => Ownership::Mut,
                _ => Ownership::Ref,
            };
            self.access(operand, mode);
            return ty;
        }
        let ty = self.expression(operand);
        let base = self.base_type(&ty);
        match operator {
            "not" | "!" => {
                self.expect(&Type::Bool, &ty, operand);
                Type::Bool
            }
            "-" | "+" if base.is_numeric() => {
                let result = if operator == "-" && base == Type::Nat {
                    Type::Int
                } else {
                    base
                };
                self.check_constant_arithmetic(expression, &result);
                result
            }
            _ => {
                self.error(
                    "P101",
                    format!("Operator `{operator}` is not defined for {ty}."),
                    &expression.span,
                );
                Type::Unknown
            }
        }
    }

    fn binary(
        &mut self,
        expression: &Expr,
        left: &Expr,
        left_ty: &Type,
        operator: &str,
        right: &Expr,
        right_ty: &Type,
    ) -> Type {
        let mut a = self.base_type(left_ty);
        let mut b = self.base_type(right_ty);
        if a.is_numeric() && b.is_numeric() && a != b {
            if self.expect_without_error(&a, right) {
                b = a.clone();
            } else if self.expect_without_error(&b, left) {
                a = b.clone();
            }
        }
        match operator {
            "and" | "or" | "implies" => {
                self.expect(&Type::Bool, left_ty, left);
                self.expect(&Type::Bool, right_ty, right);
                Type::Bool
            }
            "==" | "!=" => {
                if !self.compatible(&a, &b) && !self.compatible(&b, &a) {
                    self.error(
                        "P101",
                        "Equality operands have incompatible types.",
                        &expression.span,
                    );
                }
                Type::Bool
            }
            "<" | "<=" | ">" | ">=" => {
                if a != b || !a.is_numeric() && a != Type::String && a != Type::Unknown {
                    self.error(
                        "P101",
                        "Ordered comparison needs compatible numbers or strings.",
                        &expression.span,
                    );
                }
                Type::Bool
            }
            "in" => {
                match &b {
                    Type::Named(name, arguments)
                        if ["List", "Set", "Map"].contains(&name.as_str())
                            && !arguments.is_empty() =>
                    {
                        self.expect(&arguments[0], &a, left);
                    }
                    Type::String => {
                        self.expect(&Type::String, &a, left);
                    }
                    _ => self.error(
                        "P101",
                        "Membership requires a collection or string.",
                        &right.span,
                    ),
                }
                Type::Bool
            }
            "+" if a == Type::String && b == Type::String => Type::String,
            "+" if a == Type::String && is_secret(&b) || is_secret(&a) && b == Type::String => {
                self.warn_redacted(if is_secret(&a) {
                    &left.span
                } else {
                    &right.span
                });
                Type::String
            }
            "+" | "-" | "*" | "/" | "%" | "**" if a.is_numeric() && a == b => {
                self.check_constant_arithmetic(expression, &a);
                a
            }
            _ => {
                self.error(
                    "P101",
                    format!("Operator `{operator}` is not defined for {left_ty} and {right_ty}."),
                    &expression.span,
                );
                Type::Unknown
            }
        }
    }

    fn expect_without_error(&mut self, expected: &Type, expression: &Expr) -> bool {
        let fits = match (expected, refinement::evaluate(expression, None)) {
            (Type::Int, Some(refinement::Constant::Integer(value))) => i64::try_from(value).is_ok(),
            (Type::Nat, Some(refinement::Constant::Integer(value))) => u64::try_from(value).is_ok(),
            (Type::Float, Some(refinement::Constant::Integer(_))) => true,
            _ => false,
        };
        if fits {
            self.result.types.insert(expression.id, expected.clone());
        }
        fits
    }

    fn check_constant_arithmetic(&mut self, expression: &Expr, ty: &Type) {
        if let Some(refinement::Constant::Integer(value)) = refinement::evaluate(expression, None) {
            if *ty == Type::Int && i64::try_from(value).is_err()
                || *ty == Type::Nat && u64::try_from(value).is_err()
            {
                self.error(
                    "P105",
                    "Constant arithmetic is outside the checked integer range.",
                    &expression.span,
                );
            }
        } else if let ExprKind::Binary {
            operator, right, ..
        } = &expression.kind
            && ["/", "%"].contains(&operator.as_str())
            && matches!(
                refinement::evaluate(right, None),
                Some(refinement::Constant::Integer(0))
            )
        {
            self.error("P105", "Division by zero.", &expression.span);
        }
    }

    fn check_owned_input(&mut self, expression: &Expr, ty: &Type) {
        self.hold_owner(ty);
        if self.linear_type(ty)
            && self.place(expression).is_some()
            && !matches!(&expression.kind, ExprKind::Unary { operator, .. } if operator == "take")
        {
            self.error(
                "P203",
                "An owned container cannot copy this linear value. Transfer it with take.",
                &expression.span,
            );
        }
    }

    pub(crate) fn place_type(&mut self, expression: &Expr) -> Type {
        let ty = match &expression.kind {
            ExprKind::Name(name) => {
                if let Some(binding) = self.environment.get(name) {
                    let ty = binding.ty.clone();
                    let canonical = if self
                        .environment
                        .get("self")
                        .is_some_and(|receiver| receiver.place.root == binding.place.root)
                        && name != "self"
                        && !binding.place.projections.is_empty()
                    {
                        format!("self.{}", binding.place.projections.join("."))
                    } else {
                        binding.global.clone().unwrap_or_else(|| name.clone())
                    };
                    self.symbol(expression, canonical);
                    ty
                } else {
                    self.expression(expression)
                }
            }
            ExprKind::Member { value, name } => self.member(expression, value, name, false),
            ExprKind::Index { value, index } => self.index(expression, value, index, false),
            _ => self.expression(expression),
        };
        self.result.types.insert(expression.id, ty.clone());
        ty
    }

    fn member(&mut self, expression: &Expr, value: &Expr, name: &str, read: bool) -> Type {
        if let Some(path) = expression_path(expression)
            && self
                .environment
                .get(path.split('.').next().unwrap())
                .is_none()
            && let Some(canonical) = self.canonical(&path)
            && self.known_symbol(&canonical)
        {
            self.visible(&canonical, &expression.span);
            self.symbol(expression, canonical.clone());
            self.dependency(&canonical);
            if let Some(function) = self.callable_type(&canonical) {
                return function;
            }
            if self.effects.contains_key(&canonical) {
                self.error(
                    "P101",
                    "An effect namespace is not a value.",
                    &expression.span,
                );
                return Type::Unknown;
            }
            if let Some((_, binding)) = self.place(expression) {
                if read {
                    self.access(expression, Ownership::Ref);
                }
                return binding.ty;
            }
            self.error("P101", "A type namespace is not a value.", &expression.span);
            return Type::Unknown;
        }
        let ty = self.place_type(value);
        if read {
            self.access(expression, Ownership::Ref);
        }
        let base = type_name(&ty);
        if let Some((field, _)) = self
            .fields
            .get(&base)
            .and_then(|fields| fields.get(name))
            .cloned()
        {
            self.symbol(expression, format!("{base}.{name}"));
            if let Type::Named(_, arguments) = &ty
                && let Some(Definition {
                    kind: DefinitionKind::Class(class),
                    ..
                }) = self.definitions.get(&base)
            {
                return substitute(
                    &field,
                    &class
                        .type_parameters
                        .iter()
                        .cloned()
                        .zip(arguments.iter().cloned())
                        .collect(),
                );
            }
            return field;
        }
        let canonical = format!("{base}.{name}");
        if let Some(function) = self.result.functions.get(&canonical).cloned() {
            self.symbol(expression, canonical.clone());
            self.dependency(&canonical);
            return Type::Function(Box::new(function));
        }
        if name == "message"
            && matches!(&ty, Type::Named(name, _) if name.starts_with("std.") && name.ends_with("Error"))
        {
            self.symbol(expression, format!("{base}.message"));
            return Type::String;
        }
        self.error(
            "P100",
            format!("No member `{name}` on {ty}."),
            &expression.span,
        );
        Type::Unknown
    }

    fn index(&mut self, expression: &Expr, value: &Expr, index: &Expr, read: bool) -> Type {
        let ty = self.place_type(value);
        let index_ty = self.expression(index);
        if self.environment.row_changes.is_some() {
            views::recheck_row_place(self, value);
            views::record_row_index(self, value, index, &expression.span);
        }
        if read {
            self.access(expression, Ownership::Ref);
        }
        match ty {
            Type::Named(name, arguments) if name == "List" && arguments.len() == 1 => {
                self.expect(&Type::Nat, &index_ty, index);
                arguments[0].clone()
            }
            Type::Named(name, arguments) if name == "Map" && arguments.len() == 2 => {
                self.expect(&arguments[0], &index_ty, index);
                arguments[1].clone()
            }
            Type::String | Type::Bytes => {
                self.expect(&Type::Nat, &index_ty, index);
                if ty == Type::Bytes {
                    Type::Nat
                } else {
                    Type::String
                }
            }
            Type::Tuple(items) => {
                if let Some(refinement::Constant::Integer(index)) =
                    refinement::evaluate(index, None)
                    && let Ok(index) = usize::try_from(index)
                    && let Some(ty) = items.get(index)
                {
                    return ty.clone();
                }
                self.error(
                    "P101",
                    "Tuple indices must be in-range integer constants.",
                    &expression.span,
                );
                Type::Unknown
            }
            _ => {
                self.error("P101", "This value cannot be indexed.", &expression.span);
                Type::Unknown
            }
        }
    }

    fn call(
        &mut self,
        expression: &Expr,
        callee: &Expr,
        arguments: &[Argument],
        type_arguments: &[TypeExpr],
    ) -> Type {
        // Only the outer call runs as a task. The caller computes its
        // callee, receiver and arguments, including nested calls and awaits.
        let previous_spawning = self.spawning.take();
        if let ExprKind::Name(name) = &callee.kind
            && ["Ok", "Err"].contains(&name.as_str())
            && self.environment.get(name).is_none()
        {
            self.symbol(callee, name.clone());
            self.symbol(expression, name.clone());
            if arguments.len() != 1 {
                self.error(
                    "P101",
                    "A Result constructor needs one value.",
                    &expression.span,
                );
            }
            let ty = arguments
                .first()
                .map(|argument| {
                    let ty = self.owned_expression(&argument.value);
                    if argument.mode != Ownership::Ref {
                        self.access(&argument.value, argument.mode);
                    } else {
                        self.check_owned_input(&argument.value, &ty);
                    }
                    ty
                })
                .unwrap_or(Type::Unknown);
            self.spawning = previous_spawning;
            return if name == "Ok" {
                Type::Result(Box::new(ty), Box::new(Type::Never))
            } else {
                Type::Result(Box::new(Type::Never), Box::new(ty))
            };
        }
        let callee_ty = self.expression(callee);
        let canonical = self.result.symbols.get(&callee.id).cloned();
        if let Some(name) = &canonical {
            self.symbol(expression, name.clone());
        }
        let Type::Function(function) = callee_ty else {
            for argument in arguments {
                self.expression(&argument.value);
            }
            if callee_ty != Type::Unknown {
                self.error("P101", "This value is not callable.", &callee.span);
            }
            self.spawning = previous_spawning;
            return Type::Unknown;
        };
        let mut function = *function;
        if let Some((effect, operation)) =
            canonical.as_deref().and_then(|name| name.rsplit_once('.'))
            && let Some(provider) = self.provided_effects.get(effect)
        {
            function.call_contracts = provider.get(operation).cloned().unwrap_or_default();
        }
        if self.has_views {
            views::record_call(self, callee, arguments);
            if matches!(&callee.kind, ExprKind::Name(n) if n == "$mut_list_len$")
                && let Some(list) = arguments.first()
            {
                self.access(&list.value, Ownership::Mut);
            }
        }
        let starts_thread = function.call_contracts.contains(call_contracts::THREAD);
        let joins_thread = function.call_contracts.contains(call_contracts::JOIN);
        let forwarding_lifecycle = self
            .context
            .as_ref()
            .is_some_and(|context| context.forwarding_lifecycle);
        self.spawning = previous_spawning;
        if starts_thread {
            if let Some(group) = self.task_scopes.last() {
                self.task_groups.insert(expression.id.0, *group);
            } else if !forwarding_lifecycle {
                self.error(
                    "P205",
                    "Thread requires an active task scope.",
                    &expression.span,
                );
            }
            self.spawning = Some(expression.id.0);
        }
        if let Some(Definition {
            kind:
                DefinitionKind::Event {
                    machine,
                    transitions,
                },
            ..
        }) = canonical
            .as_ref()
            .and_then(|name| self.definitions.get(name))
            .filter(|definition| matches!(definition.kind, DefinitionKind::Event { .. }))
            .cloned()
        {
            if let Some(argument) = arguments.first() {
                let state = self.place_type(&argument.value);
                let transition = transitions.iter().find(|transition| matches!(&state, Type::State { machine: actual, stage: Some(stage) } if *actual == machine && *stage == transition.source.name));
                if let Some(transition) = transition {
                    function.parameters[0].ty = state.clone();
                    function.returns = Type::State {
                        machine,
                        stage: Some(transition.target.name.clone()),
                    };
                    function.fails = if transition.guard.is_some() {
                        vec![state]
                    } else {
                        vec![]
                    };
                } else {
                    self.error(
                        "P401",
                        format!(
                            "Event `{}` is not available from {state}.",
                            canonical.as_deref().unwrap_or("<unknown>")
                        ),
                        &argument.value.span,
                    );
                }
            }
        }
        let mut parameters = function.parameters.clone();
        let mut substitutions = BTreeMap::new();
        if !type_arguments.is_empty() {
            if type_arguments.len() != function.type_parameters.len() {
                self.error(
                    "P101",
                    "Wrong number of function type arguments.",
                    &expression.span,
                );
            }
            for (parameter, argument) in function.type_parameters.iter().zip(type_arguments) {
                substitutions.insert(parameter.clone(), self.resolve_type(argument));
            }
        }
        let call_identity = self.identity();
        if let Some((_, binding)) = self.place(callee) {
            for capture in binding.captures {
                if self
                    .environment
                    .loans
                    .iter()
                    .any(|loan| loan.place.overlaps(&capture) && loan.mode != Ownership::Ref)
                {
                    self.error(
                        "P204",
                        "A closure capture overlaps an exclusive borrow.",
                        &callee.span,
                    );
                }
                let task = self.capture_task(&capture);
                self.environment.loans.push(Loan {
                    place: capture,
                    mode: Ownership::Ref,
                    borrower: call_identity,
                    task,
                });
            }
        }
        let defer_captures = self.defer_captures(canonical.as_deref(), &mut function);
        if !defer_captures {
            self.borrow_function_globals(callee, &function, call_identity);
        }
        if let ExprKind::Member { value, .. } = &callee.kind
            && parameters
                .first()
                .is_some_and(|parameter| parameter.name == "self")
            && !expression_path(value).is_some_and(|path| {
                let head = path.split('.').next().unwrap();
                self.environment.get(head).is_none()
                    && (matches!(path.as_str(), "String" | "Int" | "Nat" | "Bool")
                        || self.result.modules.contains_key(&path)
                        || self
                            .namespaces
                            .get(&self.module)
                            .is_some_and(|namespace| namespace.aliases.contains_key(&path))
                        || self.canonical(&path).is_some_and(|canonical| {
                            self.definitions.get(&canonical).is_some_and(|definition| {
                                matches!(
                                    definition.kind,
                                    DefinitionKind::Class(_)
                                        | DefinitionKind::Alias(_)
                                        | DefinitionKind::Effect
                                        | DefinitionKind::State(_)
                                )
                            })
                        }))
            })
        {
            let receiver = parameters.remove(0);
            if self.has_views && self.emit {
                views::record_receiver(self, callee, value, receiver.mode);
            }
            let actual = self
                .result
                .types
                .get(&value.id)
                .cloned()
                .unwrap_or_else(|| self.place_type(value));
            self.infer_arguments(&receiver.ty, &actual, &mut substitutions);
            self.borrow_argument(value, receiver.mode, call_identity, Some(&actual));
        }
        if arguments.len() > parameters.len() {
            self.error(
                "P101",
                format!(
                    "Expected {} arguments; found {}.",
                    parameters.len(),
                    arguments.len()
                ),
                &expression.span,
            );
        }
        let mut assigned = BTreeSet::new();
        for (index, argument) in arguments.iter().enumerate() {
            let parameter_index = if let Some(label) = &argument.label {
                parameters
                    .iter()
                    .position(|parameter| parameter.name == *label)
            } else {
                Some(index)
            };
            let parameter = parameter_index.and_then(|index| parameters.get(index));
            if let Some(index) = parameter_index
                && !assigned.insert(index)
            {
                self.error(
                    "P101",
                    "A parameter was passed more than once.",
                    &argument.value.span,
                );
            }
            let task = self.spawning.take();
            let actual = match argument.mode {
                Ownership::Ref => self.expression(&argument.value),
                Ownership::Take
                    if self.has_capturing_destructors && self.place(&argument.value).is_none() =>
                {
                    self.owned_expression(&argument.value)
                }
                _ => self.place_type(&argument.value),
            };
            self.spawning = task;
            if let Some(parameter) = parameter {
                if parameter.mode != argument.mode {
                    self.error(
                        "P202",
                        format!(
                            "Parameter `{}` requires {:?}, not {:?}.",
                            parameter.name, parameter.mode, argument.mode
                        ),
                        &argument.value.span,
                    );
                }
                self.infer_arguments(&parameter.ty, &actual, &mut substitutions);
                for contract in &function.call_contracts {
                    self.widen_numeric_arguments(Some(contract), &mut substitutions);
                }
                let mut expected = substitute(&parameter.ty, &substitutions);
                if starts_thread
                    && let (Type::Function(expected), Type::Function(actual)) =
                        (&mut expected, &actual)
                {
                    expected.call_contracts.extend(
                        actual
                            .call_contracts
                            .iter()
                            .filter(|contract| {
                                self.function_captures.contains_key(*contract)
                                    || self.closure_captures.contains_key(*contract)
                            })
                            .cloned(),
                    );
                }
                if parameter.mode == Ownership::Mut && expected != actual {
                    self.error("P101", format!("Mutable parameter `{}` requires invariant type {expected}; found {actual}.", parameter.name), &argument.value.span);
                } else {
                    self.expect(&expected, &actual, &argument.value);
                }
                if canonical
                    .as_ref()
                    .and_then(|name| self.definitions.get(name))
                    .is_some_and(|definition| matches!(definition.kind, DefinitionKind::Class(_)))
                    && parameter.mode != Ownership::Take
                    && self.linear_type(&expected)
                {
                    self.error("P203", "This constructor field cannot copy a linear argument; declare a take parameter.", &argument.value.span);
                }
                self.borrow_argument(&argument.value, argument.mode, call_identity, Some(&actual));
                if argument.mode == Ownership::Take && index + 1 < arguments.len() {
                    self.hold_owner(&actual);
                }
                if self.spawning.is_some()
                    && let Type::Function(callback) = &actual
                {
                    self.borrow_function_globals(&argument.value, callback, call_identity);
                }
            } else {
                self.error(
                    "P101",
                    "No parameter matches this argument.",
                    &argument.value.span,
                );
            }
        }
        if defer_captures {
            // Merge destructor captures with the callee's own captures once T is known.
            // Borrowing them separately could conflict with the same call's own loan.
            let drops = self.instantiated_drops(&function, &substitutions);
            self.infer_drops(&drops);
            function.call_contracts.extend(drops);
            self.borrow_function_globals(callee, &function, call_identity);
        }
        if !arguments.is_empty() {
            views::recheck_row_operands(
                self,
                std::iter::once(callee).chain(
                    arguments
                        .iter()
                        .filter(|a| a.mode != Ownership::Take)
                        .map(|a| &a.value),
                ),
            );
        }
        if assigned.len() < parameters.len() {
            let declaration = canonical
                .as_ref()
                .and_then(|name| self.definitions.get(name))
                .and_then(|d| match &d.kind {
                    DefinitionKind::Function(f) => Some(f),
                    DefinitionKind::Class(c) => c.constructor.as_ref(),
                    _ => None,
                });
            let missing = parameters
                .iter()
                .enumerate()
                .filter(|(i, p)| {
                    !assigned.contains(i)
                        && !declaration.is_some_and(|f| {
                            f.parameters
                                .iter()
                                .any(|formal| formal.name == p.name && formal.default.is_some())
                        })
                })
                .map(|(_, p)| p.name.clone())
                .collect::<Vec<_>>();
            for name in missing {
                self.error(
                    "P101",
                    format!("Missing required parameter `{name}`."),
                    &expression.span,
                );
            }
        }
        for parameter in &function.type_parameters {
            if !substitutions.contains_key(parameter) {
                self.error(
                    "P101",
                    format!("Cannot infer type parameter `{parameter}`."),
                    &expression.span,
                );
            }
        }
        if self.has_views {
            views::check_storage_contracts(self, callee, &function, &substitutions, arguments);
            views::record_widget_borrows(
                self,
                callee,
                canonical.as_deref(),
                &function,
                call_identity,
            );
        }
        for contract in &function.call_contracts {
            self.check_builtin_bounds(
                Some(contract),
                canonical.as_deref(),
                &substitutions,
                arguments,
                &expression.span,
            );
        }
        self.environment
            .loans
            .retain(|loan| loan.borrower != call_identity || loan.task.is_some());
        if joins_thread
            && !forwarding_lifecycle
            && let Some(argument) = arguments.first()
        {
            self.finish_task(&argument.value);
            if self.linear_type(&substitute(&function.returns, &substitutions)) {
                let loans = self
                    .environment
                    .loans
                    .iter()
                    .filter(|loan| loan.borrower == call_identity)
                    .cloned()
                    .collect::<Vec<_>>();
                self.environment
                    .loans
                    .retain(|loan| loan.borrower != call_identity);
                self.access(&argument.value, Ownership::Take);
                if self.spawning.is_some() {
                    self.environment.loans.extend(loans);
                }
            }
        }
        self.observe_effects(&function.uses, &expression.span);
        if self.emit
            && let Some(name) = canonical
            && let Some(context) = &mut self.context
        {
            context.dependencies.insert(format!("body:{name}"));
        }
        let result = substitute(&result_type(&function), &substitutions);
        // A declared Result is data. Only `fails` can make an unobserved call fail its group.
        if let Some(task) = previous_spawning
            && self.async_sites.contains_key(&task)
            && !function.fails.is_empty()
            && let Type::Result(_, errors) = &result
            && **errors != Type::Never
        {
            self.environment.unobserved.insert(task, *errors.clone());
        }
        self.result.types.insert(
            callee.id,
            substitute(&Type::Function(Box::new(function)), &substitutions),
        );
        self.spawning = previous_spawning;
        result
    }

    fn defer_captures(&self, name: Option<&str>, function: &mut FunctionType) -> bool {
        if self.has_capturing_destructors && name == Some("pear.runtime.data.remove") {
            function.call_contracts.insert("$drop:T".into());
        }
        // A callback argument may itself use the effect. Check provider loans
        // only once the callback is defined and all type arguments are known.
        !function.uses.is_empty()
            || self.has_capturing_destructors
                && function
                    .call_contracts
                    .iter()
                    .any(|target| target.starts_with("$drop:"))
    }

    fn capture_task(&self, place: &ownership::Place) -> Option<u64> {
        let task = self.spawning?;
        if self.async_sites.contains_key(&task)
            && self
                .environment
                .scopes
                .iter()
                .flat_map(|scope| scope.values())
                .any(|binding| {
                    binding.identity == place.root
                        && binding.global.is_none()
                        && !self.linear_type(&binding.ty)
                })
        {
            return None;
        }
        Some(task)
    }

    fn borrow_function_globals(
        &mut self,
        expression: &Expr,
        function: &FunctionType,
        borrower: u64,
    ) {
        for place in self.callable_local_captures(&self.result.types[&expression.id]) {
            if self
                .environment
                .moved
                .iter()
                .any(|moved| moved.overlaps(&place))
            {
                self.error(
                    "P201",
                    "A callable capture has already been taken.",
                    &expression.span,
                );
            }
            if self
                .environment
                .loans
                .iter()
                .any(|loan| loan.place.overlaps(&place) && loan.mode != Ownership::Ref)
            {
                self.error(
                    "P204",
                    "A callable capture overlaps an exclusive borrow.",
                    &expression.span,
                );
            }
            let task = self.capture_task(&place);
            self.environment.loans.push(Loan {
                place,
                mode: Ownership::Ref,
                borrower,
                task,
            });
        }
        let mut targets = function.call_contracts.clone();
        let mut provider_loans = vec![];
        if !function.uses.is_empty() && (self.emit || !self.provided_effects.is_empty()) {
            let symbol = self.result.symbols.get(&expression.id).map(String::as_str);
            let possible = self.resolve_providers(&function.uses, symbol, &mut targets);
            provider_loans = self.possible_provider_loans(possible, &expression.span, borrower);
        }
        self.borrow_global_targets(targets, &expression.span, borrower);
        self.environment.loans.extend(provider_loans);
    }

    // Fold each operation's candidates once per inference pass. Keep the effects
    // separate so a forwarding call still uses the provider at its own site.
    pub(crate) fn provider_summaries(&self) -> BTreeMap<String, ProviderSummary> {
        let mut summaries = BTreeMap::new();
        for (effect, operations) in &self.effects {
            for name in operations.keys() {
                let operation = format!("{effect}.{name}");
                let targets = &self.result.functions[&operation].call_contracts;
                if targets.is_empty() {
                    continue;
                }
                let captures = self.global_captures(targets);
                let uses = targets
                    .iter()
                    .filter_map(|target| self.result.functions.get(target))
                    .flat_map(|method| method.uses.iter().cloned())
                    .collect();
                summaries.insert(operation, ProviderSummary { captures, uses });
            }
        }
        summaries
    }

    // A known provider discharges the effect. Otherwise `uses` carries it to
    // the caller; its possible implementations still need local alias checks.
    fn resolve_providers(
        &self,
        effects: &BTreeSet<String>,
        symbol: Option<&str>,
        targets: &mut BTreeSet<String>,
    ) -> BTreeSet<String> {
        let direct = symbol.and_then(|name| name.rsplit_once('.'));
        // A direct operation and an effect reached through a provider are
        // distinct visits, even when they have the same effect name.
        let mut pending = effects
            .iter()
            .map(|effect| {
                let operation = direct.filter(|(name, _)| name == effect).map(|(_, op)| op);
                (effect, operation)
            })
            .collect::<Vec<_>>();
        let mut seen = BTreeSet::new();
        let mut possible = BTreeSet::new();
        while let Some((effect, operation)) = pending.pop() {
            if operation.is_none() && !seen.insert(effect) {
                continue;
            }
            let provider = self.provided_effects.get(effect);
            for name in self.effects.get(effect).into_iter().flat_map(|e| e.keys()) {
                if operation.is_some_and(|op| op != name) {
                    continue;
                }
                let Some(provider) = provider else {
                    if let Some((operation, summary)) = self
                        .provider_summaries
                        .get_key_value(&format!("{effect}.{name}"))
                    {
                        possible.insert(operation.clone());
                        pending.extend(summary.uses.iter().map(|effect| (effect, None)));
                    }
                    continue;
                };
                for target in provider.get(name).into_iter().flatten() {
                    if target.starts_with("$drop:") {
                        continue;
                    }
                    targets.insert(target.clone());
                    // A provider can forward the call to another effect.
                    if let Some(method) = self.result.functions.get(target) {
                        pending.extend(method.uses.iter().map(|effect| (effect, None)));
                    }
                }
            }
        }
        possible
    }

    fn possible_provider_loans(
        &mut self,
        targets: BTreeSet<String>,
        span: &Span,
        borrower: u64,
    ) -> Vec<Loan> {
        let mut loans = vec![];
        for (global, mode) in self.global_captures(&targets) {
            let Some((name, binding, _)) = self.global_binding(&global) else {
                continue;
            };
            let place = binding.place.clone();
            if self
                .environment
                .moved
                .iter()
                .any(|other| other.overlaps(&place))
            {
                self.error(
                    "P201",
                    format!("An effect provider can access global `{name}` after it was taken."),
                    span,
                );
            }
            if mode == Ownership::Take {
                self.environment.moved.insert(place.clone());
            }
            self.record_write(&place, mode);
            // An outer call's arguments are not local aliases of the callback.
            // Check them against the selected provider when the callback runs.
            let first_local = self.context.as_ref().map_or(0, |c| c.first_local);
            if self.environment.loans.iter().any(|loan| {
                (loan.task.is_some() || loan.borrower >= first_local)
                    && loan.place.overlaps(&place)
                    && (loan.mode != Ownership::Ref || mode != Ownership::Ref)
            }) {
                self.global_conflict(name, mode, span);
            }
            if self.spawning.is_some() {
                loans.push(Loan {
                    place,
                    mode,
                    borrower,
                    task: self.spawning,
                });
            }
        }
        loans
    }

    pub(crate) fn instantiated_drops(
        &self,
        function: &FunctionType,
        substitutions: &BTreeMap<String, Type>,
    ) -> BTreeSet<String> {
        function
            .call_contracts
            .iter()
            .filter_map(|contract| contract.strip_prefix("$drop:"))
            .filter_map(|var| substitutions.get(var))
            .flat_map(|ty| self.destructors(ty))
            .collect()
    }

    pub(crate) fn destructors(&self, ty: &Type) -> BTreeSet<String> {
        let mut targets = BTreeSet::new();
        self.any_resource(ty, |resource| {
            let target = match resource {
                Resource::Destructor(class) => format!("{class}.destruct"),
                Resource::Parameter(var) => format!("$drop:{var}"),
                Resource::Opaque | Resource::Task => return false,
            };
            targets.insert(target);
            false
        });
        let effects = targets
            .iter()
            .filter_map(|target| self.result.functions.get(target))
            .flat_map(|destructor| destructor.uses.iter().cloned())
            .collect::<BTreeSet<_>>();
        if !effects.is_empty() {
            // Implicit releases do not carry `uses` to the caller. Include
            // every candidate when no lexical provider selects one.
            let possible = self.resolve_providers(&effects, None, &mut targets);
            targets.extend(possible);
        }
        targets
    }

    fn infer_drops(&mut self, targets: &BTreeSet<String>) {
        if let Some(context) = &mut self.context {
            context.inferred_contracts.extend(
                targets
                    .iter()
                    .filter(|target| target.starts_with("$drop:"))
                    .cloned(),
            );
        }
    }

    pub(crate) fn check_drop(&mut self, targets: BTreeSet<String>, span: &Span) {
        if targets.is_empty() {
            return;
        }
        self.infer_drops(&targets);
        let borrower = self.identity();
        self.borrow_global_targets(targets, span, borrower);
        self.environment
            .loans
            .retain(|loan| loan.borrower != borrower || loan.task.is_some());
    }

    fn global_captures(&self, targets: &BTreeSet<String>) -> BTreeMap<String, Ownership> {
        let mut captures = BTreeMap::<String, Ownership>::new();
        for target in targets {
            let globals = self.function_captures.get(target).or_else(|| {
                self.provider_summaries
                    .get(target)
                    .map(|summary| &summary.captures)
            });
            for (global, mode) in globals.into_iter().flatten() {
                captures
                    .entry(global.clone())
                    .and_modify(|old| *old = (*old).max(*mode))
                    .or_insert(*mode);
            }
        }
        captures
    }

    fn global_binding<'a>(&self, global: &'a str) -> Option<(&'a str, &Binding, bool)> {
        let (module, name) = global.rsplit_once('.')?;
        if let Some(binding) = self.environment.get(name)
            && binding.global.as_deref() == Some(global)
        {
            return Some((name, binding, true));
        }
        // A local can hide the global. Its current place is in the outermost scope.
        let binding = self
            .environment
            .scopes
            .first()?
            .get(name)
            .filter(|binding| binding.global.as_deref() == Some(global))
            .or_else(|| self.globals.get(module)?.get(name))?;
        Some((name, binding, false))
    }

    fn borrow_global_targets(&mut self, targets: BTreeSet<String>, span: &Span, borrower: u64) {
        for (global, mode) in self.global_captures(&targets) {
            if let Some(context) = &mut self.context {
                context
                    .captures
                    .entry(global.clone())
                    .and_modify(|old| *old = (*old).max(mode))
                    .or_insert(mode);
            }
            if !self.emit && mode != Ownership::Take {
                continue;
            }
            let binding = self.global_binding(&global);
            if let Some((local, _, true)) = binding {
                let synthetic = Expr::new(ExprKind::Name(local.into()), span.clone());
                self.borrow_argument(&synthetic, mode, borrower, None);
            } else if let Some((name, binding, false)) = binding {
                let place = binding.place.clone();
                self.record_write(&place, mode);
                if self.environment.loans.iter().any(|loan| {
                    loan.place.overlaps(&place)
                        && (loan.mode != Ownership::Ref || mode != Ownership::Ref)
                }) {
                    self.global_conflict(name, mode, span);
                }
                self.environment.loans.push(Loan {
                    place,
                    mode,
                    borrower,
                    task: self.spawning,
                });
            }
        }
    }

    fn borrow_argument(
        &mut self,
        expression: &Expr,
        mode: Ownership,
        borrower: u64,
        argument: Option<&Type>,
    ) {
        self.access(expression, mode);
        if let Some((place, binding)) = self.place(expression) {
            if mode == Ownership::Mut
                && !binding.mutable
                && place.projections.is_empty()
                && matches!(&binding.ty, Type::Named(name, _) if self.is_struct(name))
            {
                self.error(
                    "P202",
                    "A mutable borrow cannot replace a fixed struct binding. Use `var`.",
                    &expression.span,
                );
            }
            if mode == Ownership::Mut
                && let Some(diagnostic) = self.environment.pending_results.get(&binding.identity)
            {
                self.result.diagnostics.push(diagnostic.clone());
            }
            // Copyable read arguments are snapshots. Direct global access
            // (no argument) still borrows the original storage.
            let task = self.spawning.filter(|task| {
                mode != Ownership::Ref
                    || !self.async_sites.contains_key(task)
                    || argument.is_none_or(|ty| self.linear_type(ty))
            });
            self.environment.loans.push(Loan {
                place,
                mode,
                borrower,
                task,
            });
        }
    }

    fn infer_arguments(
        &self,
        expected: &Type,
        actual: &Type,
        substitutions: &mut BTreeMap<String, Type>,
    ) {
        match (expected, actual) {
            (Type::Variable(name), actual) => {
                substitutions
                    .entry(name.clone())
                    .or_insert_with(|| actual.clone());
            }
            (Type::Named(a, args), Type::Named(b, values)) if a == b => {
                for (argument, value) in args.iter().zip(values) {
                    self.infer_arguments(argument, value, substitutions);
                }
            }
            (Type::Tuple(args), Type::Tuple(values)) => {
                for (argument, value) in args.iter().zip(values) {
                    self.infer_arguments(argument, value, substitutions);
                }
            }
            (Type::Result(a, b), Type::Result(c, d)) => {
                self.infer_arguments(a, c, substitutions);
                self.infer_arguments(b, d, substitutions);
            }
            (Type::Task(a), Type::Task(b)) => self.infer_arguments(a, b, substitutions),
            (Type::Function(a), Type::Function(b)) => {
                for (parameter, value) in a.parameters.iter().zip(&b.parameters) {
                    self.infer_arguments(&parameter.ty, &value.ty, substitutions);
                }
                self.infer_arguments(&a.returns, &b.returns, substitutions);
                for (error, actual) in a.fails.iter().zip(&b.fails) {
                    self.infer_arguments(error, actual, substitutions);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn observe_effects(&mut self, effects: &BTreeSet<String>, span: &Span) {
        let effects = effects
            .iter()
            .filter(|effect| !self.provided_effects.contains_key(*effect))
            .cloned()
            .collect::<BTreeSet<_>>();
        let Some(context) = &mut self.context else {
            for effect in effects {
                if effect != "std.files.Files" {
                    self.error(
                        "P301",
                        format!("Root call requires a provider for effect `{effect}`."),
                        span,
                    );
                }
            }
            return;
        };
        context.observed_uses.extend(effects.iter().cloned());
        let exported = context.exported;
        let view = self.has_views
            && context
                .signature
                .parameters
                .first()
                .is_some_and(|p| p.name == "$ui$");
        let forbidden = if exported || !context.signature.uses.is_empty() {
            effects
                .difference(&context.signature.uses)
                .cloned()
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        for effect in forbidden {
            if view {
                self.error(
                    "P619",
                    format!("This action needs `{effect}`. Add `uses {effect}` to the view."),
                    span,
                );
                continue;
            }
            let message = if exported {
                format!("Exported function must declare `uses {effect}`.")
            } else {
                format!("The function's `uses` list omits `{effect}`.")
            };
            self.error("P301", message, span);
        }
    }

    pub(crate) fn propagate_errors(&mut self, errors: &Type, span: &Span) {
        let Some(context) = self.context.clone() else {
            return;
        };
        for error in error_members(errors) {
            if !context
                .signature
                .fails
                .iter()
                .any(|allowed| self.compatible(allowed, error))
            {
                if context.exported || !context.signature.fails.is_empty() {
                    self.error("P302", format!("The caller does not permit error {error}; handle it with match or declare fails."), span);
                }
            }
            self.context
                .as_mut()
                .unwrap()
                .observed_fails
                .insert(error.clone());
        }
    }

    fn match_expression(&mut self, id: NodeId, value: &Expr, arms: &[MatchArm]) -> Type {
        let ty = self.result_expression(value);
        let task = self.task_identity(value);
        let consuming = self.linear_type(&ty);
        if consuming {
            self.access(value, Ownership::Take);
        }
        let before = self.environment.clone();
        let mut after = vec![];
        let mut handles = vec![];
        let mut result = Type::Never;
        let mut covered = BTreeSet::new();
        let mut wildcard = false;
        let mut guards = views::GuardWrites::default();
        for arm in arms {
            self.environment = before.clone();
            guards.enter(&arm.pattern.kind, &mut self.environment.row_changes);
            if !matches!(arm.pattern.kind, PatternKind::Wildcard) {
                views::recheck_row_place(self, value);
            }
            self.environment.scopes.push(BTreeMap::new());
            self.bind_pattern(
                &arm.pattern,
                &ty,
                false,
                if consuming { None } else { Some(value) },
            );
            if let Some(task) = task {
                for binding in self.environment.scopes.last_mut().unwrap().values_mut() {
                    if contains_task(&binding.ty) {
                        binding.task = Some(task);
                    }
                }
            }
            if let Some(guard) = &arm.guard {
                let guard_ty = self.expression(guard);
                self.expect(&Type::Bool, &guard_ty, guard);
                guards.record(&arm.pattern.kind, &self.environment.row_changes);
                // A successful guard runs before the arm copies its pattern bindings.
                if !matches!(
                    arm.pattern.kind,
                    PatternKind::Wildcard | PatternKind::Literal(_)
                ) {
                    views::recheck_row_place(self, value);
                }
            } else {
                match &arm.pattern.kind {
                    PatternKind::Variant { name, .. } => {
                        covered.insert(name.clone());
                    }
                    PatternKind::Literal(Literal::Bool(value)) => {
                        covered.insert(value.to_string());
                    }
                    PatternKind::Name(_) | PatternKind::Wildcard => wildcard = true,
                    _ => {}
                }
            }
            let outcome = self.check_block(&arm.body, false, true);
            result = self.join_types(&result, &outcome.ty, &arm.span);
            self.end_scope(&arm.span);
            if outcome.falls_through {
                after.push(self.environment.clone());
                handles.push(outcome.task);
            }
        }
        let exhaustive = wildcard
            || match ty {
                Type::Result(_, _) => covered.contains("Ok") && covered.contains("Err"),
                Type::Bool => covered.contains("true") && covered.contains("false"),
                _ => false,
            };
        if !exhaustive {
            let missing = match &ty {
                Type::Result(_, _) => ["Ok", "Err"]
                    .into_iter()
                    .filter(|variant| !covered.contains(*variant))
                    .collect::<Vec<_>>()
                    .join(", "),
                Type::Bool => ["true", "false"]
                    .into_iter()
                    .filter(|variant| !covered.contains(*variant))
                    .collect::<Vec<_>>()
                    .join(", "),
                _ => "wildcard".into(),
            };
            self.error(
                "P103",
                format!("Match is not exhaustive; missing {missing}."),
                &value.span,
            );
        }
        self.environment = before;
        if matches!(result, Type::Task(_)) {
            self.record_task_choice(id.0, &after, &handles);
        }
        self.environment.join(&after);
        result
    }

    fn lambda(
        &mut self,
        expression: &Expr,
        parameters: &[Parameter],
        body: &Block,
        return_type: Option<&TypeExpr>,
    ) -> Type {
        let mut captured = self.environment.clone();
        captured.pending_results.clear();
        captured.unobserved.clear();
        let old_context = self.context.take();
        let old_providers = std::mem::take(&mut self.provided_effects);
        let old_owners = std::mem::take(&mut self.unfinished_owners);
        let old_spawning = self.spawning.take();
        let old_tasks = std::mem::take(&mut self.task_scopes);
        let old_loops = std::mem::take(&mut self.loop_frames);
        let old_loop_depth = std::mem::replace(&mut self.loop_depth, 0);
        for scope in &mut captured.scopes {
            for binding in scope.values_mut() {
                binding.permission = Ownership::Ref;
                binding.borrowed = !self.is_copy(&binding.ty);
                binding.mutable = false;
            }
        }
        let before = std::mem::replace(&mut self.environment, captured);
        self.environment.scopes.push(BTreeMap::new());
        let mut function = signature(
            return_type
                .map(|ty| self.resolve_type(ty))
                .unwrap_or(Type::Unknown),
        );
        for parameter in parameters {
            let parameter = self.parameter_type(parameter);
            let mut binding =
                self.make_binding(parameter.ty.clone(), parameter.mode == Ownership::Mut);
            binding.permission = parameter.mode;
            binding.borrowed = parameter.mode != Ownership::Take && !self.is_copy(&parameter.ty);
            self.environment.insert(parameter.name.clone(), binding);
            function.parameters.push(parameter);
        }
        self.context = Some(FunctionContext {
            signature: function.clone(),
            first_local: self.next_identity,
            exported: false,
            observed_uses: BTreeSet::new(),
            observed_fails: BTreeSet::new(),
            dependencies: BTreeSet::new(),
            captures: BTreeMap::new(),
            inferred_return: None,
            inferred_contracts: BTreeSet::new(),
            forwarding_lifecycle: false,
        });
        let outcome = self.check_statements(&body.statements, &body.span, false, true, Some(0));
        if outcome.falls_through
            && let Some(Stmt {
                kind: StmtKind::Expression(value),
                ..
            }) = body.statements.last()
        {
            self.check_return(value, &outcome.ty);
        }
        let mut context = self.context.take().unwrap();
        if self.has_views {
            views::record_capture_dependencies(self, &mut context);
            self.result.dependencies.insert(
                format!("body:$lambda:{}", expression.id.0),
                std::mem::take(&mut context.dependencies),
            );
        }
        if function.returns == Type::Unknown {
            function.returns = context.inferred_return.unwrap_or(outcome.ty);
        }
        if outcome.falls_through
            && !matches!(
                body.statements.last().map(|statement| &statement.kind),
                Some(StmtKind::Expression(_))
            )
        {
            self.join_types(&function.returns, &Type::Unit, &body.span);
        }
        function.uses = context.observed_uses;
        function.fails = context.observed_fails.into_iter().collect();
        function.call_contracts.extend(context.inferred_contracts);
        let parameters = parameters
            .iter()
            .map(|parameter| &parameter.name)
            .collect::<BTreeSet<_>>();
        let captures = flow::names(&body.statements)
            .into_iter()
            .filter(|name| !parameters.contains(name))
            .filter_map(|name| before.get(&name))
            .filter(|binding| !self.is_copy(&binding.ty))
            .flat_map(|binding| {
                std::iter::once(binding.place.clone()).chain(binding.captures.iter().cloned())
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        if !captures.is_empty() || !context.captures.is_empty() {
            let kind = if captures.is_empty() {
                "callback"
            } else {
                "closure"
            };
            let contract = format!("${kind}:{}", expression.id.0);
            function.call_contracts.insert(contract.clone());
            self.closure_captures.insert(contract.clone(), captures);
            self.record_captures(&contract, &mut function, context.captures);
        }
        for scope in &before.scopes {
            for binding in scope.values() {
                if self
                    .environment
                    .moved
                    .iter()
                    .any(|place| place.root == binding.place.root)
                    && !before
                        .moved
                        .iter()
                        .any(|place| place.root == binding.place.root)
                {
                    self.error(
                        "P203",
                        "A closure cannot take a borrowed capture; pass an owned value explicitly.",
                        &expression.span,
                    );
                }
            }
        }
        self.environment = before;
        self.context = old_context;
        self.provided_effects = old_providers;
        self.unfinished_owners = old_owners;
        self.spawning = old_spawning;
        self.task_scopes = old_tasks;
        self.loop_frames = old_loops;
        self.loop_depth = old_loop_depth;
        Type::Function(Box::new(function))
    }
}
