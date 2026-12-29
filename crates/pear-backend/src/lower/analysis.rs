//! Checked facts that let generated code skip boxes and copies.
use super::*;

pub(super) enum Node<'a> {
    Statement(&'a Stmt),
    Expression(&'a Expr),
}

type Visitor<'v> = dyn FnMut(Node<'_>, bool) + 'v;

impl Definition {
    pub(super) fn block(&self) -> Option<&Block> {
        match &self.body {
            Body::Function(f) | Body::Lambda(f, _) => f.body.as_ref(),
            Body::Constructor(c) => c.constructor.as_ref().and_then(|f| f.body.as_ref()),
            Body::Script(b, _) => Some(b),
            _ => None,
        }
    }

    /// A lambda is a separate definition with its own return ABI and groups.
    pub(super) fn walk(&self, visit: &mut Visitor<'_>) {
        for default in self.parameters.iter().filter_map(|p| p.default.as_ref()) {
            walk_expression(default, visit);
        }
        if let Body::Constructor(class) = &self.body {
            for default in class.fields.iter().filter_map(|f| f.default.as_ref()) {
                walk_expression(default, visit);
            }
        }
        if let Some(block) = self.block() {
            walk_local_block(block, false, visit);
        }
    }
}

/// Visits a block in source order. `nested` is true inside a block that belongs
/// to a larger expression, where an operand may already have been evaluated.
pub(super) fn walk_block(block: &Block, nested: bool, visit: &mut Visitor<'_>) {
    walk_local_block(block, nested, &mut |node, nested| {
        if let Node::Expression(Expr {
            kind: ExprKind::Lambda { body, .. },
            ..
        }) = node
        {
            visit(node, nested);
            walk_block(body, true, visit);
        } else {
            visit(node, nested);
        }
    });
}

fn walk_local_block(block: &Block, nested: bool, visit: &mut Visitor<'_>) {
    for statement in &block.statements {
        visit(Node::Statement(statement), nested);
        match &statement.kind {
            StmtKind::Expression(value) => match &value.kind {
                ExprKind::If { .. } | ExprKind::Match { .. } => walk_branches(value, nested, visit),
                _ => walk_expression(value, visit),
            },
            StmtKind::Return(Some(value))
            | StmtKind::Binding { value, .. }
            | StmtKind::ValuePrototype { value, .. } => walk_expression(value, visit),
            StmtKind::Assignment { target, value, .. } => {
                walk_expression(target, visit);
                walk_expression(value, visit);
            }
            StmtKind::If {
                condition,
                then_block,
                else_block,
            } => {
                walk_expression(condition, visit);
                walk_local_block(then_block, nested, visit);
                if let Some(block) = else_block {
                    walk_local_block(block, nested, visit);
                }
            }
            StmtKind::Repeat { count, body }
            | StmtKind::While {
                condition: count,
                body,
            } => {
                walk_expression(count, visit);
                walk_local_block(body, nested, visit);
            }
            StmtKind::For { iterable, body, .. } => {
                walk_expression(iterable, visit);
                walk_local_block(body, nested, visit);
            }
            StmtKind::Provide { provider, body, .. } => {
                walk_expression(provider, visit);
                walk_local_block(body, nested, visit);
            }
            StmtKind::Scope(body) => walk_local_block(body, nested, visit),
            _ => {}
        }
    }
}

fn walk_branches(expression: &Expr, nested: bool, visit: &mut Visitor<'_>) {
    visit(Node::Expression(expression), nested);
    match &expression.kind {
        ExprKind::If {
            condition,
            then_block,
            else_block,
        } => {
            walk_expression(condition, visit);
            walk_local_block(then_block, nested, visit);
            if let Some(block) = else_block {
                walk_local_block(block, nested, visit);
            }
        }
        ExprKind::Match { value, arms } => {
            walk_expression(value, visit);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    walk_expression(guard, visit);
                }
                walk_local_block(&arm.body, nested, visit);
            }
        }
        _ => {}
    }
}

fn walk_expression(expression: &Expr, visit: &mut Visitor<'_>) {
    match &expression.kind {
        ExprKind::If { .. } | ExprKind::Match { .. } => {
            return walk_branches(expression, true, visit);
        }
        _ => visit(Node::Expression(expression), true),
    }
    match &expression.kind {
        ExprKind::Tuple(items)
        | ExprKind::List(items)
        | ExprKind::Set(items)
        | ExprKind::CompareChain {
            operands: items, ..
        } => {
            for item in items {
                walk_expression(item, visit);
            }
        }
        ExprKind::Map(items) => {
            for (key, value) in items {
                walk_expression(key, visit);
                walk_expression(value, visit);
            }
        }
        ExprKind::Unary { operand, .. }
        | ExprKind::Try(operand)
        | ExprKind::Async(operand)
        | ExprKind::Spawn(operand)
        | ExprKind::Await(operand)
        | ExprKind::Member { value: operand, .. } => walk_expression(operand, visit),
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index {
            value: left,
            index: right,
        } => {
            walk_expression(left, visit);
            walk_expression(right, visit);
        }
        ExprKind::Call {
            callee, arguments, ..
        } => {
            walk_expression(callee, visit);
            for argument in arguments {
                walk_expression(&argument.value, visit);
            }
        }
        ExprKind::With { value, fields } => {
            walk_expression(value, visit);
            for (_, value) in fields {
                walk_expression(value, visit);
            }
        }
        ExprKind::Lambda { .. }
        | ExprKind::Name(_)
        | ExprKind::Literal(_)
        | ExprKind::If { .. }
        | ExprKind::Match { .. }
        | ExprKind::ViewBlock(_) => {}
    }
}
