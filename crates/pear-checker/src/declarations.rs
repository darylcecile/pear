use crate::*;

const TYPE_DEPTH_LIMIT: usize = 64;

impl Checker {
    pub(crate) fn collect_declarations(&mut self, units: &BTreeMap<String, ModuleUnit>) {
        for (module, unit) in units {
            self.module = module.clone();
            self.namespaces.entry(module.clone()).or_default();
            for statement in &unit.program.statements {
                let declaration = match &statement.kind {
                    StmtKind::Function(function) => Some((
                        &function.name,
                        function.exported,
                        DefinitionKind::Function(function.clone()),
                    )),
                    StmtKind::Class(class) => Some((
                        &class.name,
                        class.exported,
                        DefinitionKind::Class(class.clone()),
                    )),
                    StmtKind::Type(alias) => Some((
                        &alias.name,
                        alias.exported,
                        DefinitionKind::Alias(alias.clone()),
                    )),
                    StmtKind::Effect(effect) => {
                        Some((&effect.name, effect.exported, DefinitionKind::Effect))
                    }
                    StmtKind::State(state) => Some((
                        &state.name,
                        state.exported,
                        DefinitionKind::State(state.clone()),
                    )),
                    StmtKind::ValuePrototype { name, exported, .. } => {
                        Some((name, *exported, DefinitionKind::Value))
                    }
                    _ => None,
                };
                if let Some((name, exported, kind)) = declaration {
                    self.add_definition(
                        format!("{module}.{name}"),
                        exported,
                        kind,
                        &statement.span,
                    );
                    self.namespaces
                        .get_mut(module)
                        .unwrap()
                        .names
                        .insert(name.clone(), format!("{module}.{name}"));
                }
                match &statement.kind {
                    StmtKind::Class(class) => {
                        for method in &class.methods {
                            self.add_definition(
                                format!("{module}.{}.{}", class.name, method.name),
                                class.exported,
                                DefinitionKind::Function(method.clone()),
                                &method.span,
                            );
                        }
                        if let Some(destructor) = &class.destructor {
                            self.add_definition(
                                format!("{module}.{}.destruct", class.name),
                                class.exported,
                                DefinitionKind::Function(destructor.clone()),
                                &destructor.span,
                            );
                        }
                    }
                    StmtKind::Effect(effect) => {
                        let canonical = format!("{module}.{}", effect.name);
                        self.effects.entry(canonical.clone()).or_default();
                        for operation in &effect.operations {
                            if operation.body.is_some() {
                                self.error(
                                    "P300",
                                    "An effect operation declares a signature, not a body.",
                                    &operation.span,
                                );
                            }
                            self.add_definition(
                                format!("{canonical}.{}", operation.name),
                                effect.exported,
                                DefinitionKind::Function(operation.clone()),
                                &operation.span,
                            );
                        }
                    }
                    StmtKind::State(state) => {
                        let machine = format!("{module}.{}", state.name);
                        let mut events: BTreeMap<String, Vec<Transition>> = BTreeMap::new();
                        let mut sources = BTreeSet::new();
                        for transition in &state.transitions {
                            if !sources
                                .insert((transition.source.name.clone(), transition.event.clone()))
                            {
                                self.error(
                                    "P401",
                                    "A stage cannot declare the same event twice.",
                                    &transition.span,
                                );
                            }
                            events
                                .entry(transition.event.clone())
                                .or_default()
                                .push(transition.clone());
                        }
                        for (event, transitions) in events {
                            let canonical = format!("{machine}.{event}");
                            self.add_definition(
                                canonical.clone(),
                                state.exported,
                                DefinitionKind::Event {
                                    machine: machine.clone(),
                                    transitions,
                                },
                                &statement.span,
                            );
                            let namespace = self.namespaces.get_mut(module).unwrap();
                            if namespace.names.insert(event.clone(), canonical).is_some() {
                                self.error(
                                    "P112",
                                    format!("Event name `{event}` is ambiguous."),
                                    &statement.span,
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn add_definition(&mut self, name: String, exported: bool, kind: DefinitionKind, span: &Span) {
        if let Some(previous) = self.definitions.insert(
            name.clone(),
            Definition {
                exported,
                module: self.module.clone(),
                kind,
            },
        ) {
            self.error("P112", format!("Duplicate declaration `{name}`."), span);
            if self.emit && self.trusted_modules.contains(&previous.module) {
                self.result
                    .diagnostics
                    .last_mut()
                    .unwrap()
                    .notes
                    .push(format!(
                        "`{name}` is already defined by the bundled `{}` module.",
                        previous.module
                    ));
            }
        }
    }

    pub(crate) fn resolve_imports(&mut self, units: &BTreeMap<String, ModuleUnit>) {
        for (module, unit) in units {
            self.module = module.clone();
            let mut annotation_names = unit
                .program
                .macros
                .iter()
                .map(|decl| decl.name.as_str())
                .collect::<BTreeSet<_>>();
            for site in &unit.program.annotations {
                if site.kind == AnnotationTarget::Function
                    && let Some(expansion) = &site.expansion
                {
                    for name in &expansion.names {
                        if self.prelude_exports.contains_key(name)
                            || self.result.functions.contains_key(name)
                        {
                            self.error(
                                "P112",
                                format!("Generated function `{name}` would hide an implicit name."),
                                &site.span,
                            );
                        }
                    }
                }
            }
            for statement in &unit.program.statements {
                let StmtKind::Import(import) = &statement.kind else {
                    continue;
                };
                if (import.module == "pear.runtime" || import.module.starts_with("pear.runtime."))
                    && (!import.runtime_binding || !self.trusted_modules.contains(module))
                {
                    self.error(
                        "P111",
                        "Runtime primitives are private to the bundled standard library.",
                        &statement.span,
                    );
                    continue;
                }
                let prefix = format!("{}.", import.module);
                let known = units.contains_key(&import.module)
                    || self
                        .result
                        .functions
                        .keys()
                        .any(|name| name.starts_with(&prefix))
                    || self.effects.keys().any(|name| name.starts_with(&prefix));
                if !known {
                    self.error(
                        "P110",
                        format!("Module `{}` was not loaded.", import.module),
                        &statement.span,
                    );
                    continue;
                }
                if import.names.is_empty() {
                    let alias = import
                        .alias
                        .clone()
                        .unwrap_or_else(|| import.module.split('.').next_back().unwrap().into());
                    let namespace = self.namespaces.get_mut(module).unwrap();
                    if namespace
                        .aliases
                        .insert(alias.clone(), import.module.clone())
                        .is_some()
                        || namespace.names.contains_key(&alias)
                    {
                        self.error(
                            "P112",
                            format!("Duplicate imported name `{alias}`."),
                            &statement.span,
                        );
                    }
                } else {
                    for name in &import.names {
                        let canonical = format!("{}.{name}", import.module);
                        if import.module == "std.ui" && views::internal(name) && module != "std.ui"
                        {
                            self.error("P618", "This UI operation is private. Import a widget or use a view instead.", &statement.span);
                            continue;
                        }
                        let annotation = units.get(&import.module).is_some_and(|unit| {
                            unit.program
                                .macros
                                .iter()
                                .any(|decl| decl.name == *name && decl.exported)
                        });
                        if annotation && !annotation_names.insert(name.as_str()) {
                            self.error(
                                "P112",
                                format!("Duplicate imported annotation `{name}`."),
                                &statement.span,
                            );
                        }
                        if !self.known_symbol(&canonical) {
                            if annotation {
                                continue;
                            }
                            self.error(
                                "P100",
                                format!("No exported name `{canonical}`."),
                                &statement.span,
                            );
                            continue;
                        }
                        self.visible(&canonical, &statement.span);
                        if self
                            .namespaces
                            .get_mut(module)
                            .unwrap()
                            .names
                            .insert(name.clone(), canonical)
                            .is_some()
                        {
                            self.error(
                                "P112",
                                format!("Duplicate imported name `{name}`."),
                                &statement.span,
                            );
                        }
                    }
                }
            }
        }
        let mut prototype_units = units.iter().collect::<Vec<_>>();
        prototype_units.sort_by_key(|(module, _)| !self.trusted_modules.contains(*module));
        for (module, unit) in prototype_units {
            self.module = module.clone();
            for statement in &unit.program.statements {
                if let StmtKind::TypePrototype {
                    target,
                    methods,
                    exported,
                } = &statement.kind
                {
                    let target = self.resolve_type(target);
                    let base = type_name(&target);
                    self.result.symbols.insert(statement.id, base.clone());
                    for method in methods {
                        self.add_definition(
                            format!("{base}.{}", method.name),
                            *exported,
                            DefinitionKind::Function(method.clone()),
                            &method.span,
                        );
                    }
                }
            }
        }
    }

    pub(crate) fn known_symbol(&self, name: &str) -> bool {
        name == "std.data.RefinementError"
            || pear_runtime::primitive_type(name).is_some()
            || self.definitions.contains_key(name)
            || self.result.functions.contains_key(name)
            || self.effects.contains_key(name)
            || self.result.functions.values().any(|function| {
                function
                    .parameters
                    .iter()
                    .any(|parameter| contains_named(&parameter.ty, name))
                    || contains_named(&function.returns, name)
                    || function.fails.iter().any(|ty| contains_named(ty, name))
            })
    }

    pub(crate) fn resolve_declarations(&mut self) {
        for (name, definition) in self.definitions.clone() {
            self.module = definition.module.clone();
            if let DefinitionKind::Alias(alias) = definition.kind {
                self.generics = alias.type_parameters.iter().cloned().collect();
                if let Some(predicate) = &alias.target.refinement {
                    let mut base = alias.target.clone();
                    base.refinement = None;
                    let mut base = self.resolve_type(&base);
                    // Break a refinement cycle before checking predicates or field defaults.
                    let mut parent = &base;
                    while let Type::Named(target, _) = parent {
                        if target == &name {
                            self.error("P101", "Cyclic type alias.", &alias.target.span);
                            base = Type::Unknown;
                            break;
                        }
                        let Some(refinement) = self.result.refinements.get(target) else {
                            break;
                        };
                        parent = &refinement.base;
                    }
                    let (lower, upper) = refinement::bounds(predicate);
                    self.result.refinements.insert(
                        name.clone(),
                        Refinement {
                            name,
                            base,
                            predicate: predicate.as_ref().clone(),
                            lower,
                            upper,
                        },
                    );
                } else {
                    self.resolve_type(&alias.target);
                }
            }
        }
        for (name, definition) in self.definitions.clone() {
            self.module = definition.module.clone();
            match definition.kind {
                DefinitionKind::Class(class) => {
                    self.generics = class.type_parameters.iter().cloned().collect();
                    let mut fields = BTreeMap::new();
                    for field in &class.fields {
                        let ty = self.resolve_type(&field.annotation);
                        if fields
                            .insert(field.name.clone(), (ty, field.mutable))
                            .is_some()
                        {
                            self.error(
                                "P112",
                                format!("Duplicate field `{}`.", field.name),
                                &field.span,
                            );
                        }
                    }
                    let mut constructor = if let Some(constructor) = &class.constructor {
                        self.function_signature(constructor)
                    } else {
                        signature(Type::Unit)
                    };
                    if class.constructor.is_some() {
                        for parameter in &constructor.parameters {
                            fields
                                .entry(parameter.name.clone())
                                .or_insert((parameter.ty.clone(), !class.is_struct));
                        }
                    } else {
                        for field in &class.fields {
                            if field.default.is_none() {
                                constructor.parameters.push(ParameterType {
                                    name: field.name.clone(),
                                    ty: fields[&field.name].0.clone(),
                                    mode: Ownership::Ref,
                                });
                            }
                        }
                    }
                    constructor.returns = Type::Named(
                        name.clone(),
                        class
                            .type_parameters
                            .iter()
                            .cloned()
                            .map(Type::Variable)
                            .collect(),
                    );
                    constructor.type_parameters = class.type_parameters.clone();
                    self.result.functions.insert(name.clone(), constructor);
                    self.fields.insert(name, fields);
                }
                DefinitionKind::State(state) => {
                    self.result.functions.insert(
                        name.clone(),
                        signature(Type::State {
                            machine: name,
                            stage: Some(state.start.name),
                        }),
                    );
                }
                _ => {}
            }
        }
        let mut layouts = BTreeMap::new();
        for (name, definition) in self.definitions.clone() {
            self.module = definition.module.clone();
            match definition.kind {
                DefinitionKind::Class(class) if class.is_struct => {
                    let Some(constructor) = &class.constructor else {
                        continue;
                    };
                    for field in &constructor.parameters {
                        let ty = &self.fields[&name][&field.name].0;
                        if field.name == "self" {
                            self.error("P112", "A struct field cannot hide `self`.", &field.span);
                        } else if self
                            .struct_field_depth(ty, TYPE_DEPTH_LIMIT, &mut layouts)
                            .is_none()
                        {
                            self.error(
                                "P203",
                                format!(
                                    "Struct field `{}` needs immutable, copyable data without cycles (limit: {TYPE_DEPTH_LIMIT} levels). Found {ty}.",
                                    field.name
                                ),
                                &field.span,
                            );
                        }
                    }
                }
                DefinitionKind::Function(function) => {
                    if self.reused.contains(&format!("body:{name}"))
                        && let Some(previous) = self.previous_functions.get(&name)
                    {
                        self.result.functions.insert(name, previous.clone());
                        continue;
                    }
                    if self.reused.contains(&format!("type:{name}"))
                        && self.result.functions.contains_key(&name)
                    {
                        continue;
                    }
                    self.generics = function.type_parameters.iter().cloned().collect();
                    let parent = name
                        .rsplit_once('.')
                        .map(|(parent, _)| parent)
                        .unwrap_or("");
                    if let Some(Definition {
                        kind: DefinitionKind::Class(class),
                        ..
                    }) = self.definitions.get(parent)
                    {
                        self.generics.extend(class.type_parameters.iter().cloned());
                    }
                    let mut ty = self.function_signature(&function);
                    let native = self.definitions.get(parent).is_some_and(|definition| {
                        matches!(&definition.kind, DefinitionKind::Alias(alias)
                            if alias.type_parameters.is_empty() && alias.target.refinement.is_none())
                    });
                    let primitive = native || matches!(parent, "String" | "Int" | "Nat" | "Bool");
                    if self.fields.contains_key(parent) || primitive {
                        let receiver = if primitive {
                            Type::named(parent)
                        } else {
                            let args = self
                                .definitions
                                .get(parent)
                                .and_then(|definition| match &definition.kind {
                                    DefinitionKind::Class(class) => Some(
                                        class
                                            .type_parameters
                                            .iter()
                                            .cloned()
                                            .map(Type::Variable)
                                            .collect(),
                                    ),
                                    _ => None,
                                })
                                .unwrap_or_default();
                            Type::Named(parent.into(), args)
                        };
                        let fields = self
                            .fields
                            .get(parent)
                            .map(|fields| fields.keys().cloned().collect())
                            .unwrap_or_default();
                        let is_struct = self.is_struct(parent);
                        if is_struct && ty.parameters.iter().any(|p| p.name == "self") {
                            self.error(
                                "P112",
                                "A method parameter cannot hide `self`.",
                                &function.span,
                            );
                        }
                        let mutates = !is_struct
                            && function
                                .body
                                .as_ref()
                                .is_some_and(|body| flow::writes_receiver(body, &fields));
                        ty.parameters.insert(
                            0,
                            ParameterType {
                                name: "self".into(),
                                ty: receiver,
                                mode: if mutates {
                                    Ownership::Mut
                                } else {
                                    Ownership::Ref
                                },
                            },
                        );
                    }
                    if self.effects.contains_key(parent) {
                        ty.uses.insert(parent.into());
                        self.effects
                            .get_mut(parent)
                            .unwrap()
                            .insert(function.name.clone(), ty.clone());
                    }
                    self.result.functions.insert(name, ty);
                }
                DefinitionKind::Event {
                    machine,
                    transitions,
                } => {
                    if let Some(transition) = transitions.first() {
                        let mut ty = signature(Type::State {
                            machine: machine.clone(),
                            stage: Some(transition.target.name.clone()),
                        });
                        ty.parameters.push(ParameterType {
                            name: "state".into(),
                            ty: Type::State {
                                machine: machine.clone(),
                                stage: Some(transition.source.name.clone()),
                            },
                            mode: Ownership::Take,
                        });
                        for parameter in &transition.parameters {
                            ty.parameters.push(self.parameter_type(parameter));
                        }
                        for other in transitions.iter().skip(1) {
                            let parameters = other
                                .parameters
                                .iter()
                                .map(|parameter| self.parameter_type(parameter))
                                .collect::<Vec<_>>();
                            if parameters != ty.parameters[1..] {
                                self.error("P401", "An event must use the same parameter contract in every source stage.", &other.span);
                            }
                        }
                        if transition.guard.is_some() {
                            ty.fails.push(ty.parameters[0].ty.clone());
                        }
                        self.result.functions.insert(name, ty);
                    }
                }
                _ => {}
            }
        }
        for (name, refinement) in self.result.refinements.clone() {
            let mut ty = signature(Type::Named(name.clone(), vec![]));
            ty.parameters.push(ParameterType {
                name: "value".into(),
                ty: refinement.base,
                mode: Ownership::Ref,
            });
            ty.fails.push(Type::named("std.data.RefinementError"));
            self.result.functions.insert(format!("{name}.check"), ty);
        }
        self.generics.clear();
    }

    fn struct_field_depth(
        &self,
        ty: &Type,
        remaining: usize,
        layouts: &mut BTreeMap<String, usize>,
    ) -> Option<usize> {
        // Cache completed layouts only. A cycle exhausts the same budget as a deep chain.
        if let Type::Named(name, _) = ty
            && let Some(depth) = layouts.get(name)
        {
            return (*depth <= remaining).then_some(*depth);
        }
        let remaining = remaining.checked_sub(1)?;
        let mut depth = 1;
        let mut field = |ty: &Type| {
            depth = depth.max(1 + self.struct_field_depth(ty, remaining, layouts)?);
            Some(())
        };
        match ty {
            Type::Unit
            | Type::Bool
            | Type::Int
            | Type::Nat
            | Type::Float
            | Type::String
            | Type::Bytes
            | Type::Never => {}
            Type::Tuple(items) => items.iter().try_for_each(field)?,
            Type::Result(ok, error) => {
                field(ok)?;
                field(error)?;
            }
            Type::Named(name, items) if name == "Option" => {
                items.iter().try_for_each(field)?;
            }
            Type::Named(name, _) => {
                if let Some(refinement) = self.result.refinements.get(name) {
                    field(&refinement.base)?;
                } else if self.is_struct(name) {
                    self.fields[name]
                        .values()
                        .try_for_each(|(ty, _)| field(ty))?;
                } else {
                    return None;
                }
                layouts.insert(name.clone(), depth);
            }
            _ => return None,
        }
        Some(depth)
    }

    pub(crate) fn function_signature(&mut self, function: &FunctionDecl) -> FunctionType {
        let mut ty = signature(
            function
                .return_type
                .as_ref()
                .map(|annotation| self.resolve_type(annotation))
                .unwrap_or(Type::Unit),
        );
        ty.type_parameters = function.type_parameters.clone();
        let mut names = BTreeSet::new();
        let mut default_seen = false;
        for parameter in &function.parameters {
            if !names.insert(parameter.name.clone()) {
                self.error(
                    "P112",
                    format!("Duplicate parameter `{}`.", parameter.name),
                    &parameter.span,
                );
            }
            if parameter.default.is_some() {
                default_seen = true;
            } else if default_seen {
                self.error(
                    "P101",
                    "Required parameters must precede default parameters.",
                    &parameter.span,
                );
            }
            ty.parameters.push(self.parameter_type(parameter));
        }
        for effect in &function.uses {
            let canonical = self.resolve_effect(effect, &function.span);
            if let Some(canonical) = canonical {
                ty.uses.insert(canonical);
            }
        }
        ty.fails = function
            .fails
            .iter()
            .map(|error| self.resolve_type(error))
            .collect();
        ty
    }

    pub(crate) fn parameter_type(&mut self, parameter: &Parameter) -> ParameterType {
        let ty = if let Some(annotation) = &parameter.annotation {
            self.resolve_type(annotation)
        } else {
            self.error(
                "P101",
                format!("Parameter `{}` needs a type.", parameter.name),
                &parameter.span,
            );
            Type::Unknown
        };
        ParameterType {
            name: parameter.name.clone(),
            ty,
            mode: parameter.mode,
        }
    }

    pub(crate) fn resolve_effect(&mut self, name: &str, span: &Span) -> Option<String> {
        if let Some(canonical) = self.canonical(name)
            && self.effects.contains_key(&canonical)
        {
            self.visible(&canonical, span);
            return Some(canonical);
        }
        self.error(
            "P300",
            format!("`{name}` is not a declared effect. A module is not an effect."),
            span,
        );
        None
    }

    pub(crate) fn resolve_type(&mut self, annotation: &TypeExpr) -> Type {
        self.resolve_type_depth(annotation, 0)
    }

    fn resolve_type_depth(&mut self, annotation: &TypeExpr, depth: usize) -> Type {
        if depth >= TYPE_DEPTH_LIMIT {
            self.error("P101", "Cyclic type alias.", &annotation.span);
            return Type::Unknown;
        }
        if let Some(function) = &annotation.function {
            let mut ty = signature(self.resolve_type_depth(&function.returns, depth + 1));
            for (mode, parameter) in &function.parameters {
                ty.parameters.push(ParameterType {
                    name: String::new(),
                    mode: *mode,
                    ty: self.resolve_type_depth(parameter, depth + 1),
                });
            }
            if let Some(effect) = &function.uses
                && let Some(name) = self.resolve_effect(effect, &annotation.span)
            {
                ty.uses.insert(name);
            }
            if let Some(error) = &function.fails {
                ty.fails.push(self.resolve_type_depth(error, depth + 1));
            }
            return Type::Function(Box::new(ty));
        }
        let arguments = annotation
            .arguments
            .iter()
            .map(|argument| self.resolve_type_depth(argument, depth + 1))
            .collect::<Vec<_>>();
        if self.generics.contains(&annotation.name) {
            if !arguments.is_empty() {
                self.error(
                    "P101",
                    "A type parameter does not take type arguments.",
                    &annotation.span,
                );
            }
            return Type::Variable(annotation.name.clone());
        }
        let primitive = Type::named(&annotation.name);
        if !matches!(primitive, Type::Named(..)) {
            if !arguments.is_empty() {
                self.error(
                    "P101",
                    "This primitive type does not take type arguments.",
                    &annotation.span,
                );
            }
            return primitive;
        }
        let arity = match annotation.name.as_str() {
            "List" | "Set" | "Task" | "Option" => Some(1),
            "Map" | "Result" => Some(2),
            "Tuple" => Some(arguments.len()),
            _ => None,
        };
        if let Some(arity) = arity {
            if arguments.len() != arity {
                self.error(
                    "P101",
                    format!("`{}` expects {arity} type arguments.", annotation.name),
                    &annotation.span,
                );
                return Type::Unknown;
            }
            return match annotation.name.as_str() {
                "Result" => Type::Result(
                    Box::new(arguments[0].clone()),
                    Box::new(arguments[1].clone()),
                ),
                "Task" => Type::Task(Box::new(arguments[0].clone())),
                "Tuple" => Type::Tuple(arguments),
                name => Type::Named(name.into(), arguments),
            };
        }
        if let Some((machine, stage)) = annotation.name.rsplit_once('.')
            && let Some(canonical) = self.canonical(machine)
            && let Some(Definition {
                kind: DefinitionKind::State(state),
                ..
            }) = self.definitions.get(&canonical)
        {
            let declared = state.start.name == stage
                || state.transitions.iter().any(|transition| {
                    transition.source.name == stage || transition.target.name == stage
                });
            if !declared {
                self.error(
                    "P401",
                    format!("Unknown stage `{stage}` in `{canonical}`."),
                    &annotation.span,
                );
                return Type::Unknown;
            }
            if !arguments.is_empty() {
                self.error(
                    "P101",
                    "A concrete stage does not take type arguments.",
                    &annotation.span,
                );
            }
            self.visible(&canonical, &annotation.span);
            self.dependency(&canonical);
            return Type::State {
                machine: canonical,
                stage: Some(stage.into()),
            };
        }
        let canonical = self.canonical(&annotation.name).or_else(|| {
            self.known_symbol(&annotation.name)
                .then(|| annotation.name.clone())
        });
        let Some(canonical) = canonical else {
            self.error(
                "P100",
                format!("Unknown type `{}`.", annotation.name),
                &annotation.span,
            );
            return Type::Unknown;
        };
        self.visible(&canonical, &annotation.span);
        self.dependency(&canonical);
        if let Some((arity, ty)) = pear_runtime::primitive_type(&canonical) {
            if arguments.len() != arity {
                self.error(
                    "P101",
                    "Wrong number of runtime type arguments.",
                    &annotation.span,
                );
                return Type::Unknown;
            }
            return substitute(&ty, &["T".into()].into_iter().zip(arguments).collect());
        }
        match self
            .definitions
            .get(&canonical)
            .cloned()
            .map(|definition| definition.kind)
        {
            Some(DefinitionKind::Alias(alias)) => {
                if arguments.len() != alias.type_parameters.len() {
                    self.error(
                        "P101",
                        format!("Wrong number of type arguments for `{canonical}`."),
                        &annotation.span,
                    );
                }
                if alias.target.refinement.is_some() {
                    Type::Named(canonical, arguments)
                } else {
                    let substitutions = alias
                        .type_parameters
                        .iter()
                        .cloned()
                        .zip(arguments)
                        .collect();
                    let old = self.generics.clone();
                    self.generics.extend(alias.type_parameters.iter().cloned());
                    let old_module = self.module.clone();
                    self.module = self.definitions[&canonical].module.clone();
                    let ty = self.resolve_type_depth(&alias.target, depth + 1);
                    self.module = old_module;
                    self.generics = old;
                    substitute(&ty, &substitutions)
                }
            }
            Some(DefinitionKind::Class(class)) => {
                if arguments.len() != class.type_parameters.len() {
                    self.error(
                        "P101",
                        format!("Wrong number of type arguments for `{canonical}`."),
                        &annotation.span,
                    );
                }
                Type::Named(canonical, arguments)
            }
            Some(DefinitionKind::State(_)) => Type::State {
                machine: canonical,
                stage: None,
            },
            Some(
                DefinitionKind::Function(_)
                | DefinitionKind::Effect
                | DefinitionKind::Event { .. }
                | DefinitionKind::Value,
            ) => {
                self.error(
                    "P101",
                    format!("`{canonical}` is not a type."),
                    &annotation.span,
                );
                Type::Unknown
            }
            None => Type::Named(canonical, arguments),
        }
    }
}

pub(crate) fn type_name(ty: &Type) -> String {
    match ty {
        Type::Named(name, _) => name.clone(),
        Type::State { machine, .. } => machine.clone(),
        _ => ty.to_string(),
    }
}

fn contains_named(ty: &Type, name: &str) -> bool {
    match ty {
        Type::Named(current, arguments) => {
            current == name || arguments.iter().any(|ty| contains_named(ty, name))
        }
        Type::Tuple(items) => items.iter().any(|ty| contains_named(ty, name)),
        Type::Result(a, b) => contains_named(a, name) || contains_named(b, name),
        Type::Task(value) => contains_named(value, name),
        _ => false,
    }
}

pub(crate) fn substitute(ty: &Type, substitutions: &BTreeMap<String, Type>) -> Type {
    match ty {
        Type::Variable(name) => substitutions
            .get(name)
            .cloned()
            .unwrap_or_else(|| ty.clone()),
        Type::Named(name, args) => Type::Named(
            name.clone(),
            args.iter()
                .map(|ty| substitute(ty, substitutions))
                .collect(),
        ),
        Type::Tuple(items) => Type::Tuple(
            items
                .iter()
                .map(|ty| substitute(ty, substitutions))
                .collect(),
        ),
        Type::Result(a, b) => Type::Result(
            Box::new(substitute(a, substitutions)),
            Box::new(substitute(b, substitutions)),
        ),
        Type::Task(value) => Type::Task(Box::new(substitute(value, substitutions))),
        Type::Function(function) => {
            let mut function = function.as_ref().clone();
            for parameter in &mut function.parameters {
                parameter.ty = substitute(&parameter.ty, substitutions);
            }
            function.returns = substitute(&function.returns, substitutions);
            function.fails = function
                .fails
                .iter()
                .map(|ty| substitute(ty, substitutions))
                .collect();
            Type::Function(Box::new(function))
        }
        ty => ty.clone(),
    }
}
