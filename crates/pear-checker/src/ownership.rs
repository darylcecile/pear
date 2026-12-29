use crate::*;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Place {
    pub root: u64,
    pub projections: Vec<String>,
}

impl Place {
    pub fn overlaps(&self, other: &Self) -> bool {
        self.root == other.root
            && self
                .projections
                .iter()
                .zip(&other.projections)
                .all(|(a, b)| a == b || a == "*" || b == "*")
    }

    pub fn contains(&self, other: &Self) -> bool {
        self.root == other.root
            && self.projections.len() <= other.projections.len()
            && self
                .projections
                .iter()
                .zip(&other.projections)
                .all(|(a, b)| a == b)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Binding {
    pub identity: u64,
    pub declaration: Option<pear_core::Position>,
    pub ty: Type,
    pub mutable: bool,
    pub permission: Ownership,
    pub place: Place,
    pub borrowed: bool,
    pub frozen: bool,
    pub task: Option<u64>,
    pub captures: Vec<Place>,
    pub global: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Loan {
    pub place: Place,
    pub mode: Ownership,
    pub borrower: u64,
    pub task: Option<u64>,
}

#[derive(Clone)]
pub(crate) struct Environment {
    pub scopes: Vec<BTreeMap<String, Binding>>,
    pub moved: BTreeSet<Place>,
    // A move on any path prevents reads. Only a move on every path prevents cleanup.
    pub definitely_moved: BTreeSet<Place>,
    // Present only in a fired view handler. Reassignment cannot revive a row index.
    pub row_changes: Option<views::RowChanges>,
    pub loans: Vec<Loan>,
    pub pending_results: BTreeMap<u64, Diagnostic>,
    // A path that skips await leaves the group responsible for this error.
    pub unobserved: BTreeMap<u64, Type>,
}

impl Default for Environment {
    fn default() -> Self {
        Self {
            scopes: vec![BTreeMap::new()],
            moved: BTreeSet::new(),
            definitely_moved: BTreeSet::new(),
            row_changes: None,
            loans: vec![],
            pending_results: BTreeMap::new(),
            unobserved: BTreeMap::new(),
        }
    }
}

impl Environment {
    pub fn get(&self, name: &str) -> Option<&Binding> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut Binding> {
        self.scopes
            .iter_mut()
            .rev()
            .find_map(|scope| scope.get_mut(name))
    }

    pub fn insert(&mut self, name: String, binding: Binding) {
        if self.scopes.is_empty() {
            self.scopes.push(BTreeMap::new());
        }
        self.scopes.last_mut().unwrap().insert(name, binding);
    }

    pub fn pop(&mut self) {
        if let Some(scope) = self.scopes.pop() {
            let ids = scope
                .values()
                .map(|binding| binding.identity)
                .collect::<BTreeSet<_>>();
            self.loans.retain(|loan| !ids.contains(&loan.borrower));
        }
    }

    pub fn join(&mut self, branches: &[Environment]) {
        if let Some(changes) = &mut self.row_changes {
            changes.clear();
            for branch in branches {
                changes.extend(branch.row_changes.iter().flatten().cloned());
            }
        }
        self.moved.clear();
        self.definitely_moved.clear();
        if let Some((first, rest)) = branches.split_first() {
            self.definitely_moved.clone_from(&first.definitely_moved);
            self.definitely_moved.retain(|place| {
                rest.iter()
                    .all(|edge| edge.definitely_moved.contains(place))
            });
        }
        self.loans.clear();
        self.pending_results.clear();
        self.unobserved.clear();
        for branch in branches {
            self.moved.extend(branch.moved.iter().cloned());
            self.pending_results.extend(branch.pending_results.clone());
            self.unobserved.extend(branch.unobserved.clone());
            for loan in &branch.loans {
                if !self.loans.contains(loan) {
                    self.loans.push(loan.clone());
                }
            }
        }
        for scope in &mut self.scopes {
            for (name, binding) in scope {
                let types = branches
                    .iter()
                    .filter_map(|branch| branch.get(name))
                    .filter(|other| other.identity == binding.identity)
                    .map(|other| other.ty.clone())
                    .collect::<BTreeSet<_>>();
                if types.len() == 1 {
                    binding.ty = types.into_iter().next().unwrap();
                } else if let Type::State { machine, .. } = &binding.ty {
                    binding.ty = Type::State {
                        machine: machine.clone(),
                        stage: None,
                    };
                }
            }
        }
    }
}

impl Checker {
    pub(crate) fn place(&self, expression: &Expr) -> Option<(Place, Binding)> {
        match &expression.kind {
            ExprKind::Name(name) => self
                .environment
                .get(name)
                .or_else(|| {
                    self.canonical(name).and_then(|canonical| {
                        let (module, local) = canonical.rsplit_once('.')?;
                        self.globals.get(module)?.get(local)
                    })
                })
                .map(|binding| (binding.place.clone(), binding.clone())),
            ExprKind::Member { value, name } => {
                if let Some(path) = expression_path(expression)
                    && self
                        .environment
                        .get(path.split('.').next().unwrap())
                        .is_none()
                    && let Some(canonical) = self.canonical(&path)
                    && let Some((module, local)) = canonical.rsplit_once('.')
                    && let Some(binding) = self
                        .globals
                        .get(module)
                        .and_then(|environment| environment.get(local))
                {
                    return Some((binding.place.clone(), binding.clone()));
                }
                let (mut place, mut binding) = self.place(value)?;
                if let Some(Type::Named(parent, _)) = self.result.types.get(&value.id)
                    && self.is_struct(parent)
                {
                    binding.frozen = true;
                }
                place.projections.push(name.clone());
                Some((place, binding))
            }
            ExprKind::Index { value, index } => {
                let (mut place, binding) = self.place(value)?;
                let component = match &index.kind {
                    ExprKind::Literal(Literal::Int(value)) => format!("[{value}]"),
                    ExprKind::Literal(Literal::Nat(value)) => format!("[{value}]"),
                    ExprKind::Literal(Literal::String(value)) => format!("[{value:?}]"),
                    _ => "*".into(),
                };
                place.projections.push(component);
                Some((place, binding))
            }
            ExprKind::Unary { operator, operand }
                if ["ref", "mut", "take"].contains(&operator.as_str()) =>
            {
                self.place(operand)
            }
            _ => None,
        }
    }

    pub(crate) fn global_conflict(&mut self, global: &str, mode: Ownership, span: &Span) {
        let access = match mode {
            Ownership::Ref => "read",
            Ownership::Mut => "change",
            Ownership::Take => "take",
        };
        self.error(
            "P204",
            format!("This call can {access} global `{global}` while it is borrowed."),
            span,
        );
    }

    pub(crate) fn record_write(&mut self, place: &Place, mode: Ownership) {
        if mode == Ownership::Ref {
            return;
        }
        if let Some(changes) = &mut self.environment.row_changes {
            changes.insert(place.clone());
        }
        if self.emit {
            for frame in &mut self.loop_frames {
                frame.writes.insert(place.clone());
            }
        }
    }

    pub(crate) fn access(&mut self, expression: &Expr, mode: Ownership) {
        let Some((place, binding)) = self.place(expression) else {
            if mode == Ownership::Mut {
                self.error(
                    "P202",
                    "A mutable borrow needs an owned writable place.",
                    &expression.span,
                );
            }
            return;
        };
        if let (Some(context), Some(global)) = (&mut self.context, &binding.global) {
            context
                .captures
                .entry(global.clone())
                .and_modify(|old| *old = (*old).max(mode))
                .or_insert(mode);
        }
        self.record_write(&place, mode);
        if self
            .environment
            .moved
            .iter()
            .any(|moved| moved.overlaps(&place))
        {
            self.error(
                "P201",
                format!(
                    "`{}` may already have been taken.",
                    self.source_text(expression)
                ),
                &expression.span,
            );
        }
        if mode != Ownership::Ref && (binding.frozen || binding.permission == Ownership::Ref) {
            self.error(
                "P202",
                "A read-only borrow, struct field or frozen prototype cannot be changed or taken.",
                &expression.span,
            );
        }
        if mode == Ownership::Take && binding.borrowed {
            self.error(
                "P203",
                "A borrow cannot transfer its owner's value.",
                &expression.span,
            );
        }
        if let Some(conflict) = self.environment.loans.iter().find(|loan| {
            loan.borrower != binding.identity
                && loan.place.overlaps(&place)
                && (loan.mode != Ownership::Ref || mode != Ownership::Ref)
        }) {
            let task = conflict.task;
            let source = self.source_text(expression);
            if let ExprKind::Name(name) = &expression.kind
                && binding.global.is_some()
                && *name != source
            {
                self.global_conflict(name, mode, &expression.span);
            } else {
                self.error(
                    "P204",
                    format!("Access to `{source}` overlaps an active exclusive borrow or ownership transfer."),
                    &expression.span,
                );
            }
            if let Some(task) = task {
                self.note_async_borrow(task);
            }
        }
        if mode == Ownership::Take {
            if self.has_capturing_destructors {
                self.environment.definitely_moved.insert(place.clone());
            }
            self.environment.moved.insert(place);
        }
    }

    fn note_async_borrow(&mut self, task: u64) {
        let Some(site) = self.async_sites.get(&task).filter(|_| self.emit) else {
            return;
        };
        let handle = self
            .environment
            .scopes
            .iter()
            .rev()
            .flat_map(|s| s.iter())
            .find(|(name, binding)| {
                binding.task == Some(task)
                    && self
                        .environment
                        .get(name)
                        .is_some_and(|b| b.identity == binding.identity)
            });
        let action = handle.map_or_else(
            || "Use a shorter `scope`".to_owned(),
            |(name, _)| format!("Use `await {name}`"),
        );
        if let Some(diagnostic) = self.result.diagnostics.last_mut() {
            diagnostic.notes.push(format!(
                "The task at {}:{}:{} still borrows this value. {action} before this access.",
                site.file, site.start.line, site.start.column,
            ));
        }
    }

    pub(crate) fn release_last_uses(&mut self, future: &BTreeSet<String>) {
        if self
            .environment
            .loans
            .iter()
            .all(|loan| loan.task.is_some())
        {
            return;
        }
        let mut future = future.clone();
        let called = future
            .iter()
            .filter_map(|name| self.canonical(name))
            .collect::<Vec<_>>();
        for function in called {
            if let Some(captures) = self.function_captures.get(&function) {
                for global in captures.keys() {
                    if let Some((module, local)) = global.rsplit_once('.')
                        && module == self.module
                    {
                        future.insert(local.into());
                    }
                }
                if self.context.is_none() && self.environment.scopes.len() <= 1 {
                    for captures in self.function_captures.values() {
                        for global in captures.keys() {
                            if let Some((module, local)) = global.rsplit_once('.')
                                && module == self.module
                            {
                                future.insert(local.into());
                            }
                        }
                    }
                    // The module-wide scan already includes all remaining callees.
                    break;
                }
            }
        }
        let live = future
            .iter()
            .filter_map(|name| self.environment.get(name))
            .map(|binding| binding.identity)
            .collect::<BTreeSet<_>>();
        self.environment
            .loans
            .retain(|loan| loan.task.is_some() || live.contains(&loan.borrower));
    }

    pub(crate) fn make_binding(&mut self, ty: Type, mutable: bool) -> Binding {
        let identity = self.identity();
        Binding {
            identity,
            declaration: None,
            ty,
            mutable,
            permission: Ownership::Take,
            place: Place {
                root: identity,
                projections: vec![],
            },
            borrowed: false,
            frozen: false,
            task: None,
            captures: vec![],
            global: None,
        }
    }

    pub(crate) fn borrow_binding(&mut self, expression: &Expr, binding: &mut Binding) {
        if self.has_views && !binding.mutable && matches!(binding.ty, Type::Function(_)) {
            let target = views::call_target(self, expression);
            self.view_calls.aliases.insert(binding.identity, target);
        }
        if self.is_copy(&binding.ty) {
            return;
        }
        let mode = match &expression.kind {
            ExprKind::Unary { operator, .. } if operator == "take" => return,
            ExprKind::Unary { operator, .. } if operator == "mut" => Ownership::Mut,
            _ => Ownership::Ref,
        };
        if let Some((place, owner)) = self.place(expression) {
            self.access(expression, mode);
            binding.place = place.clone();
            binding.permission = mode;
            binding.borrowed = true;
            binding.frozen = owner.frozen;
            binding.task = owner.task;
            binding.captures = owner.captures;
            for capture in &binding.captures {
                self.environment.loans.push(Loan {
                    place: capture.clone(),
                    mode: Ownership::Ref,
                    borrower: binding.identity,
                    task: None,
                });
            }
            self.environment.loans.push(Loan {
                place,
                mode,
                borrower: binding.identity,
                task: None,
            });
        }
    }
}
