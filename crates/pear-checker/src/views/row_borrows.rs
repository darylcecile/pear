use super::*;
use ownership::Place;

// Keep the source of a borrow: two different guards can change the same list.
pub(crate) type RowChanges = BTreeSet<(NodeId, Place)>;

// A failed guard can change the list before a later, overlapping arm runs.
#[derive(Default)]
pub(crate) struct GuardWrites<'a>(Vec<(&'a PatternKind, RowChanges)>);

impl<'a> GuardWrites<'a> {
    pub(crate) fn enter(&self, pattern: &PatternKind, changes: &mut Option<RowChanges>) {
        if let Some(changes) = changes {
            for (prior, writes) in &self.0 {
                if !disjoint(prior, pattern) {
                    changes.extend(writes.iter().cloned());
                }
            }
        }
    }

    pub(crate) fn record(
        &mut self,
        pattern: &'a PatternKind,
        before: Option<RowChanges>,
        after: &Option<RowChanges>,
    ) {
        if let (Some(before), Some(after)) = (before, after) {
            let writes: RowChanges = after.difference(&before).cloned().collect();
            if !writes.is_empty() {
                self.0.push((pattern, writes));
            }
        }
    }

    pub(crate) fn matched(&mut self, pattern: &PatternKind) {
        self.0.retain(|(prior, _)| !covers(pattern, prior));
    }
}

fn disjoint(a: &PatternKind, b: &PatternKind) -> bool {
    match (a, b) {
        (PatternKind::Literal(a), PatternKind::Literal(b)) => a != b,
        (PatternKind::Variant { name: a, .. }, PatternKind::Variant { name: b, .. }) => a != b,
        _ => false,
    }
}

fn covers(a: &PatternKind, b: &PatternKind) -> bool {
    match (a, b) {
        (PatternKind::Wildcard | PatternKind::Name(_), _) => true,
        (PatternKind::Literal(a), PatternKind::Literal(b)) => a == b,
        (
            PatternKind::Variant {
                name: a,
                arguments: x,
            },
            PatternKind::Variant {
                name: b,
                arguments: y,
            },
        ) if a == b => x.iter().zip(y).all(|(a, b)| covers(&a.kind, &b.kind)),
        _ => false,
    }
}

const STALE_ROW: &str =
    "This row is no longer valid. Use it before changing, taking or mutably borrowing its list.";

// The child has already run when its caller's forwarded handler fires.
pub(crate) fn record_widget_borrows(
    checker: &mut Checker,
    callee: &Expr,
    name: Option<&str>,
    signature: &FunctionType,
    call: u64,
) {
    if !checker.emit
        || checker.environment.row_changes.is_some()
        || !generated(callee)
        || !name.is_some_and(|n| {
            implementation_function(n, signature)
                && n.strip_prefix("std.ui.").is_none_or(|n| !internal(n))
        })
    {
        return;
    }
    checker.view_calls.widget_borrows = checker
        .environment
        .loans
        .iter()
        .filter(|loan| loan.borrower == call && loan.mode != Ref)
        .map(|loan| (callee.id, loan.place.clone()))
        .collect();
}

pub(crate) fn action_row_changes(checker: &Checker, condition: &Expr) -> Option<RowChanges> {
    if checker.emit
        && matches!(&condition.kind, ExprKind::Call {callee, ..} if matches!(&callee.kind, ExprKind::Name(n) if n == "$widgets$.fired"))
        && checker
            .environment
            .scopes
            .iter()
            .any(|scope| scope.keys().any(|n| n.starts_with("$mut_index$")))
    {
        Some(checker.view_calls.widget_borrows.clone())
    } else {
        None
    }
}

fn invalidates(changed: &Place, list: &Place) -> bool {
    changed.projections.len() <= list.projections.len() && changed.overlaps(list)
}

pub(crate) fn check_row_index(checker: &mut Checker, list: &Expr, index: &Expr, span: &Span) {
    if !matches!(&index.kind, ExprKind::Name(n) if n.starts_with("$mut_index$")) {
        return;
    }
    let Some((list, _)) = checker.place(list) else {
        return;
    };
    if checker
        .environment
        .row_changes
        .iter()
        .flatten()
        .any(|(_, p)| invalidates(p, &list))
    {
        checker.error("P204", STALE_ROW, span);
    }
    checker.view_calls.row_uses.push((list, span.clone()));
}

pub(crate) fn check_row_back_edge(checker: &mut Checker, start: usize, continuing: &[Environment]) {
    for i in start..checker.view_calls.row_uses.len() {
        let (list, span) = &checker.view_calls.row_uses[i];
        if continuing
            .iter()
            .filter_map(|e| e.row_changes.as_ref())
            .flatten()
            .any(|(_, p)| invalidates(p, list))
        {
            checker.error("P204", STALE_ROW, &span.clone());
        }
    }
}
