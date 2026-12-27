use super::*;
use ownership::Place;

pub(crate) type RowChanges = BTreeSet<Place>;

// Earlier guards can fail after writing. Only opposite Boolean literals
// are treated as disjoint: distinct numeric literals can match the same value.
#[derive(Default)]
pub(crate) struct GuardWrites<'a>(Vec<(&'a PatternKind, RowChanges)>);

impl<'a> GuardWrites<'a> {
    pub(crate) fn enter(&self, pattern: &PatternKind, changes: &mut Option<RowChanges>) {
        if let Some(changes) = changes {
            for (prior, writes) in &self.0 {
                if !matches!((prior, pattern),
                    (PatternKind::Literal(Literal::Bool(a)), PatternKind::Literal(Literal::Bool(b))) if a != b)
                {
                    changes.extend(writes.iter().cloned());
                }
            }
        }
    }

    pub(crate) fn record(&mut self, pattern: &'a PatternKind, changes: &Option<RowChanges>) {
        if let Some(changes) = changes.as_ref().filter(|c| !c.is_empty()) {
            self.0.push((pattern, changes.clone()));
        }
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
        .map(|loan| loan.place.clone())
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
        .any(|p| invalidates(p, &list))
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
            .any(|p| invalidates(p, list))
        {
            checker.error("P204", STALE_ROW, &span.clone());
        }
    }
}
