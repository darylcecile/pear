use crate::*;

pub(crate) fn names(statements: &[Stmt]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for statement in statements {
        visit_statement(statement, &mut |expression| {
            if let ExprKind::Name(name) = &expression.kind {
                names.insert(name.clone());
            }
        });
    }
    names
}

pub(crate) fn visit_expression(expression: &Expr, visitor: &mut impl FnMut(&Expr)) {
    visitor(expression);
    match &expression.kind {
        ExprKind::Tuple(items) | ExprKind::List(items) | ExprKind::Set(items) => {
            for item in items {
                visit_expression(item, visitor);
            }
        }
        ExprKind::Map(items) => {
            for (key, value) in items {
                visit_expression(key, visitor);
                visit_expression(value, visitor);
            }
        }
        ExprKind::Unary { operand, .. }
        | ExprKind::Try(operand)
        | ExprKind::Async(operand)
        | ExprKind::Spawn(operand)
        | ExprKind::Await(operand) => visit_expression(operand, visitor),
        ExprKind::Binary { left, right, .. } => {
            visit_expression(left, visitor);
            visit_expression(right, visitor);
        }
        ExprKind::CompareChain { operands, .. } => {
            for operand in operands {
                visit_expression(operand, visitor);
            }
        }
        ExprKind::Call {
            callee, arguments, ..
        } => {
            visit_expression(callee, visitor);
            for argument in arguments {
                visit_expression(&argument.value, visitor);
            }
        }
        ExprKind::Member { value, .. } => visit_expression(value, visitor),
        ExprKind::Index { value, index } => {
            visit_expression(value, visitor);
            visit_expression(index, visitor);
        }
        ExprKind::With { value, fields } => {
            visit_expression(value, visitor);
            for (_, value) in fields {
                visit_expression(value, visitor);
            }
        }
        ExprKind::Match { value, arms } => {
            visit_expression(value, visitor);
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    visit_expression(guard, visitor);
                }
                visit_block(&arm.body, visitor);
            }
        }
        ExprKind::If {
            condition,
            then_block,
            else_block,
        } => {
            visit_expression(condition, visitor);
            visit_block(then_block, visitor);
            if let Some(body) = else_block {
                visit_block(body, visitor);
            }
        }
        ExprKind::Lambda { body, .. } | ExprKind::ViewBlock(body) => visit_block(body, visitor),
        ExprKind::Literal(_) | ExprKind::Name(_) => {}
    }
}

pub(crate) fn visit_block(block: &Block, visitor: &mut impl FnMut(&Expr)) {
    for statement in &block.statements {
        visit_statement(statement, visitor);
    }
}

pub(crate) fn visit_statement(statement: &Stmt, visitor: &mut impl FnMut(&Expr)) {
    match &statement.kind {
        StmtKind::Expression(value)
        | StmtKind::Binding { value, .. }
        | StmtKind::ValuePrototype { value, .. } => visit_expression(value, visitor),
        StmtKind::Assignment { target, value, .. } => {
            visit_expression(target, visitor);
            visit_expression(value, visitor);
        }
        StmtKind::Return(Some(value)) => visit_expression(value, visitor),
        StmtKind::If {
            condition,
            then_block,
            else_block,
        } => {
            visit_expression(condition, visitor);
            visit_block(then_block, visitor);
            if let Some(body) = else_block {
                visit_block(body, visitor);
            }
        }
        StmtKind::Repeat { count, body } => {
            visit_expression(count, visitor);
            visit_block(body, visitor);
        }
        StmtKind::While { condition, body } => {
            visit_expression(condition, visitor);
            visit_block(body, visitor);
        }
        StmtKind::For { iterable, body, .. } => {
            visit_expression(iterable, visitor);
            visit_block(body, visitor);
        }
        StmtKind::ViewFor {
            iterable,
            key,
            body,
            ..
        } => {
            visit_expression(iterable, visitor);
            if let Some(key) = key {
                visit_expression(key, visitor);
            }
            visit_block(body, visitor);
        }
        StmtKind::Widget { call, children } => {
            visit_expression(call, visitor);
            visit_block(children, visitor);
        }
        StmtKind::Provide { provider, body, .. } => {
            visit_expression(provider, visitor);
            visit_block(body, visitor);
        }
        StmtKind::Scope(body) => visit_block(body, visitor),
        StmtKind::Function(_)
        | StmtKind::View(_)
        | StmtKind::Class(_)
        | StmtKind::TypePrototype { .. }
        | StmtKind::Effect(_) => {}
        StmtKind::Type(alias) => {
            if let Some(predicate) = &alias.target.refinement {
                visit_expression(predicate, visitor);
            }
        }
        StmtKind::State(state) => {
            for transition in &state.transitions {
                if let Some(guard) = &transition.guard {
                    visit_expression(guard, visitor);
                }
                for value in &transition.target.arguments {
                    visit_expression(value, visitor);
                }
            }
        }
        StmtKind::Model(model) => {
            for property in &model.properties {
                visit_expression(&property.predicate, visitor);
            }
        }
        _ => {}
    }
}

pub(crate) fn writes_receiver(block: &Block, fields: &BTreeSet<String>) -> bool {
    block
        .statements
        .iter()
        .any(|statement| match &statement.kind {
            StmtKind::Assignment { target, .. } => {
                let mut name = expression_path(target).unwrap_or_default();
                if let Some((head, _)) = name.split_once('.') {
                    name = head.into();
                }
                name == "self" || fields.contains(&name)
            }
            StmtKind::If {
                then_block,
                else_block,
                ..
            } => {
                writes_receiver(then_block, fields)
                    || else_block
                        .as_ref()
                        .is_some_and(|body| writes_receiver(body, fields))
            }
            StmtKind::Repeat { body, .. }
            | StmtKind::While { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::ViewFor { body, .. }
            | StmtKind::Widget { children: body, .. }
            | StmtKind::Scope(body)
            | StmtKind::Provide { body, .. } => writes_receiver(body, fields),
            _ => false,
        })
}
