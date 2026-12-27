use super::*;

type Result<T> = std::result::Result<T, Diagnostic>;
const MODULE_LIMIT: usize = 1024 * 1024;

fn error(site: &Span, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error("P070", message, site.clone())
}

/// Expand before preparing cache keys. Direct checker clients use the same pass.
pub fn expand_macros(
    entry: &mut ModuleUnit,
    modules: &mut BTreeMap<String, ModuleUnit>,
) -> std::result::Result<(), Vec<Diagnostic>> {
    let mut declarations = BTreeMap::new();
    for unit in std::iter::once(&*entry).chain(modules.values()) {
        if unit.program.annotations.len() > 4096 {
            return Err(vec![error(
                &unit.program.span,
                "A module can have at most 4096 annotations.",
            )]);
        }
        for decl in &unit.program.macros {
            let key = (module_name(unit), decl.name.clone());
            if declarations.insert(key, decl.clone()).is_some() {
                return Err(vec![error(
                    &decl.span,
                    format!("Duplicate annotation `{}`.", decl.name),
                )]);
            }
        }
    }
    for ((module, _), decl) in &declarations {
        validate(module, decl, &declarations).map_err(|e| vec![e])?;
    }
    for unit in std::iter::once(entry).chain(modules.values_mut()) {
        if unit
            .program
            .annotations
            .iter()
            .any(|a| a.expansion.is_none())
        {
            expand_unit(unit, &declarations).map_err(|e| vec![e])?;
        }
    }
    Ok(())
}

fn validate(module: &str, decl: &MacroDecl, declarations: &Declarations) -> Result<()> {
    let mut names = BTreeSet::new();
    let mut optional = false;
    for param in &decl.parameters {
        if param.mode != Ownership::Ref
            || (optional && param.default.is_none())
            || !matches!(&param.annotation, Some(t) if t.arguments.is_empty()
                && t.refinement.is_none() && matches!(t.name.as_str(), "String" | "Bool" | "Nat" | "Int"))
            || matches!(
                param.name.as_str(),
                "target" | "name" | "members" | "values" | "each" | "member"
            )
            || !names.insert(param.name.as_str())
        {
            return Err(error(
                &param.span,
                "Use distinct String, Bool, Nat, or Int parameters. Put optional parameters last. Do not use reserved slots, mut, or take.",
            ));
        }
        if let Some(default) = &param.default {
            optional = true;
            literal(default, &param.annotation.as_ref().unwrap().name)?;
        }
    }
    validate_parts(module, decl, declarations, &decl.template, None)
}

fn validate_parts(
    module: &str,
    decl: &MacroDecl,
    declarations: &Declarations,
    parts: &[TemplatePart],
    member: Option<&MacroDecl>,
) -> Result<()> {
    for part in parts {
        match part {
            TemplatePart::Slot(slot)
                if !slot.ends_with("$target")
                    && slot != "$name"
                    && !(member.is_some() && slot == "$member")
                    && !slot
                        .strip_prefix('$')
                        .is_some_and(|key| decl.parameters.iter().any(|p| p.name == key)) =>
            {
                return Err(error(&decl.span, format!("Unknown macro slot `{slot}`.")));
            }
            TemplatePart::MemberValue(name)
                if !member.is_some_and(|tag| tag.parameters.iter().any(|p| &p.name == name)) =>
            {
                return Err(error(
                    &decl.span,
                    format!("Use $value({name}) inside $each for a matching parameter."),
                ));
            }
            TemplatePart::Members { annotation, .. } | TemplatePart::Each { annotation, .. } => {
                if decl.target != AnnotationTarget::Class || member.is_some() {
                    return Err(error(
                        &decl.span,
                        "Use member queries only in a class macro. Do not nest queries.",
                    ));
                }
                let tag = declarations
                    .get(&(module.into(), annotation.clone()))
                    .filter(|tag| {
                        matches!(
                            tag.target,
                            AnnotationTarget::Field | AnnotationTarget::Method
                        )
                    })
                    .ok_or_else(|| {
                        error(
                            &decl.span,
                            format!("Unknown member annotation `{annotation}`."),
                        )
                    })?;
                match part {
                    TemplatePart::Each { body, .. } => {
                        validate_parts(module, decl, declarations, body, Some(tag))?
                    }
                    TemplatePart::Members {
                        parameter: Some(p), ..
                    } if !tag.parameters.iter().any(|arg| &arg.name == p) => {
                        return Err(error(
                            &decl.span,
                            format!("Unknown parameter `{p}` for `{annotation}`."),
                        ));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn quoted(text: &str) -> String {
    format!(
        "\"{}\"",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
            .replace('\t', "\\t")
            .replace('\0', "\\0")
    )
}

fn literal(value: &Expr, ty: &str) -> Result<String> {
    let invalid = || {
        error(
            &value.span,
            format!("Supply a positional {ty} literal. Macro arguments cannot run code."),
        )
    };
    Ok(match (&value.kind, ty) {
        (ExprKind::Literal(Literal::String(value)), "String") => quoted(value),
        (ExprKind::Literal(Literal::Bool(value)), "Bool") => value.to_string(),
        (ExprKind::Literal(Literal::Int(value)), "Int") if *value < 0 => format!("({value})"),
        (ExprKind::Literal(Literal::Int(value)), "Int") => value.to_string(),
        (ExprKind::Unary { operator, operand }, "Int") if operator == "-" => {
            let ExprKind::Literal(Literal::Int(value)) = operand.kind else {
                return Err(invalid());
            };
            format!("({})", value.checked_neg().ok_or_else(invalid)?)
        }
        (ExprKind::Literal(Literal::Int(value)), "Nat") if *value >= 0 => format!("{value}n"),
        (ExprKind::Literal(Literal::Nat(value)), "Nat") => format!("{value}n"),
        _ => return Err(invalid()),
    })
}

pub fn is_test(site: &Annotation) -> bool {
    site.expansion
        .as_ref()
        .is_some_and(|e| e.qualified_name == "std.testing.test")
}

fn check_test(function: Option<&FunctionDecl>, site: &Annotation) -> Result<()> {
    if !function.is_some_and(|f| {
        f.body.is_some()
            && f.type_parameters.is_empty()
            && f.parameters.is_empty()
            && f.return_type.as_ref().is_none_or(|t| t.name == "Unit")
    }) {
        return Err(error(
            &site.span,
            "@test needs a top-level, non-generic function with no parameters and a Unit result.",
        ));
    }
    if site.arguments.first().is_some_and(|arg| matches!(&arg.value.kind, ExprKind::Literal(Literal::String(s)) if s.trim().is_empty())) {
        return Err(error(&site.span, "Use @test or @test(\"description\")."));
    }
    Ok(())
}

type Declarations = BTreeMap<(String, String), MacroDecl>;

struct Binding<'a> {
    site: &'a Annotation,
    module: &'a str,
    decl: &'a MacroDecl,
    values: BTreeMap<&'a str, String>,
}

fn arguments<'a>(
    site: &Annotation,
    decl: &'a MacroDecl,
    remaining: &mut usize,
) -> Result<BTreeMap<&'a str, String>> {
    let required = decl
        .parameters
        .iter()
        .take_while(|p| p.default.is_none())
        .count();
    if decl.target != site.kind
        || !(required..=decl.parameters.len()).contains(&site.arguments.len())
    {
        return Err(error(
            &site.span,
            format!(
                "@{} requires a {:?} and {} required argument(s), {} total.",
                site.name,
                decl.target,
                required,
                decl.parameters.len()
            ),
        ));
    }
    let mut values = BTreeMap::new();
    for (i, param) in decl.parameters.iter().enumerate() {
        let value = match site.arguments.get(i) {
            Some(arg) if arg.mode == Ownership::Ref && arg.label.is_none() => &arg.value,
            Some(arg) => {
                return Err(error(
                    &arg.value.span,
                    "Supply positional literals without mut or take.",
                ));
            }
            None => param.default.as_ref().unwrap(),
        };
        let text = literal(value, &param.annotation.as_ref().unwrap().name)?;
        *remaining = remaining.checked_sub(text.len()).ok_or_else(|| {
            error(
                &site.span,
                "Annotation arguments, including defaults, exceed 1 MiB in this module.",
            )
        })?;
        values.insert(param.name.as_str(), text);
    }
    Ok(values)
}

type Members<'a> = BTreeMap<(&'a str, &'a str, &'a str), Vec<&'a Binding<'a>>>;

struct Output<'a> {
    source: String,
    remaining: &'a mut usize,
    site: &'a Span,
}

impl Output<'_> {
    fn append(&mut self, text: &str) -> Result<()> {
        *self.remaining = self
            .remaining
            .checked_sub(text.len())
            .ok_or_else(|| error(self.site, "Macro output exceeds 1 MiB in this module."))?;
        self.source.push_str(text);
        Ok(())
    }

    fn render(
        &mut self,
        parts: &[TemplatePart],
        binding: &Binding,
        members: &Members,
        member: Option<&Binding>,
    ) -> Result<()> {
        let site = binding.site;
        for part in parts {
            match part {
                TemplatePart::Text(text) => self.append(text)?,
                TemplatePart::Slot(slot) => {
                    if let Some(prefix) = slot.strip_suffix("$target") {
                        self.append(prefix)?;
                        self.append(&site.target)?;
                    } else if slot == "$name" {
                        self.append(&quoted(&site.target))?;
                    } else if slot == "$member" {
                        self.append(&member.unwrap().site.target)?;
                    } else {
                        self.append(&binding.values[&slot[1..]])?;
                    }
                }
                TemplatePart::MemberValue(p) => self.append(&member.unwrap().values[p.as_str()])?,
                TemplatePart::Each { annotation, .. }
                | TemplatePart::Members { annotation, .. } => {
                    let matched = members
                        .get(&(&site.target, binding.module, annotation))
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    if let TemplatePart::Members { parameter, .. } = part {
                        self.append("[")?;
                        for (i, item) in matched.iter().enumerate() {
                            if i != 0 {
                                self.append(", ")?;
                            }
                            if let Some(p) = parameter {
                                self.append(&item.values[p.as_str()])?;
                            } else {
                                self.append(&quoted(&item.site.target))?;
                            }
                        }
                        self.append("]")?;
                    } else if let TemplatePart::Each { body, .. } = part {
                        for item in matched {
                            self.render(body, binding, members, Some(item))?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

fn expand_unit(unit: &mut ModuleUnit, declarations: &Declarations) -> Result<()> {
    let module = module_name(unit);
    let program = &mut unit.program;
    let mut imports = BTreeMap::new();
    let mut classes = BTreeMap::new();
    // Function-target macros also apply to views, but a view takes an
    // implicit UI builder after lowering and cannot be a standalone @test.
    let mut test_targets = BTreeMap::new();
    for (index, statement) in program.statements.iter().enumerate() {
        match &statement.kind {
            StmtKind::Import(import) if !import.runtime_binding => {
                if import.names.is_empty() {
                    let name = import
                        .alias
                        .as_deref()
                        .unwrap_or_else(|| import.module.rsplit('.').next().unwrap());
                    if imports
                        .insert(name.to_owned(), (&import.module, false))
                        .is_some()
                    {
                        return Err(Diagnostic::error(
                            "P112",
                            format!("Duplicate imported name `{name}`."),
                            statement.span.clone(),
                        ));
                    }
                } else {
                    for name in &import.names {
                        if imports
                            .insert(name.clone(), (&import.module, true))
                            .is_some()
                            || declarations.contains_key(&(module.clone(), name.clone()))
                        {
                            return Err(Diagnostic::error(
                                "P112",
                                format!("Duplicate imported name `{name}`."),
                                statement.span.clone(),
                            ));
                        }
                    }
                }
            }
            StmtKind::Class(class) => {
                classes.insert(class.name.clone(), index);
            }
            StmtKind::Function(f) => {
                test_targets.insert(&f.name, Some(f));
            }
            StmtKind::View(view) => {
                test_targets.insert(&view.function.name, None);
            }
            _ => {}
        }
    }
    let mut seen = BTreeSet::new();
    let mut resolved = Vec::new();
    let mut argument_budget = MODULE_LIMIT;
    for site in &program.annotations {
        let (head, tail) = site.name.split_once('.').unwrap_or((&site.name, ""));
        let key = match imports.get(head) {
            Some((source, true)) => ((*source).clone(), site.name.clone()),
            Some((source, false)) if !tail.is_empty() => ((*source).clone(), tail.into()),
            _ => (module.clone(), site.name.clone()),
        };
        let Some((key, decl)) = declarations.get_key_value(&key) else {
            return Err(error(
                &site.span,
                if site.name == "test" {
                    "Unknown annotation `@test`. Use `import std.testing.{test}`.".into()
                } else {
                    format!("Unknown annotation `@{}`.", site.name)
                },
            ));
        };
        if !seen.insert((&site.owner, &site.target, key)) {
            return Err(error(
                &site.span,
                format!("Duplicate @{} on `{}`.", site.name, site.target),
            ));
        }
        if key.0 != module && !decl.exported {
            return Err(error(&site.span, format!("`@{}` is private.", site.name)));
        }
        let values = arguments(site, decl, &mut argument_budget)?;
        if key.0 == "std.testing" && key.1 == "test" {
            if matches!(test_targets.get(&site.target), Some(None)) {
                return Err(error(
                    &site.span,
                    "Put @test on a function, not a view. Call ui.test(view { ... }) inside the function.",
                ));
            }
            check_test(test_targets.get(&site.target).copied().flatten(), site)?;
        }
        resolved.push(Binding {
            site,
            module: &key.0,
            decl,
            values,
        });
    }

    let mut members = Members::new();
    for binding in &resolved {
        if let Some(owner) = &binding.site.owner {
            members
                .entry((owner, binding.module, &binding.decl.name))
                .or_default()
                .push(binding);
        }
    }
    let mut remaining = MODULE_LIMIT;
    let mut additions = vec![];
    for binding in &resolved {
        let site = binding.site;
        let decl = binding.decl;
        let mut output = Output {
            source: String::new(),
            remaining: &mut remaining,
            site: &site.span,
        };
        output.render(&decl.template, binding, &members, None)?;
        let source = output.source;
        let statements = if source.is_empty() {
            vec![]
        } else {
            let expanded = pear_parser::parse_expansion_program(&source, &site.span)
                .map_err(|mut errors| errors.remove(0))?;
            program.has_views |= expanded.has_views;
            expanded.statements
        };
        let qualified_name = format!("{}.{}", binding.module, decl.name);
        additions.push((
            Expansion {
                qualified_name,
                definition: decl.span.clone(),
                source,
                names: vec![],
            },
            statements,
        ));
    }
    for (site, (mut expansion, statements)) in program.annotations.iter_mut().zip(additions) {
        for statement in statements {
            let StmtKind::Function(function) = statement.kind else {
                unreachable!()
            };
            if site.kind == AnnotationTarget::Function {
                expansion.names.push(function.name.clone());
                program.statements.push(Stmt {
                    kind: StmtKind::Function(function),
                    ..statement
                });
            } else {
                let owner = site.owner.as_ref().unwrap_or(&site.target);
                let StmtKind::Class(class) = &mut program.statements[classes[owner]].kind else {
                    unreachable!()
                };
                if class.fields.iter().any(|field| field.name == function.name)
                    || class
                        .constructor
                        .as_ref()
                        .is_some_and(|c| c.parameters.iter().any(|p| p.name == function.name))
                {
                    return Err(Diagnostic::error(
                        "P112",
                        format!(
                            "Generated method `{}` conflicts with a field of `{owner}`.",
                            function.name
                        ),
                        site.span.clone(),
                    ));
                }
                expansion.names.push(format!("{owner}.{}", function.name));
                class.methods.push(function);
            }
        }
        site.expansion = Some(expansion);
    }
    Ok(())
}

pub(super) fn explain(program: &mut CheckedProgram) {
    for diagnostic in &mut program.diagnostics {
        if let Some(site) = std::iter::once(&program.entry)
            .chain(program.modules.values())
            .flat_map(|unit| &unit.program.annotations)
            .find(|a| {
                a.span == diagnostic.span
                    && a.expansion.as_ref().is_some_and(|e| !e.names.is_empty())
            })
        {
            let definition = &site.expansion.as_ref().unwrap().definition;
            diagnostic.notes.push(format!(
                "Generated by @{} at {}:{}.",
                site.name, definition.file, definition.start.line
            ));
            diagnostic.edit = None;
            diagnostic.review = false;
        }
    }
}
