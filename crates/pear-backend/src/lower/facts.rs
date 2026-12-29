//! Checked facts about types, storage and loops.
use super::analysis::{Node, walk_block};
use super::*;
use pear_core::types::{FunctionType, Type};
use std::rc::Rc;

pub(super) type Layout = Rc<RecordLayout>;

#[derive(PartialEq, Eq)]
pub(super) struct RecordLayout {
    pub name: String,
    pub fields: Vec<String>,
    pub is_struct: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Storage {
    Boxed,
    Scalar,
    Record(Layout),
}

pub(super) struct Abi {
    pub parameters: Vec<Storage>,
    pub result: Storage,
}

/// A place is its root name followed by the fields before the first index.
type Place = Vec<String>;

fn overlaps(left: &[String], right: &[String]) -> bool {
    left.iter().zip(right).all(|(left, right)| left == right)
}

fn mark(names: &mut BTreeSet<String>, expression: &Expr) {
    match &expression.kind {
        ExprKind::Name(name) => {
            names.insert(name.clone());
        }
        ExprKind::Member { value, .. } | ExprKind::Index { value, .. } => mark(names, value),
        ExprKind::Tuple(items) => {
            for item in items {
                mark(names, item);
            }
        }
        _ => {}
    }
}

impl Catalog<'_> {
    pub(super) fn signature(&self, definition: &Definition) -> Option<&FunctionType> {
        match &definition.body {
            Body::Lambda(_, id) => match self.checked.types.get(id) {
                Some(Type::Function(signature)) => Some(signature),
                _ => None,
            },
            Body::Effect(name, _) => self.checked.functions.get(name),
            _ => self.checked.functions.get(&definition.name),
        }
    }

    pub(super) fn base<'t>(&'t self, mut ty: &'t Type) -> &'t Type {
        while let Type::Named(name, _) = ty {
            match self.checked.refinements.get(name) {
                Some(refinement) => ty = &refinement.base,
                None => break,
            }
        }
        ty
    }

    pub(super) fn is_scalar(&self, ty: &Type) -> bool {
        // `Unit` is excluded: a task scope has this type, but its value can be
        // the Result of a failed task.
        matches!(
            self.base(ty),
            Type::Bool | Type::Int | Type::Nat | Type::Float
        )
    }

    /// True when the checked type proves that the value fits a `PearScalar`.
    pub(super) fn scalar_expression(&self, expression: &Expr) -> bool {
        self.checked
            .types
            .get(&expression.id)
            .is_some_and(|ty| self.is_scalar(ty))
    }

    pub(super) fn scalar_tuple<'a>(&self, value: &'a Expr, arity: usize) -> Option<&'a [Expr]> {
        let ExprKind::Tuple(items) = &value.kind else {
            return None;
        };
        (items.len() == arity && items.iter().all(|item| self.scalar_expression(item)))
            .then_some(items)
    }

    pub(super) fn scalar_tuple_assignment<'a>(
        &self,
        target: &'a Expr,
        value: &'a Expr,
        operator: &str,
    ) -> Option<(&'a [Expr], &'a [Expr])> {
        let ExprKind::Tuple(targets) = &target.kind else {
            return None;
        };
        if operator != "=" || !targets.iter().all(|t| matches!(t.kind, ExprKind::Name(_))) {
            return None;
        }
        Some((targets, self.scalar_tuple(value, targets.len())?))
    }

    pub(super) fn is_struct(&self, ty: &Type) -> bool {
        matches!(self.base(ty), Type::Named(name, _) if matches!(
            self.definitions.get(name).map(|d| &d.body),
            Some(Body::Constructor(class)) if class.is_struct
        ))
    }

    pub(super) fn record_layout(
        &self,
        name: &str,
        class: &ClassDecl,
        fields: &[String],
    ) -> Option<Layout> {
        let constructor = class.constructor.as_ref()?;
        let signature = self.checked.functions.get(name)?;
        if !class.type_parameters.is_empty()
            || !class.fields.is_empty()
            || class.destructor.is_some()
            || !(1..=4).contains(&fields.len())
            || constructor
                .body
                .as_ref()
                .is_some_and(|b| !b.statements.is_empty())
            || !signature.fails.is_empty()
            || signature.parameters.len() != fields.len()
            || !signature.parameters.iter().zip(fields).all(|(p, field)| {
                p.name == *field && p.mode == Ownership::Ref && self.is_scalar(&p.ty)
            })
        {
            return None;
        }
        Some(Rc::new(RecordLayout {
            name: name.into(),
            fields: fields.to_vec(),
            is_struct: class.is_struct,
        }))
    }

    pub(super) fn layout(&self, ty: &Type) -> Option<Layout> {
        match self.base(ty) {
            Type::Named(name, args) if args.is_empty() => self.layouts.get(name).cloned(),
            _ => None,
        }
    }

    pub(super) fn record_expression(&self, expression: &Expr) -> Option<Layout> {
        self.layout(self.checked.types.get(&expression.id)?)
    }

    fn storage(&self, ty: &Type) -> Storage {
        if self.is_scalar(ty) {
            Storage::Scalar
        } else {
            self.layout(ty).map_or(Storage::Boxed, Storage::Record)
        }
    }

    /// Like `scalar_expression` for the value a block leaves behind.
    pub(super) fn scalar_block(&self, block: &Block) -> bool {
        match block.statements.last().map(|statement| &statement.kind) {
            Some(StmtKind::Expression(value)) => {
                self.scalar_expression(value)
                    || self.checked.types.get(&value.id) == Some(&Type::Never)
            }
            _ => true,
        }
    }

    pub(super) fn abi(&self, definition: &Definition) -> Abi {
        let signature = self.checked.functions.get(&definition.name);
        let direct = matches!(definition.body, Body::Function(_) | Body::Constructor(_));
        let parameters = (0..definition.parameters.len())
            .map(|index| {
                let Some(parameter) = signature.and_then(|s| s.parameters.get(index)) else {
                    return Storage::Boxed;
                };
                if !direct || parameter.mode != Ownership::Ref {
                    return Storage::Boxed;
                }
                if matches!(definition.body, Body::Constructor(_)) && !self.is_scalar(&parameter.ty)
                {
                    return Storage::Boxed;
                }
                self.storage(&parameter.ty)
            })
            .collect();
        let mut result = Storage::Boxed;
        if let Body::Constructor(_) = &definition.body
            && let Some(layout) = self.layouts.get(&definition.name)
        {
            result = Storage::Record(layout.clone());
        }
        if let Body::Function(FunctionDecl {
            body: Some(body), ..
        }) = &definition.body
            && let Some(signature) = signature.filter(|s| s.fails.is_empty())
        {
            result = self.storage(&signature.returns);
            if result == Storage::Scalar && !self.scalar_block(body) {
                result = Storage::Boxed;
            }
        }
        if result != Storage::Boxed {
            // A task group or `try` can leave a Result, even if it runs
            // only while evaluating an omitted function or constructor argument.
            definition.walk(&mut |node, _| match node {
                Node::Statement(Stmt {
                    kind: StmtKind::Scope(_),
                    ..
                })
                | Node::Expression(Expr {
                    kind: ExprKind::Try(_) | ExprKind::Async(_),
                    ..
                }) => result = Storage::Boxed,
                Node::Statement(Stmt {
                    kind: StmtKind::Return(Some(value)),
                    ..
                }) if result == Storage::Scalar && !self.scalar_expression(value) => {
                    result = Storage::Boxed;
                }
                _ => {}
            });
        }
        Abi { parameters, result }
    }

    fn callee(&self, callee: &Expr) -> Option<&FunctionType> {
        let named = self
            .checked
            .symbols
            .get(&callee.id)
            .and_then(|name| self.checked.functions.get(name));
        named.or(match self.checked.types.get(&callee.id) {
            Some(Type::Function(signature)) => Some(signature),
            _ => None,
        })
    }

    /// Names whose storage needs an address or can hold a non-scalar value.
    /// The result is per name, so a shadowing binding is boxed with the other.
    pub(super) fn boxed_names(&self, definition: &Definition) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        definition.walk(&mut |node, nested| match node {
            Node::Statement(Stmt {
                kind:
                    StmtKind::Provide { provider, .. }
                    | StmtKind::ValuePrototype {
                        value: provider, ..
                    },
                ..
            }) => {
                mark(&mut names, provider);
            }
            Node::Statement(statement) => {
                let StmtKind::Assignment {
                    target,
                    value,
                    operator,
                } = &statement.kind
                else {
                    return;
                };
                let direct = match target.kind {
                    ExprKind::Name(_) => {
                        self.scalar_expression(value) || self.record_expression(value).is_some()
                    }
                    _ => self
                        .scalar_tuple_assignment(target, value, operator)
                        .is_some(),
                };
                if nested || !direct {
                    mark(&mut names, target);
                }
            }
            Node::Expression(expression) => match &expression.kind {
                ExprKind::Unary { operator, operand }
                    if ["mut", "ref", "take"].contains(&operator.as_str()) =>
                {
                    mark(&mut names, operand);
                }
                ExprKind::Call {
                    callee, arguments, ..
                } => {
                    for argument in arguments {
                        if argument.mode != Ownership::Ref {
                            mark(&mut names, &argument.value);
                        }
                    }
                    if let ExprKind::Member { value, .. } = &callee.kind
                        && self.changes_receiver(callee)
                    {
                        mark(&mut names, value);
                    }
                }
                _ => {}
            },
        });
        names
    }

    fn changes_receiver(&self, callee: &Expr) -> bool {
        self.callee(callee).is_none_or(|signature| {
            signature
                .parameters
                .first()
                .is_some_and(|parameter| parameter.mode != Ownership::Ref)
        })
    }

    /// A type whose values never hold a destructor or another linear resource.
    pub(super) fn copyable(&self, ty: &Type) -> bool {
        self.copyable_type(ty, &mut BTreeSet::new())
    }

    fn copyable_type(&self, ty: &Type, seen: &mut BTreeSet<String>) -> bool {
        let ty = self.base(ty);
        if self.checked.linear_types.contains(ty) {
            return false;
        }
        match ty {
            Type::Bool | Type::Int | Type::Nat | Type::Float | Type::String | Type::Bytes => true,
            Type::Tuple(items) => items.iter().all(|item| self.copyable_type(item, seen)),
            Type::Named(name, arguments) => {
                if !arguments.iter().all(|item| self.copyable_type(item, seen)) {
                    return false;
                }
                if ["List", "Map", "Set"].contains(&name.as_str()) {
                    return true;
                }
                let Some(Definition {
                    body: Body::Constructor(class),
                    fields,
                    ..
                }) = self.definitions.get(name)
                else {
                    return false;
                };
                let Some(types) = self.checked.fields.get(name) else {
                    return false;
                };
                class.destructor.is_none()
                    && (!seen.insert(name.clone())
                        || fields.iter().all(|field| {
                            types
                                .get(field)
                                .is_some_and(|ty| self.copyable_type(ty, seen))
                        }))
            }
            _ => false,
        }
    }

    fn place(&self, expression: &Expr) -> Option<Place> {
        match &expression.kind {
            ExprKind::Name(name) => {
                let symbol = self.checked.symbols.get(&expression.id).unwrap_or(name);
                Some(match symbol.strip_prefix("self.") {
                    Some(field) => vec!["self".into(), field.into()],
                    None => vec![symbol.clone()],
                })
            }
            ExprKind::Member { value, name } => {
                let mut place = self.place(value)?;
                if matches!(value.kind, ExprKind::Name(_) | ExprKind::Member { .. }) {
                    place.push(name.clone());
                }
                Some(place)
            }
            ExprKind::Index { value, .. } => self.place(value),
            ExprKind::Unary { operator, operand }
                if ["mut", "ref", "take"].contains(&operator.as_str()) =>
            {
                self.place(operand)
            }
            _ => None,
        }
    }

    /// The root of an iterable that is read again on every iteration, or None
    /// when the loop holds the collection as its own temporary.
    pub(super) fn iterable_root(&self, iterable: &Expr) -> Option<String> {
        self.place(iterable)
            .map(|place| place[0].clone())
            .filter(|_| {
                matches!(
                    iterable.kind,
                    ExprKind::Name(_) | ExprKind::Member { .. } | ExprKind::Index { .. }
                )
            })
    }

    /// True when a loop body can change neither the iterable nor, when a
    /// pattern is given, an element bound by it. Names bound in the body to one
    /// of these places count as the same place.
    pub(super) fn reads_only(
        &self,
        iterable: &Expr,
        pattern: Option<&Pattern>,
        body: &Block,
    ) -> bool {
        fn add(shared: &mut BTreeSet<Place>, pattern: &Pattern) {
            let mut names = vec![];
            pattern_names(pattern, &mut names);
            shared.extend(names.into_iter().map(|name| vec![name]));
        }
        let mut shared = BTreeSet::new();
        if self.iterable_root(iterable).is_some() {
            shared.extend(self.place(iterable));
        } else if !matches!(
            iterable.kind,
            ExprKind::Call { .. }
                | ExprKind::List(_)
                | ExprKind::Set(_)
                | ExprKind::Map(_)
                | ExprKind::Literal(_)
        ) {
            return false;
        }
        if let Some(pattern) = pattern {
            add(&mut shared, pattern);
        }
        let touches = |shared: &BTreeSet<Place>, expression: &Expr| {
            self.place(expression)
                .is_some_and(|place| shared.iter().any(|shared| overlaps(shared, &place)))
        };
        loop {
            let before = shared.len();
            walk_block(body, false, &mut |node, _| match node {
                Node::Statement(statement) => match &statement.kind {
                    StmtKind::Binding { pattern, value, .. }
                    | StmtKind::For {
                        pattern,
                        iterable: value,
                        ..
                    } if touches(&shared, value) => add(&mut shared, pattern),
                    _ => {}
                },
                Node::Expression(expression) => {
                    if let ExprKind::Match { value, arms } = &expression.kind
                        && touches(&shared, value)
                    {
                        for arm in arms {
                            add(&mut shared, &arm.pattern);
                        }
                    }
                }
            });
            if shared.len() == before {
                break;
            }
        }
        let mut safe = true;
        walk_block(body, false, &mut |node, _| match node {
            Node::Statement(statement) => match &statement.kind {
                StmtKind::Assignment { target, .. } => {
                    let targets = match &target.kind {
                        ExprKind::Tuple(targets) => targets.as_slice(),
                        _ => std::slice::from_ref(target),
                    };
                    safe &= targets
                        .iter()
                        .all(|target| self.place(target).is_some() && !touches(&shared, target));
                }
                // A value prototype freezes its source.
                StmtKind::ValuePrototype { value, .. } => safe &= !touches(&shared, value),
                _ => {}
            },
            Node::Expression(expression) => match &expression.kind {
                ExprKind::Unary { operator, operand }
                    if operator == "mut" || operator == "take" =>
                {
                    safe &= self.place(operand).is_some() && !touches(&shared, operand);
                }
                ExprKind::Call {
                    callee, arguments, ..
                } => {
                    let changes = self.callee(callee).is_none_or(|signature| {
                        signature
                            .parameters
                            .iter()
                            .any(|parameter| parameter.mode != Ownership::Ref)
                    });
                    safe &= !arguments.iter().any(|argument| {
                        (changes || argument.mode != Ownership::Ref)
                            && touches(&shared, &argument.value)
                    });
                    if let ExprKind::Member { value, .. } = &callee.kind {
                        safe &= !(changes && touches(&shared, value));
                    }
                }
                _ => {}
            },
        });
        safe
    }
}
