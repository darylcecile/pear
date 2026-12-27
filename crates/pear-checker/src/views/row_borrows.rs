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

fn stale_row(checker: &mut Checker, span: &Span) {
    if !checker
        .result
        .diagnostics
        .iter()
        .any(|d| d.span == *span && d.message == STALE_ROW)
    {
        checker.error("P204", STALE_ROW, span);
    }
}

fn check_row_index(checker: &mut Checker, list: &Expr, index: &Expr, span: &Span) -> Option<Place> {
    if !matches!(&index.kind, ExprKind::Name(n) if n.starts_with("$mut_index$")) {
        return None;
    }
    let (list, _) = checker.place(list)?;
    if checker
        .environment
        .row_changes
        .iter()
        .flatten()
        .any(|p| invalidates(p, &list))
    {
        stale_row(checker, span);
    }
    Some(list)
}

pub(crate) fn record_row_index(checker: &mut Checker, list: &Expr, index: &Expr, span: &Span) {
    if let Some(list) = check_row_index(checker, list, index, span) {
        checker.view_calls.row_uses.push((list, span.clone()));
    }
}

// A field or indexed place can still refer to a row when its consumer reads it.
// Do not follow calls or other computed values: their result is already separate.
pub(crate) fn recheck_row_place(checker: &mut Checker, e: &Expr) {
    if checker
        .environment
        .row_changes
        .as_ref()
        .is_none_or(RowChanges::is_empty)
    {
        return;
    }
    match &e.kind {
        ExprKind::Index { value, index } => {
            check_row_index(checker, value, index, &e.span);
            recheck_row_place(checker, value);
            recheck_row_place(checker, index);
        }
        ExprKind::Member { value, .. } => recheck_row_place(checker, value),
        ExprKind::Unary { operator, operand } if matches!(operator.as_str(), "ref" | "mut") => {
            recheck_row_place(checker, operand)
        }
        _ => {}
    }
}

pub(crate) fn recheck_row_operands<'a>(
    checker: &mut Checker,
    operands: impl Iterator<Item = &'a Expr>,
) {
    if checker
        .environment
        .row_changes
        .as_ref()
        .is_some_and(|c| !c.is_empty())
    {
        for operand in operands {
            recheck_row_place(checker, operand);
        }
    }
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
            stale_row(checker, &span.clone());
        }
    }
}
