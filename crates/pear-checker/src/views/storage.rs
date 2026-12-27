use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stored {
    Key,
    State,
    Cache,
}

impl Stored {
    fn prefix(self) -> &'static str {
        match self {
            Self::Key => "$ui-key:",
            Self::State => "$ui-state:",
            Self::Cache => "$ui-cache:",
        }
    }
}

pub(crate) fn check_storage_contracts(
    checker: &mut Checker,
    callee: &Expr,
    sig: &FunctionType,
    substitutions: &BTreeMap<String, Type>,
    args: &[Argument],
) {
    if let ExprKind::Name(name) = &callee.kind
        && matches!(name.as_str(), "$list_len$" | "$mut_list_len$")
        && let Some(list) = args.first()
        && !matches!(checker.result.types.get(&list.value.id), Some(Type::Named(n, _)) if n == "List")
    {
        checker.error(
            "P616",
            "Use a List in a keyed, indexed or lazy view loop.",
            &list.value.span,
        );
    }
    if let ExprKind::Name(name) = &callee.kind
        && let Some(rule) = match name.as_str() {
            "$widgets$.restore" | "$widgets$.keep" => Some(Stored::State),
            "$widgets$.key" => Some(Stored::Key),
            "$widgets$.reuse" => Some(Stored::Cache),
            _ => None,
        }
        && let Some(value) = args.last()
        && let Some(ty) = checker.result.types.get(&value.value.id).cloned()
    {
        validate_stored_type(checker, &ty, rule, &value.value.span, &mut BTreeSet::new());
    }
    for contract in &sig.call_contracts {
        for rule in [Stored::Key, Stored::State, Stored::Cache] {
            if let Some(var) = contract.strip_prefix(rule.prefix())
                && let Some(ty) = substitutions.get(var)
            {
                validate_stored_type(checker, ty, rule, &callee.span, &mut BTreeSet::new());
            }
        }
    }
}

fn validate_stored_type(
    checker: &mut Checker,
    ty: &Type,
    rule: Stored,
    span: &Span,
    visiting: &mut BTreeSet<String>,
) {
    if let Type::Variable(n) = ty {
        if let Some(c) = &mut checker.context {
            c.inferred_contracts.insert(format!("{}{n}", rule.prefix()));
        }
        return;
    }
    if rule == Stored::Key {
        if !matches!(checker.base_type(ty), Type::Int | Type::Nat | Type::String) {
            checker.error("P616", "Use an Int, Nat or String for the row key.", span);
        }
        return;
    }
    if rule == Stored::Cache && (checker.linear_type(ty) || matches!(ty, Type::Function(_))) {
        checker.error(
            "P612",
            "Pear cannot copy this input for comparison. Pass plain data or remove `cached`.",
            span,
        );
        return;
    }
    match ty {
        Type::Unknown => checker.error(
            "P613",
            "Give saved data an explicit type, for example `var names: List[String] = []`.",
            span,
        ),
        Type::Task(_) => checker.error(
            "P613",
            "A task cannot live in saved view state. Await it in an action.",
            span,
        ),
        Type::Function(_) if checker.has_local_captures(ty) => checker.error(
            "P613",
            "A saved function cannot borrow local data. Keep it inside the action.",
            span,
        ),
        Type::Named(name, _)
            if matches!(
                name.as_str(),
                "std.ui.View" | "std.ui.Action" | "std.ui.Painter" | "std.ui.Ui"
            ) =>
        {
            checker.error(
                "P613",
                "This UI value lasts for one call. Do not save it in a view.",
                span,
            )
        }
        Type::Tuple(items) | Type::Named(_, items) => {
            for item in items {
                validate_stored_type(checker, item, rule, span, visiting);
            }
            if let Type::Named(name, _) = ty
                && visiting.insert(name.clone())
            {
                if let Some(Definition {
                    kind: DefinitionKind::Class(c),
                    ..
                }) = checker.definitions.get(name)
                {
                    let subs = c
                        .type_parameters
                        .iter()
                        .cloned()
                        .zip(items.iter().cloned())
                        .collect();
                    let fields = checker
                        .fields
                        .get(name)
                        .into_iter()
                        .flat_map(|m| m.values())
                        .map(|(t, _)| declarations::substitute(t, &subs))
                        .collect::<Vec<_>>();
                    for field in fields {
                        validate_stored_type(checker, &field, rule, span, visiting);
                    }
                }
                visiting.remove(name);
            }
        }
        Type::Result(a, b) => {
            validate_stored_type(checker, a, rule, span, visiting);
            validate_stored_type(checker, b, rule, span, visiting);
        }
        Type::State { machine, stage } if visiting.insert(machine.clone()) => {
            let fields = checker
                .state_fields
                .get(machine)
                .into_iter()
                .flatten()
                .filter(|(name, _)| stage.as_ref().is_none_or(|s| s == *name))
                .flat_map(|(_, fs)| fs.iter().cloned())
                .collect::<Vec<_>>();
            for field in fields {
                validate_stored_type(checker, &field, rule, span, visiting);
            }
            visiting.remove(machine);
        }
        _ => {}
    }
}

pub(super) fn check_site_type(checker: &mut Checker, e: &Expr, states: &mut BTreeMap<u64, Type>) {
    let ExprKind::Call {
        callee, arguments, ..
    } = &e.kind
    else {
        return;
    };
    if !matches!(&callee.kind, ExprKind::Name(n) if n == "$widgets$.restore" || n == "$widgets$.keep")
    {
        return;
    }
    let [_, site, value] = arguments.as_slice() else {
        return;
    };
    let ExprKind::Literal(Literal::Nat(site)) = site.value.kind else {
        return;
    };
    if let Some(actual) = checker.result.types.get(&value.value.id)
        && states.entry(site).or_insert_with(|| actual.clone()) != actual
    {
        checker.error(
            "P613",
            "Saved state must keep its original type. Store the new value in a different variable.",
            &value.value.span,
        );
    }
}
