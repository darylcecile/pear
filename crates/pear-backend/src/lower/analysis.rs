//! Checked facts that let generated code skip boxes and copies.
use super::*;

pub(super) enum Node<'a> {
    Statement(&'a Stmt),
    Expression(&'a Expr),
}

type Visitor<'v> = dyn FnMut(Node<'_>, bool) + 'v;

/// Visits a block in source order. `nested` is true inside a block that belongs
/// to a larger expression, where an operand may already have been evaluated.
pub(super) fn walk_block(block: &Block, nested: bool, visit: &mut Visitor<'_>) {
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
                walk_block(then_block, nested, visit);
                if let Some(block) = else_block {
                    walk_block(block, nested, visit);
                }
            }
            StmtKind::Repeat { count, body }
            | StmtKind::While {
                condition: count,
                body,
            } => {
                walk_expression(count, visit);
                walk_block(body, nested, visit);
            }
            StmtKind::For { iterable, body, .. } => {
                walk_expression(iterable, visit);
                walk_block(body, nested, visit);
            }
            StmtKind::ViewFor {
                iterable,
                key,
                body,
                ..
            } => {
                walk_expression(iterable, visit);
                if let Some(key) = key {
                    walk_expression(key, visit);
                }
                walk_block(body, nested, visit);
            }
            StmtKind::Widget { call, children } => {
                walk_expression(call, visit);
                walk_block(children, nested, visit);
            }
            StmtKind::Provide { provider, body, .. } => {
                walk_expression(provider, visit);
                walk_block(body, nested, visit);
            }
            StmtKind::Scope(body) => walk_block(body, nested, visit),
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
            walk_block(then_block, nested, visit);
            if let Some(block) = else_block {
                walk_block(block, nested, visit);
            }
        }
        ExprKind::Match { value, arms } => {
            walk_expression(value, visit);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    walk_expression(guard, visit);
                }
                walk_block(&arm.body, nested, visit);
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
        ExprKind::Lambda { body, .. } | ExprKind::ViewBlock(body) => walk_block(body, true, visit),
        ExprKind::Name(_) | ExprKind::Literal(_) | ExprKind::If { .. } | ExprKind::Match { .. } => {
        }
    }
}
