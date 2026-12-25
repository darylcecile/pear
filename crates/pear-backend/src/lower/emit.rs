use super::*;
use pear_core::types::Type;
use std::fmt::Write;

#[derive(Clone)]
enum Owner {
    Frame(String),
    Global(String),
    Borrow,
}

#[derive(Clone)]
struct Value {
    code: String,
    owner: Owner,
}

#[derive(Clone)]
struct Local {
    value: Value,
    mutable_parameter: bool,
}

#[derive(Clone)]
struct Scope {
    frame: String,
    provider: Option<String>,
    group: Option<String>,
}

struct Loop {
    depth: usize,
    next: String,
    done: String,
}

struct Emitter<'a, 'b> {
    catalog: &'a mut Catalog<'b>,
    definition: &'a Definition,
    declarations: String,
    code: String,
    locals: BTreeMap<String, Local>,
    scopes: Vec<Scope>,
    all_scopes: Vec<Scope>,
    loops: Vec<Loop>,
    next: usize,
    failing: bool,
    boundaries: boundary::Descriptors,
}

fn free_expr(expression: &Expr, bound: &BTreeSet<String>, free: &mut BTreeSet<String>) {
    match &expression.kind {
        ExprKind::Name(name) => {
            if !bound.contains(name) {
                free.insert(name.clone());
            }
        }
        ExprKind::Literal(_) => {}
        ExprKind::Tuple(items)
        | ExprKind::List(items)
        | ExprKind::Set(items)
        | ExprKind::CompareChain {
            operands: items, ..
        } => {
            for item in items {
                free_expr(item, bound, free);
            }
        }
        ExprKind::Map(items) => {
            for (key, value) in items {
                free_expr(key, bound, free);
                free_expr(value, bound, free);
            }
        }
        ExprKind::Unary { operand, .. }
        | ExprKind::Try(operand)
        | ExprKind::Spawn(operand)
        | ExprKind::Await(operand)
        | ExprKind::Member { value: operand, .. } => free_expr(operand, bound, free),
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index {
            value: left,
            index: right,
        } => {
            free_expr(left, bound, free);
            free_expr(right, bound, free);
        }
        ExprKind::Call {
            callee, arguments, ..
        } => {
            free_expr(callee, bound, free);
            for argument in arguments {
                free_expr(&argument.value, bound, free);
            }
        }
        ExprKind::With { value, fields } => {
            free_expr(value, bound, free);
            for (_, value) in fields {
                free_expr(value, bound, free);
            }
        }
        ExprKind::Match { value, arms } => {
            free_expr(value, bound, free);
            for arm in arms {
                let mut bound = bound.clone();
                let mut names = vec![];
                pattern_names(&arm.pattern, &mut names);
                bound.extend(names);
                if let Some(guard) = &arm.guard {
                    free_expr(guard, &bound, free);
                }
                free_block(&arm.body, &mut bound, free);
            }
        }
        ExprKind::If {
            condition,
            then_block,
            else_block,
        } => {
            free_expr(condition, bound, free);
            free_block(then_block, &mut bound.clone(), free);
            if let Some(block) = else_block {
                free_block(block, &mut bound.clone(), free);
            }
        }
        ExprKind::Lambda {
            parameters, body, ..
        } => {
            let mut bound = bound.clone();
            bound.extend(parameters.iter().map(|parameter| parameter.name.clone()));
            free_block(body, &mut bound, free);
        }
    }
}

fn free_block(block: &Block, bound: &mut BTreeSet<String>, free: &mut BTreeSet<String>) {
    for statement in &block.statements {
        match &statement.kind {
            StmtKind::Expression(value) | StmtKind::Return(Some(value)) => {
                free_expr(value, bound, free)
            }
            StmtKind::Binding { pattern, value, .. } => {
                free_expr(value, bound, free);
                let mut names = vec![];
                pattern_names(pattern, &mut names);
                bound.extend(names);
            }
            StmtKind::ValuePrototype { name, value, .. } => {
                free_expr(value, bound, free);
                bound.insert(name.clone());
            }
            StmtKind::Assignment { target, value, .. } => {
                free_expr(target, bound, free);
                free_expr(value, bound, free);
            }
            StmtKind::If {
                condition,
                then_block,
                else_block,
            } => {
                free_expr(condition, bound, free);
                free_block(then_block, &mut bound.clone(), free);
                if let Some(block) = else_block {
                    free_block(block, &mut bound.clone(), free);
                }
            }
            StmtKind::Repeat { count, body }
            | StmtKind::While {
                condition: count,
                body,
            } => {
                free_expr(count, bound, free);
                free_block(body, &mut bound.clone(), free);
            }
            StmtKind::For {
                pattern,
                iterable,
                body,
            } => {
                free_expr(iterable, bound, free);
                let mut bound = bound.clone();
                let mut names = vec![];
                pattern_names(pattern, &mut names);
                bound.extend(names);
                free_block(body, &mut bound, free);
            }
            StmtKind::Provide { provider, body, .. } => {
                free_expr(provider, bound, free);
                free_block(body, &mut bound.clone(), free);
            }
            StmtKind::Scope(body) => free_block(body, &mut bound.clone(), free),
            _ => {}
        }
    }
}

pub(super) fn emit(catalog: &mut Catalog<'_>, definition: &Definition) -> Result<Function> {
    let failing = catalog
        .checked
        .functions
        .get(&definition.name)
        .is_some_and(|signature| !signature.fails.is_empty());
    let mut emitter = Emitter {
        catalog,
        definition,
        declarations: String::new(),
        code: String::new(),
        locals: BTreeMap::new(),
        scopes: vec![],
        all_scopes: vec![],
        loops: vec![],
        next: 0,
        failing,
        boundaries: boundary::Descriptors::new(&definition.name),
    };
    emitter.enter_scope(None, None);
    for (index, parameter) in definition.parameters.iter().enumerate() {
        let local = emitter.variable("arg");
        emitter.line(format!(
            "if(argc>{index} && argv[{index}]){{{local}=argv[{index}];"
        ));
        let mode = emitter
            .catalog
            .checked
            .functions
            .get(&definition.name)
            .and_then(|signature| signature.parameters.get(index))
            .map_or(parameter.mode, |p| p.mode);
        let owner = if mode == Ownership::Take {
            let frame = emitter.frame();
            emitter.line(format!("pear_frame_track({frame},{local});"));
            Owner::Frame(frame)
        } else {
            Owner::Borrow
        };
        emitter.line("}else{");
        if let Some(default) = &parameter.default {
            let value = emitter.expr(default)?;
            if matches!(value.owner, Owner::Borrow | Owner::Global(_)) {
                let frame = emitter.frame();
                emitter.line(format!(
                    "{local}=pear_frame_track({frame},pear_clone(ctx,{}));",
                    value.code
                ));
            } else {
                emitter.line(format!("{local}={};", value.code));
            }
        } else {
            emitter
                .line("pear_fail(ctx,\"compiled function argument is missing\");goto pear_exit;");
        }
        emitter.line("}");
        emitter.locals.insert(
            parameter.name.clone(),
            Local {
                value: Value { code: local, owner },
                mutable_parameter: mode == Ownership::Mut,
            },
        );
    }
    match &definition.body {
        Body::Function(function) => {
            if let Some(block) = &function.body {
                emitter.statements(block, true, false)?;
            } else {
                return Err(error(format!(
                    "function {} has no implementation",
                    definition.name
                )));
            }
        }
        Body::Script(block, initializers) => {
            for name in initializers {
                emitter.owned(format!("pear_call(ctx,{},0,NULL)", quoted(name)));
            }
            emitter.statements(block, false, true)?;
        }
        Body::Constructor(class) => emitter.constructor(class)?,
        Body::Refinement(predicate) => {
            let condition = emitter.expr(predicate)?;
            let this = emitter.locals["self"].value.code.clone();
            emitter.line(format!("if(pear_as_bool(ctx,{})){{", condition.code));
            let success = emitter.owned(format!("pear_result(1,pear_clone(ctx,{this}))"));
            emitter.return_value(success, false);
            emitter.line("}else{");
            let message = emitter.literal(
                &Literal::String(format!("value does not satisfy {}", definition.name)),
                None,
            );
            let names = emitter.names(&["message".into()]);
            let values = emitter.array(&[message.code]);
            let payload = emitter.owned(format!(
                "pear_object(ctx,\"std.data.RefinementError\",1,{names},{values},NULL)"
            ));
            let failure = emitter.owned(format!("pear_result(0,{})", emitter.transfer(&payload)));
            emitter.return_value(failure, false);
            emitter.line("}");
        }
        Body::State(state) => {
            let value = emitter.state_value(state, &state.start)?;
            emitter.return_value(value, false);
        }
        Body::Event(state, event) => emitter.event(state, event)?,
        Body::Effect(operation, result) => {
            let arguments = definition
                .parameters
                .iter()
                .map(|p| emitter.locals[&p.name].value.code.clone())
                .collect::<Vec<_>>();
            let array = emitter.array(&arguments);
            let (effect, operation) = emitter
                .catalog
                .effect_operation(operation)
                .expect("catalogued effect operation");
            let value = emitter.effect_call(&effect, &operation, &arguments, &array, result)?;
            emitter.return_value(value, false);
        }
        Body::Primitive(target) => {
            let arguments = definition
                .parameters
                .iter()
                .map(|p| {
                    let value = &emitter.locals[&p.name].value;
                    if p.mode == Ownership::Take {
                        emitter.transfer(value)
                    } else {
                        value.code.clone()
                    }
                })
                .collect::<Vec<_>>();
            let array = emitter.array(&arguments);
            let value = emitter.owned(format!(
                "pear_builtin(ctx,{},{},{array})",
                quoted(target),
                arguments.len()
            ));
            emitter.return_value(value, false);
        }
    }
    emitter.line("if(!out) out=pear_unit();");
    if emitter.failing {
        emitter.line("if(pear_tag(out)!=PEAR_RESULT)out=pear_result(1,out);");
    }
    emitter.line("pear_exit:;");
    for scope in emitter.all_scopes.clone().iter().rev() {
        emitter.cleanup(scope, false);
    }
    emitter.line("if(!out)out=pear_unit();\nreturn out;");
    let symbol = symbol(&definition.name);
    let mut prefix =
        String::from("#include \"pear_runtime.h\"\n#include <string.h>\n#include <stdint.h>\n");
    prefix.push_str(&emitter.boundaries.source());
    if let Body::Constructor(class) = &definition.body {
        if class.destructor.is_some() {
            writeln!(prefix,
                "static void {symbol}_destruct(PearContext *ctx,PearValue *self){{PearValue *r=pear_call(ctx,{},1,&self);pear_drop(ctx,r);}}",
                quoted(&format!("{}.destruct", definition.name))).unwrap();
        }
    }
    let source = format!(
        "{prefix}PearValue *{symbol}(PearContext *ctx,size_t argc,PearValue *const *argv){{\n\
         PearValue *out=NULL;\n{}\
         if(argc>{}){{pear_fail(ctx,\"compiled function arity mismatch\");return pear_unit();}}\n\
         {}\n}}\n",
        emitter.declarations,
        definition.parameters.len(),
        emitter.code
    );
    let modes = definition
        .parameters
        .iter()
        .enumerate()
        .map(|(index, parameter)| {
            let mode = emitter
                .catalog
                .checked
                .functions
                .get(&definition.name)
                .and_then(|sig| sig.parameters.get(index))
                .map_or(parameter.mode, |p| p.mode);
            match mode {
                Ownership::Ref => 'r',
                Ownership::Mut => 'm',
                Ownership::Take => 't',
            }
        })
        .collect();
    Ok(Function {
        name: definition.name.clone(),
        symbol,
        modes,
        source,
    })
}

impl Emitter<'_, '_> {
    fn line(&mut self, line: impl AsRef<str>) {
        self.code.push_str(line.as_ref());
        self.code.push('\n');
    }

    fn fresh(&mut self, prefix: &str) -> String {
        let name = format!("{prefix}_{}", self.next);
        self.next += 1;
        name
    }

    fn variable(&mut self, prefix: &str) -> String {
        let name = self.fresh(prefix);
        writeln!(self.declarations, "PearValue *{name}=NULL;").unwrap();
        name
    }

    fn frame(&self) -> String {
        self.scopes.last().unwrap().frame.clone()
    }

    fn guard(&mut self) {
        self.line("if(pear_context_failed(ctx))goto pear_exit;");
    }

    fn owned(&mut self, expression: String) -> Value {
        let name = self.variable("v");
        let frame = self.frame();
        self.line(format!("{name}=pear_frame_track({frame},{expression});"));
        self.guard();
        Value {
            code: name,
            owner: Owner::Frame(frame),
        }
    }

    // A non-failing callback can satisfy a wider `fails` contract, including
    // when its result is delivered through a task.
    fn callback_result(&mut self, call: String, result: Option<&Type>) -> Value {
        if !matches!(result, Some(Type::Result(..))) {
            return self.owned(call);
        }
        let raw = self.variable("callback");
        self.line(format!("{raw}={call};"));
        self.owned(format!(
            "{raw} && pear_tag({raw})!=PEAR_RESULT ? pear_result(1,{raw}) : {raw}"
        ))
    }

    fn borrow(code: String) -> Value {
        Value {
            code,
            owner: Owner::Borrow,
        }
    }

    fn transfer(&self, value: &Value) -> String {
        match &value.owner {
            Owner::Frame(frame) => format!("pear_frame_take({frame},{})", value.code),
            Owner::Global(name) => format!("pear_global_take(ctx,{})", quoted(name)),
            Owner::Borrow => format!("pear_clone(ctx,{})", value.code),
        }
    }

    fn return_value(&mut self, value: Value, wrap: bool) {
        let transferred = if matches!(value.owner, Owner::Global(_)) {
            format!("pear_clone(ctx,{})", value.code)
        } else {
            self.transfer(&value)
        };
        self.line(format!("out={transferred};"));
        if wrap && self.failing {
            self.line("if(pear_tag(out)!=PEAR_RESULT)out=pear_result(1,out);");
        }
        self.line("goto pear_exit;");
    }

    fn enter_scope(&mut self, provider: Option<String>, group: Option<String>) {
        let frame = self.fresh("frame");
        writeln!(self.declarations, "PearFrame *{frame}=NULL;").unwrap();
        self.line(format!("{frame}=pear_frame_new(ctx);"));
        let scope = Scope {
            frame,
            provider,
            group,
        };
        self.all_scopes.push(scope.clone());
        self.scopes.push(scope);
    }

    fn cleanup(&mut self, scope: &Scope, check: bool) {
        if let Some(group) = &scope.group {
            self.line(format!(
                "if({group}){{\
                 if(out && pear_tag(out)==PEAR_RESULT && !pear_result_is_ok(ctx,out)){{\
                 pear_scope_fail(ctx,{group},out);out=NULL;}}\
                 PearValue *joined=pear_scope_leave(ctx,{group});{group}=NULL;\
                 if(pear_tag(joined)==PEAR_RESULT&&!pear_result_is_ok(ctx,joined)){{\
                 pear_drop(ctx,out);out=joined;\
                 }}else pear_drop(ctx,joined);}}"
            ));
        }
        self.line(format!(
            "if({0}){{pear_frame_free({0});{0}=NULL;}}",
            scope.frame
        ));
        if let Some(provider) = &scope.provider {
            self.line(format!(
                "if({provider}){{pear_end_provide(ctx,{provider});{provider}=NULL;}}"
            ));
        }
        if check {
            self.line("if(out || pear_context_failed(ctx))goto pear_exit;");
        }
    }

    fn array(&mut self, values: &[String]) -> String {
        if values.is_empty() {
            return "NULL".into();
        }
        let name = self.fresh("args");
        writeln!(self.declarations, "PearValue *{name}[{}];", values.len()).unwrap();
        for (index, value) in values.iter().enumerate() {
            self.line(format!("{name}[{index}]={value};"));
        }
        name
    }

    fn names(&mut self, values: &[String]) -> String {
        if values.is_empty() {
            return "NULL".into();
        }
        let name = self.fresh("names");
        writeln!(
            self.declarations,
            "const char *{name}[]={{ {} }};",
            values
                .iter()
                .map(|name| quoted(name))
                .collect::<Vec<_>>()
                .join(",")
        )
        .unwrap();
        name
    }

    fn name(&mut self, expression: &Expr, name: &str) -> Result<Value> {
        let canonical = self
            .catalog
            .checked
            .symbols
            .get(&expression.id)
            .cloned()
            .ok_or_else(|| error(format!("checked name {name} has no canonical symbol")))?;
        if let Some(local) = self.locals.get(&canonical) {
            return Ok(local.value.clone());
        }
        if let Some(field) = canonical.strip_prefix("self.") {
            let this = self
                .locals
                .get("self")
                .ok_or_else(|| error("field has no receiver"))?;
            return Ok(Self::borrow(format!(
                "(PearValue*)pear_field(ctx,{}, {})",
                this.value.code,
                quoted(field)
            )));
        }
        if self.catalog.globals.contains(&canonical) {
            return Ok(Value {
                code: format!("pear_global(ctx,{})", quoted(&canonical)),
                owner: Owner::Global(canonical),
            });
        }
        if self.catalog.effect_operation(&canonical).is_some() {
            let thunk = format!("$effect-value:{canonical}");
            if !self.catalog.definitions.contains_key(&thunk) {
                let signature = &self.catalog.checked.functions[&canonical];
                let parameters = signature
                    .parameters
                    .iter()
                    .map(|p| parameter(&p.name, p.mode))
                    .collect();
                let result = if signature.fails.is_empty() {
                    signature.returns.clone()
                } else {
                    let failure = if signature.fails.len() == 1 {
                        signature.fails[0].clone()
                    } else {
                        Type::Named(
                            pear_core::types::ERROR_UNION_NAME.into(),
                            signature.fails.clone(),
                        )
                    };
                    Type::Result(Box::new(signature.returns.clone()), Box::new(failure))
                };
                self.catalog.insert(
                    &self.definition.module,
                    thunk.clone(),
                    vec![],
                    Body::Effect(canonical, result),
                    parameters,
                );
            }
            return Ok(self.owned(format!("pear_function(ctx,{},0,NULL)", quoted(&thunk))));
        }
        if self.catalog.definitions.contains_key(&canonical)
            || self.catalog.checked.functions.contains_key(&canonical)
        {
            self.primitive_value(&canonical);
            return Ok(self.owned(format!("pear_function(ctx,{},0,NULL)", quoted(&canonical))));
        }
        Err(error(format!("no checked storage for {name}")))
    }

    fn primitive_value(&mut self, name: &str) {
        if self.catalog.definitions.contains_key(name) {
            return;
        }
        if let Some(target) = pear_runtime::primitive_target(name) {
            let parameters = self.catalog.checked.functions[name]
                .parameters
                .iter()
                .map(|p| parameter(&p.name, p.mode))
                .collect();
            self.catalog.insert(
                &self.definition.module,
                name.into(),
                vec![],
                Body::Primitive(target.into()),
                parameters,
            );
        }
    }

    fn call_name(&self, callee: &Expr) -> Option<String> {
        if let Some(name) = self.catalog.checked.symbols.get(&callee.id) {
            if self.locals.contains_key(name) {
                return None;
            }
            if self.catalog.definitions.contains_key(name)
                || self.catalog.checked.functions.contains_key(name)
            {
                return Some(name.clone());
            }
        }
        None
    }

    fn literal(&mut self, literal: &Literal, ty: Option<&Type>) -> Value {
        let ty = match ty {
            Some(Type::Named(name, _)) => {
                self.catalog.checked.refinements.get(name).map(|r| &r.base)
            }
            ty => ty,
        };
        let expression = match literal {
            Literal::Unit => "pear_unit()".into(),
            Literal::Bool(value) => format!("pear_bool({})", i32::from(*value)),
            Literal::Int(value) if *value >= 0 && ty == Some(&Type::Nat) => {
                format!("pear_nat(UINT64_C({value}))")
            }
            Literal::Int(value) if ty == Some(&Type::Float) => format!("pear_float({value}.0)"),
            Literal::Int(i64::MIN) => "pear_int(INT64_MIN)".into(),
            Literal::Int(value) => format!("pear_int(INT64_C({value}))"),
            Literal::Nat(value) if ty == Some(&Type::Int) => format!("pear_int(INT64_C({value}))"),
            Literal::Nat(value) if ty == Some(&Type::Float) => format!("pear_float({value}.0)"),
            Literal::Nat(value) => format!("pear_nat(UINT64_C({value}))"),
            Literal::Float(value) => format!("pear_float({value:e})"),
            Literal::String(value) => format!("pear_string({},{})", quoted(value), value.len()),
        };
        self.owned(expression)
    }

    fn expr(&mut self, expression: &Expr) -> Result<Value> {
        match &expression.kind {
            ExprKind::Literal(literal) => {
                let ty = self.catalog.checked.types.get(&expression.id).cloned();
                Ok(self.literal(literal, ty.as_ref()))
            }
            ExprKind::Name(name) => self.name(expression, name),
            ExprKind::Tuple(items) | ExprKind::List(items) | ExprKind::Set(items) => {
                let tag = match expression.kind {
                    ExprKind::Tuple(_) => "PEAR_TUPLE",
                    ExprKind::List(_) => "PEAR_LIST",
                    _ => "PEAR_SET",
                };
                let values = items
                    .iter()
                    .map(|item| self.input(item))
                    .collect::<Result<Vec<_>>>()?;
                let transferred = values
                    .iter()
                    .map(|value| self.transfer(value))
                    .collect::<Vec<_>>();
                let array = self.array(&transferred);
                Ok(self.owned(format!(
                    "pear_sequence_owned(ctx,{tag},{},{array})",
                    values.len()
                )))
            }
            ExprKind::Map(items) => {
                let mut keys = vec![];
                let mut values = vec![];
                for (key, value) in items {
                    keys.push(self.input(key)?);
                    values.push(self.input(value)?);
                }
                let keys = keys
                    .iter()
                    .map(|value| self.transfer(value))
                    .collect::<Vec<_>>();
                let values = values
                    .iter()
                    .map(|value| self.transfer(value))
                    .collect::<Vec<_>>();
                let ka = self.array(&keys);
                let va = self.array(&values);
                Ok(self.owned(format!("pear_map_owned(ctx,{},{ka},{va})", items.len())))
            }
            ExprKind::Unary { operator, operand } => {
                if operator == "take" {
                    return self.take(operand);
                }
                let value = self.expr(operand)?;
                if operator == "ref" || operator == "mut" {
                    Ok(value)
                } else {
                    Ok(self.owned(format!(
                        "pear_unary(ctx,{}, {})",
                        quoted(operator),
                        value.code
                    )))
                }
            }
            ExprKind::Binary {
                left,
                operator,
                right,
            } => {
                let left = self.expr(left)?;
                if ["and", "or", "implies"].contains(&operator.as_str()) {
                    let result = self.variable("logic");
                    let condition = match operator.as_str() {
                        "and" | "implies" => format!("pear_as_bool(ctx,{})", left.code),
                        _ => format!("!pear_as_bool(ctx,{})", left.code),
                    };
                    self.line(format!("if({condition}){{"));
                    let right = self.expr(right)?;
                    self.line(format!(
                        "{result}=pear_bool(pear_as_bool(ctx,{}));",
                        right.code
                    ));
                    self.line(format!(
                        "}}else{{{result}=pear_bool({});}}",
                        i32::from(operator != "and")
                    ));
                    Ok(self.owned(result))
                } else {
                    let right = self.expr(right)?;
                    Ok(self.owned(format!(
                        "pear_binary(ctx,{}, {},{})",
                        quoted(operator),
                        left.code,
                        right.code
                    )))
                }
            }
            ExprKind::CompareChain {
                operands,
                operators,
            } => {
                let mut left =
                    self.expr(operands.first().ok_or_else(|| error("empty comparison"))?)?;
                let flag = self.fresh("comparison");
                writeln!(self.declarations, "int {flag}=1;").unwrap();
                self.line(format!("{flag}=1;"));
                for (operator, right) in operators.iter().zip(&operands[1..]) {
                    self.line(format!("if({flag}){{"));
                    let right = self.expr(right)?;
                    let value = self.owned(format!(
                        "pear_binary(ctx,{}, {},{})",
                        quoted(operator),
                        left.code,
                        right.code
                    ));
                    self.line(format!("{flag}=pear_as_bool(ctx,{});", value.code));
                    left = right;
                }
                for _ in operators {
                    self.line("}");
                }
                Ok(self.owned(format!("pear_bool({flag})")))
            }
            ExprKind::Call {
                callee, arguments, ..
            } => self.call(
                callee,
                arguments,
                false,
                self.catalog.checked.types.get(&expression.id).cloned(),
            ),
            ExprKind::Member { value, name } => {
                if self
                    .catalog
                    .checked
                    .symbols
                    .get(&expression.id)
                    .is_some_and(|name| {
                        self.catalog.globals.contains(name)
                            || self
                                .catalog
                                .checked
                                .functions
                                .get(name)
                                .is_some_and(|signature| {
                                    signature
                                        .parameters
                                        .first()
                                        .is_none_or(|p| p.name != "self")
                                        || !self.catalog.checked.types.contains_key(&value.id)
                                })
                    })
                {
                    return self.name(expression, name);
                }
                let value = self.expr(value)?;
                Ok(Self::borrow(format!(
                    "(PearValue*)pear_field(ctx,{}, {})",
                    value.code,
                    quoted(name)
                )))
            }
            ExprKind::Index { value, index } => {
                let value = self.expr(value)?;
                let index = self.expr(index)?;
                Ok(Self::borrow(format!(
                    "(PearValue*)pear_index(ctx,{}, {})",
                    value.code, index.code
                )))
            }
            ExprKind::With { value, fields } => {
                let value = self.expr(value)?;
                let mut names = vec![];
                let mut values = vec![];
                for (name, expression) in fields {
                    names.push(name.clone());
                    values.push(self.expr(expression)?.code);
                }
                let names = self.names(&names);
                let array = self.array(&values);
                Ok(self.owned(format!(
                    "pear_with(ctx,{}, {},{names},{array})",
                    value.code,
                    values.len()
                )))
            }
            ExprKind::Try(operand) => {
                let value = self.expr(operand)?;
                self.line(format!("if(!pear_result_is_ok(ctx,{})){{", value.code));
                self.return_value(value.clone(), false);
                self.line("}");
                // A call returns a fresh owner. Move its buffer through `try`;
                // named results can be read again and still need the copy below.
                if matches!(operand.kind, ExprKind::Call { .. })
                    && matches!(
                        self.catalog.checked.types.get(&expression.id),
                        Some(Type::Bytes | Type::String)
                    )
                {
                    return Ok(self.owned(format!("pear_result_take(ctx,{})", value.code)));
                }
                Ok(self.owned(format!(
                    "pear_is_copyable(pear_result_value(ctx,{0}))?\
                     pear_clone(ctx,pear_result_value(ctx,{0})):pear_result_take(ctx,{0})",
                    value.code
                )))
            }

            ExprKind::Spawn(value) => {
                if let ExprKind::Call {
                    callee, arguments, ..
                } = &value.kind
                {
                    self.call(
                        callee,
                        arguments,
                        true,
                        self.catalog.checked.types.get(&value.id).cloned(),
                    )
                } else {
                    Err(error("spawn requires a checked function call"))
                }
            }
            ExprKind::Await(value) => {
                let value = self.expr(value)?;
                Ok(self.callback_result(
                    format!("pear_await(ctx,{})", value.code),
                    self.catalog.checked.types.get(&expression.id),
                ))
            }
            ExprKind::If {
                condition,
                then_block,
                else_block,
            } => {
                let condition = self.expr(condition)?;
                let result = self.variable("branch");
                self.line(format!("if(pear_as_bool(ctx,{})){{", condition.code));
                let yes = self.block(then_block, None, None)?;
                self.line(format!("{result}={};", yes.code));
                self.line("}else{");
                let no = if let Some(block) = else_block {
                    self.block(block, None, None)?
                } else {
                    self.owned("pear_unit()".into())
                };
                self.line(format!("{result}={};\n}}", no.code));
                Ok(Value {
                    code: result,
                    owner: Owner::Frame(self.frame()),
                })
            }
            ExprKind::Match { value, arms } => self.match_value(value, arms),
            ExprKind::Lambda {
                parameters,
                body,
                return_type,
            } => self.lambda(expression, parameters, body, return_type),
        }
    }

    fn input(&mut self, expression: &Expr) -> Result<Value> {
        let mut value = self.expr(expression)?;
        if matches!(
            expression.kind,
            ExprKind::Name(_) | ExprKind::Member { .. } | ExprKind::Index { .. }
        ) {
            value.owner = Owner::Borrow;
        }
        Ok(value)
    }

    fn take(&mut self, expression: &Expr) -> Result<Value> {
        let transferred = match &expression.kind {
            ExprKind::Index { value, index } => {
                let value = self.expr(value)?;
                let index = self.expr(index)?;
                format!("pear_index_take(ctx,{},{})", value.code, index.code)
            }
            ExprKind::Member { value, name } => {
                let value = self.expr(value)?;
                format!("pear_field_take(ctx,{},{})", value.code, quoted(name))
            }
            ExprKind::Name(_)
                if self
                    .catalog
                    .checked
                    .symbols
                    .get(&expression.id)
                    .is_some_and(|name| name.starts_with("self.")) =>
            {
                let field = self.catalog.checked.symbols[&expression.id]
                    .strip_prefix("self.")
                    .unwrap();
                format!(
                    "pear_field_take(ctx,{},{})",
                    self.locals["self"].value.code,
                    quoted(field)
                )
            }
            _ => {
                let value = self.expr(expression)?;
                self.transfer(&value)
            }
        };
        Ok(self.owned(transferred))
    }

    fn call(
        &mut self,
        callee: &Expr,
        arguments: &[Argument],
        spawn: bool,
        output_type: Option<Type>,
    ) -> Result<Value> {
        let canonical = self.call_name(callee);
        if let Some(name) = canonical
            .as_deref()
            .filter(|name| *name == "Ok" || *name == "Err")
        {
            if arguments.len() != 1 {
                return Err(error("result constructor requires one payload"));
            }
            let argument = &arguments[0];
            let value = if argument.mode == Ownership::Take {
                self.take(&argument.value)?
            } else {
                self.input(&argument.value)?
            };
            return Ok(self.owned(format!(
                "pear_result({},{})",
                i32::from(name == "Ok"),
                self.transfer(&value)
            )));
        }
        let mut values = vec![];
        if let (Some(name), ExprKind::Member { value, .. }) = (&canonical, &callee.kind) {
            let method = self
                .catalog
                .checked
                .functions
                .get(name)
                .is_some_and(|function| {
                    function
                        .parameters
                        .first()
                        .is_some_and(|p| p.name == "self")
                });
            if method && self.catalog.checked.types.contains_key(&value.id) {
                values.push(self.expr(value)?.code);
            }
        }
        let parameters = canonical
            .as_ref()
            .and_then(|name| self.catalog.definitions.get(name))
            .map(|definition| {
                definition
                    .parameters
                    .iter()
                    .map(|parameter| parameter.name.clone())
                    .collect::<Vec<_>>()
            })
            .or_else(|| match self.catalog.checked.types.get(&callee.id) {
                Some(Type::Function(function)) => Some(
                    function
                        .parameters
                        .iter()
                        .map(|parameter| parameter.name.clone())
                        .collect(),
                ),
                _ => None,
            });
        let mut positional = values.len();
        if let Some(parameters) = &parameters {
            values.resize(parameters.len(), "NULL".into());
        }
        for argument in arguments {
            let value = if argument.mode == Ownership::Take {
                self.take(&argument.value)?
            } else {
                self.expr(&argument.value)?
            };
            let value = if argument.mode == Ownership::Take {
                self.transfer(&value)
            } else {
                value.code
            };
            if let Some(parameters) = &parameters {
                let index = if let Some(label) = &argument.label {
                    parameters
                        .iter()
                        .position(|name| name == label)
                        .ok_or_else(|| {
                            error(format!("checked call has unknown argument label {label}"))
                        })?
                } else {
                    let index = positional;
                    positional += 1;
                    index
                };
                let slot = values
                    .get_mut(index)
                    .ok_or_else(|| error("checked call has too many arguments"))?;
                *slot = value;
            } else {
                values.push(value);
            }
        }
        let array = self.array(&values);
        let call = if let Some(name) = canonical {
            if spawn {
                self.primitive_value(&name);
                let group = self
                    .scopes
                    .iter()
                    .rev()
                    .find_map(|scope| scope.group.clone())
                    .ok_or_else(|| error("spawn is outside a task scope"))?;
                format!(
                    "pear_spawn(ctx,{group},{},{},{array})",
                    quoted(&name),
                    values.len()
                )
            } else if self.catalog.definitions.contains_key(&name) {
                format!("pear_call(ctx,{},{},{array})", quoted(&name), values.len())
            } else if let Some((effect, operation)) = self.catalog.effect_operation(&name) {
                let ty =
                    output_type.ok_or_else(|| error("checked effect call has no result type"))?;
                return self.effect_call(&effect, &operation, &values, &array, &ty);
            } else {
                format!(
                    "pear_builtin(ctx,{},{},{array})",
                    quoted(pear_runtime::primitive_target(&name).unwrap_or(&name)),
                    values.len()
                )
            }
        } else {
            let function = self.expr(callee)?;
            if spawn {
                let group = self
                    .scopes
                    .iter()
                    .rev()
                    .find_map(|scope| scope.group.clone())
                    .ok_or_else(|| error("spawn is outside a task scope"))?;
                format!(
                    "pear_spawn_invoke(ctx,{group},{},{},{array})",
                    function.code,
                    values.len()
                )
            } else {
                let invoke = format!(
                    "pear_invoke(ctx,{},{},{array})",
                    function.code,
                    values.len()
                );
                return Ok(self.callback_result(invoke, output_type.as_ref()));
            }
        };
        Ok(self.owned(call))
    }

    fn effect_call(
        &mut self,
        effect: &str,
        operation: &str,
        values: &[String],
        array: &str,
        ty: &Type,
    ) -> Result<Value> {
        let call = if effect == "std.files.Files" {
            format!(
                "pear_effect_call(ctx,{},{},{},{array})",
                quoted(effect),
                quoted(operation),
                values.len()
            )
        } else {
            let descriptor = self.boundaries.add(self.catalog.checked, ty)?;
            format!(
                "pear_effect_call_typed(ctx,{},{},{},{array},{descriptor})",
                quoted(effect),
                quoted(operation),
                values.len()
            )
        };
        Ok(self.owned(call))
    }

    fn bind(&mut self, pattern: &Pattern, value: Value, global: bool) -> Result<()> {
        match &pattern.kind {
            PatternKind::Name(name) => {
                if global {
                    let name = format!("{}.{}", self.definition.module, name);
                    if matches!(value.owner, Owner::Borrow) {
                        self.line(format!(
                            "pear_global_borrow(ctx,{},{});",
                            quoted(&name),
                            value.code
                        ));
                    } else {
                        self.line(format!(
                            "pear_global_set(ctx,{},{});",
                            quoted(&name),
                            self.transfer(&value)
                        ));
                    }
                    self.guard();
                } else {
                    let variable = self.variable("local");
                    self.line(format!("{variable}={};", value.code));
                    self.locals.insert(
                        name.clone(),
                        Local {
                            value: Value {
                                code: variable,
                                owner: value.owner,
                            },
                            mutable_parameter: false,
                        },
                    );
                }
            }
            PatternKind::Tuple(patterns) => {
                for (index, pattern) in patterns.iter().enumerate() {
                    let index = self.owned(format!("pear_nat({index})"));
                    let operation = if matches!(value.owner, Owner::Borrow) {
                        format!(
                            "pear_clone(ctx,pear_index(ctx,{},{}))",
                            value.code, index.code
                        )
                    } else {
                        format!("pear_index_take(ctx,{},{})", value.code, index.code)
                    };
                    let item = self.owned(operation);
                    self.bind(pattern, item, global)?;
                }
            }
            PatternKind::Wildcard => {}
            _ => return Err(error("only names and tuples can bind outside match")),
        }
        Ok(())
    }

    fn assign(&mut self, target: &Expr, value: Value) -> Result<()> {
        match &target.kind {
            ExprKind::Name(name) => {
                let symbol = self
                    .catalog
                    .checked
                    .symbols
                    .get(&target.id)
                    .cloned()
                    .ok_or_else(|| {
                        error(format!(
                            "checked assignment to {name} has no canonical symbol"
                        ))
                    })?;
                if let Some(local) = self.locals.get(&symbol).cloned() {
                    if local.mutable_parameter {
                        self.line(format!(
                            "pear_assign_owned(ctx,{},{});",
                            local.value.code,
                            self.transfer(&value)
                        ));
                    } else {
                        match local.value.owner {
                            Owner::Frame(ref frame) => {
                                let fresh = self.variable("assigned");
                                self.line(format!("{fresh}={};", self.transfer(&value)));
                                self.line(format!(
                                    "pear_drop(ctx,pear_frame_take({frame},{}));",
                                    local.value.code
                                ));
                                self.line(format!(
                                    "{}=pear_frame_track({frame},{fresh});",
                                    local.value.code
                                ));
                            }
                            _ => return Err(error(format!("cannot assign borrowed local {name}"))),
                        }
                    }
                } else if let Some(field) = symbol.strip_prefix("self.") {
                    let this = self.locals["self"].value.code.clone();
                    self.line(format!(
                        "pear_set_field_owned(ctx,{this},{},{});",
                        quoted(field),
                        self.transfer(&value)
                    ));
                } else {
                    self.line(format!(
                        "pear_assign_owned(ctx,pear_global(ctx,{}),{});",
                        quoted(&symbol),
                        self.transfer(&value)
                    ));
                }
            }
            ExprKind::Tuple(targets) => {
                let mut items = vec![];
                for index in 0..targets.len() {
                    let index = self.owned(format!("pear_nat({index})"));
                    let operation = if matches!(value.owner, Owner::Borrow) {
                        format!(
                            "pear_clone(ctx,pear_index(ctx,{},{}))",
                            value.code, index.code
                        )
                    } else {
                        format!("pear_index_take(ctx,{},{})", value.code, index.code)
                    };
                    items.push(self.owned(operation));
                }
                for (target, item) in targets.iter().zip(items) {
                    self.assign(target, item)?;
                }
            }
            ExprKind::Member {
                value: receiver,
                name,
            } => {
                let receiver = self.expr(receiver)?;
                self.line(format!(
                    "pear_set_field_owned(ctx,{}, {},{});",
                    receiver.code,
                    quoted(name),
                    self.transfer(&value)
                ));
            }
            ExprKind::Index {
                value: receiver,
                index,
            } => {
                let receiver = self.expr(receiver)?;
                let index = self.expr(index)?;
                self.line(format!(
                    "pear_set_index_owned(ctx,{}, {},{});",
                    receiver.code,
                    index.code,
                    self.transfer(&value)
                ));
            }
            _ => return Err(error("invalid checked assignment target")),
        }
        self.guard();
        Ok(())
    }

    fn block(
        &mut self,
        block: &Block,
        provider: Option<String>,
        group: Option<String>,
    ) -> Result<Value> {
        let locals = self.locals.clone();
        let outer = self.frame();
        let result = self.variable("block");
        self.line(format!("{result}=NULL;"));
        self.enter_scope(provider, group);
        let length = block.statements.len();
        for (index, statement) in block.statements.iter().enumerate() {
            if index + 1 == length {
                if let StmtKind::Expression(expression) = &statement.kind {
                    let value = self.expr(expression)?;
                    let transferred = if matches!(value.owner, Owner::Global(_)) {
                        format!("pear_clone(ctx,{})", value.code)
                    } else {
                        self.transfer(&value)
                    };
                    self.line(format!("{result}=pear_frame_track({outer},{transferred});"));
                    continue;
                }
            }
            self.statement(statement, false)?;
        }
        self.line(format!(
            "if(!{result}){result}=pear_frame_track({outer},pear_unit());"
        ));
        let scope = self.scopes.pop().unwrap();
        self.cleanup(&scope, true);
        self.locals = locals;
        Ok(Value {
            code: result,
            owner: Owner::Frame(outer),
        })
    }

    fn discard(&mut self, value: Value) {
        if !matches!(value.owner, Owner::Borrow | Owner::Global(_)) {
            self.line(format!("pear_drop(ctx,{});", self.transfer(&value)));
        }
    }

    fn statements(&mut self, block: &Block, implicit_return: bool, global: bool) -> Result<()> {
        for (index, statement) in block.statements.iter().enumerate() {
            if implicit_return && index + 1 == block.statements.len() {
                if let StmtKind::Expression(expression) = &statement.kind {
                    let value = self.expr(expression)?;
                    self.return_value(value, true);
                    continue;
                }
            }
            self.statement(statement, global)?;
        }
        Ok(())
    }

    fn statement(&mut self, statement: &Stmt, global: bool) -> Result<()> {
        match &statement.kind {
            StmtKind::Expression(expression) => {
                let value = self.expr(expression)?;
                if !matches!(
                    expression.kind,
                    ExprKind::Name(_) | ExprKind::Member { .. } | ExprKind::Index { .. }
                ) {
                    self.discard(value);
                }
            }
            StmtKind::Binding { pattern, value, .. } => {
                let source = value;
                let mut value = self.expr(source)?;
                if matches!(
                    source.kind,
                    ExprKind::Name(_) | ExprKind::Member { .. } | ExprKind::Index { .. }
                ) {
                    let mut ty = self.catalog.checked.types.get(&source.id);
                    while let Some(Type::Named(name, _)) = ty {
                        ty = self
                            .catalog
                            .checked
                            .refinements
                            .get(name)
                            .map(|refinement| &refinement.base);
                    }
                    if ty.is_some_and(|ty| {
                        matches!(
                            ty,
                            Type::Unit
                                | Type::Bool
                                | Type::Int
                                | Type::Nat
                                | Type::Float
                                | Type::Never
                        )
                    }) {
                        value = self.owned(format!("pear_clone(ctx,{})", value.code));
                    } else {
                        value.owner = Owner::Borrow;
                    }
                }
                self.bind(pattern, value, global)?;
            }
            StmtKind::ValuePrototype { name, value, .. } => {
                let value = self.expr(value)?;
                self.line(format!("pear_freeze({});", value.code));
                self.bind(
                    &Pattern {
                        kind: PatternKind::Name(name.clone()),
                        span: statement.span.clone(),
                    },
                    value,
                    global,
                )?;
            }
            StmtKind::Assignment {
                target,
                value,
                operator,
            } => {
                let value = if operator == "=" {
                    self.input(value)?
                } else {
                    let left = self.expr(target)?;
                    let right = self.expr(value)?;
                    self.owned(format!(
                        "pear_binary(ctx,{}, {},{})",
                        quoted(operator.trim_end_matches('=')),
                        left.code,
                        right.code
                    ))
                };
                self.assign(target, value)?;
            }
            StmtKind::Return(value) => {
                if matches!(self.definition.body, Body::Constructor(_)) {
                    let value = self.locals["self"].value.clone();
                    self.return_value(value, false);
                    return Ok(());
                }
                let value = if let Some(value) = value {
                    self.expr(value)?
                } else {
                    self.owned("pear_unit()".into())
                };
                self.return_value(value, true);
            }
            StmtKind::If {
                condition,
                then_block,
                else_block,
            } => {
                let condition = self.expr(condition)?;
                self.line(format!("if(pear_as_bool(ctx,{})){{", condition.code));
                let value = self.block(then_block, None, None)?;
                self.discard(value);
                self.line("}else{");
                if let Some(block) = else_block {
                    let value = self.block(block, None, None)?;
                    self.discard(value);
                }
                self.line("}");
            }
            StmtKind::Repeat { count, body } => {
                let count = self.expr(count)?;
                let limit = self.fresh("limit");
                let index = self.fresh("iteration");
                writeln!(self.declarations, "uint64_t {limit}=0,{index}=0;").unwrap();
                self.line(format!(
                    "{limit}=pear_as_nat(ctx,{});{index}=0;",
                    count.code
                ));
                self.guard();
                self.loop_body(
                    body,
                    None,
                    format!("{index}<{limit}"),
                    Some(format!("++{index};")),
                )?;
            }
            StmtKind::While { condition, body } => {
                let next = self.fresh("next");
                let done = self.fresh("done");
                self.loops.push(Loop {
                    depth: self.scopes.len(),
                    next: next.clone(),
                    done: done.clone(),
                });
                self.line(format!("{next}:;"));
                self.loop_guard();
                self.enter_scope(None, None);
                let condition = self.expr(condition)?;
                let test = self.fresh("test");
                writeln!(self.declarations, "int {test}=0;").unwrap();
                self.line(format!("{test}=pear_as_bool(ctx,{});", condition.code));
                let scope = self.scopes.pop().unwrap();
                self.cleanup(&scope, true);
                self.line(format!("if(!{test})goto {done};"));
                let value = self.block(body, None, None)?;
                self.discard(value);
                self.line(format!("goto {next};\n{done}:;"));
                self.loops.pop();
            }
            StmtKind::For {
                pattern,
                iterable,
                body,
            } => {
                let iterable = self.expr(iterable)?;
                let index = self.fresh("iteration");
                writeln!(self.declarations, "uint64_t {index}=0;").unwrap();
                self.line(format!("{index}=0;"));
                self.loop_body(
                    body,
                    Some((pattern, &iterable, index.clone())),
                    format!("{index}<pear_length(ctx,{})", iterable.code),
                    Some(format!("++{index};")),
                )?;
            }
            StmtKind::Break | StmtKind::Continue => {
                let current = self
                    .loops
                    .last()
                    .ok_or_else(|| error("loop control outside a loop"))?;
                let depth = current.depth;
                let label = if matches!(statement.kind, StmtKind::Break) {
                    &current.done
                } else {
                    &current.next
                }
                .clone();
                for scope in self.scopes[depth..].to_vec().iter().rev() {
                    self.cleanup(scope, true);
                }
                self.line(format!("goto {label};"));
            }
            StmtKind::Provide {
                effect: _,
                provider,
                body,
            } => {
                let provider = self.expr(provider)?;
                let scope = self.fresh("provider");
                writeln!(self.declarations, "PearProviderScope *{scope}=NULL;").unwrap();
                let effect = self
                    .catalog
                    .checked
                    .symbols
                    .get(&statement.id)
                    .cloned()
                    .ok_or_else(|| {
                        error("checked provide statement has no canonical effect symbol")
                    })?;
                self.line(format!(
                    "{scope}=pear_provide(ctx,{},{});",
                    quoted(&effect),
                    provider.code
                ));
                let value = self.block(body, Some(scope), None)?;
                self.discard(value);
            }
            StmtKind::Scope(body) => {
                let group = self.fresh("group");
                writeln!(self.declarations, "PearTaskGroup *{group}=NULL;").unwrap();
                self.line(format!("{group}=pear_scope_enter(ctx);"));
                let value = self.block(body, None, Some(group))?;
                self.discard(value);
            }
            StmtKind::Import(_)
            | StmtKind::Function(_)
            | StmtKind::Type(_)
            | StmtKind::Class(_)
            | StmtKind::TypePrototype { .. }
            | StmtKind::Effect(_)
            | StmtKind::State(_)
            | StmtKind::Model(_) => {}
        }
        Ok(())
    }

    fn loop_guard(&mut self) {
        self.line("if(pear_cancelled(ctx)){pear_fail(ctx,\"task cancelled\");goto pear_exit;}");
    }

    fn loop_body(
        &mut self,
        body: &Block,
        binding: Option<(&Pattern, &Value, String)>,
        condition: String,
        increment: Option<String>,
    ) -> Result<()> {
        let start = self.fresh("loop");
        let next = self.fresh("next");
        let done = self.fresh("done");
        self.loops.push(Loop {
            depth: self.scopes.len(),
            next: next.clone(),
            done: done.clone(),
        });
        self.line(format!("{start}:;\nif(!({condition}))goto {done};"));
        self.loop_guard();
        let locals = self.locals.clone();
        self.enter_scope(None, None);
        if let Some((pattern, iterable, index)) = binding {
            let key = self.owned(format!("pear_nat({index})"));
            let value = self.owned(format!(
                "pear_clone(ctx,pear_index(ctx,{},{}))",
                iterable.code, key.code
            ));
            self.bind(pattern, value, false)?;
        }
        self.statements(body, false, false)?;
        let scope = self.scopes.pop().unwrap();
        self.cleanup(&scope, true);
        self.locals = locals;
        self.line(format!("{next}:;"));
        if let Some(increment) = increment {
            self.line(increment);
        }
        self.line(format!("goto {start};\n{done}:;"));
        self.loops.pop();
        Ok(())
    }

    fn pattern(&mut self, pattern: &Pattern, value: &Value) -> Result<String> {
        match &pattern.kind {
            PatternKind::Name(name) => {
                self.locals.insert(
                    name.clone(),
                    Local {
                        value: Value {
                            code: value.code.clone(),
                            owner: Owner::Borrow,
                        },
                        mutable_parameter: false,
                    },
                );
                Ok("1".into())
            }
            PatternKind::Wildcard => Ok("1".into()),
            PatternKind::Literal(literal) => {
                let literal = self.literal(literal, None);
                Ok(format!("pear_equal({}, {})", value.code, literal.code))
            }
            PatternKind::Tuple(patterns) => {
                let mut tests = vec![
                    format!("pear_tag({})==PEAR_TUPLE", value.code),
                    format!("pear_length(ctx,{})=={}", value.code, patterns.len()),
                ];
                for (index, pattern) in patterns.iter().enumerate() {
                    let key = self.owned(format!("pear_nat({index})"));
                    let item = Self::borrow(format!(
                        "(PearValue*)pear_index(ctx,{}, {})",
                        value.code, key.code
                    ));
                    tests.push(self.pattern(pattern, &item)?);
                }
                Ok(tests.join(" && "))
            }
            PatternKind::Variant { name, arguments } => {
                let variant = name.rsplit('.').next().unwrap_or(name);
                if variant == "Ok" || variant == "Err" {
                    let mut tests = vec![
                        format!("pear_tag({})==PEAR_RESULT", value.code),
                        format!(
                            "pear_result_is_ok(ctx,{})=={}",
                            value.code,
                            i32::from(variant == "Ok")
                        ),
                    ];
                    if let Some(pattern) = arguments.first() {
                        let payload = Self::borrow(format!(
                            "(PearValue*)pear_result_value(ctx,{})",
                            value.code
                        ));
                        tests.push(self.pattern(pattern, &payload)?);
                    }
                    Ok(tests.join(" && "))
                } else {
                    let class = self
                        .catalog
                        .checked
                        .functions
                        .keys()
                        .find(|class| class.ends_with(&format!(".{variant}")))
                        .cloned()
                        .unwrap_or_else(|| name.clone());
                    Ok(format!(
                        "pear_tag({})==PEAR_OBJECT && strcmp(pear_class_name(ctx,{}),{})==0",
                        value.code,
                        value.code,
                        quoted(&class)
                    ))
                }
            }
        }
    }

    fn match_value(&mut self, expression: &Expr, arms: &[MatchArm]) -> Result<Value> {
        let value = self.expr(expression)?;
        let result = self.variable("match");
        let done = self.fresh("match_done");
        let frame = self.frame();
        for arm in arms {
            let locals = self.locals.clone();
            let condition = self.pattern(&arm.pattern, &value)?;
            self.line(format!("if({condition}){{"));
            self.enter_scope(None, None);
            if let Some(guard) = &arm.guard {
                let guard = self.expr(guard)?;
                self.line(format!("if(pear_as_bool(ctx,{})){{", guard.code));
            }
            self.match_bind(&arm.pattern, value.clone())?;
            let arm_value = self.block(&arm.body, None, None)?;
            self.line(format!(
                "{result}=pear_frame_track({frame},{});",
                self.transfer(&arm_value)
            ));
            let scope = self.scopes.pop().unwrap();
            self.cleanup(&scope, true);
            self.line(format!("goto {done};"));
            if arm.guard.is_some() {
                self.line("}");
                self.cleanup(&scope, true);
            }
            self.line("}");
            self.locals = locals;
        }
        self.line("pear_fail(ctx,\"checked match did not select an arm\");goto pear_exit;");
        self.line(format!("{done}:;"));
        Ok(Value {
            code: result,
            owner: Owner::Frame(frame),
        })
    }

    fn match_bind(&mut self, pattern: &Pattern, value: Value) -> Result<()> {
        match &pattern.kind {
            PatternKind::Name(_) => {
                let value = self.owned(format!(
                    "pear_is_copyable({0})?pear_clone(ctx,{0}):{1}",
                    value.code,
                    self.transfer(&value)
                ));
                self.bind(pattern, value, false)
            }
            PatternKind::Variant { name, arguments } if name == "Ok" || name == "Err" => {
                if let Some(pattern) = arguments.first() {
                    let payload = self.owned(format!(
                        "pear_is_copyable(pear_result_value(ctx,{0}))?\
                         pear_clone(ctx,pear_result_value(ctx,{0})):pear_result_take(ctx,{0})",
                        value.code
                    ));
                    self.bind_match_payload(pattern, payload)?;
                }
                Ok(())
            }
            PatternKind::Tuple(patterns) => {
                for (index, pattern) in patterns.iter().enumerate() {
                    let index = self.owned(format!("pear_nat({index})"));
                    let item = self.owned(format!(
                        "pear_is_copyable({0})?pear_clone(ctx,pear_index(ctx,{0},{1})):\
                         pear_index_take(ctx,{0},{1})",
                        value.code, index.code
                    ));
                    self.bind_match_payload(pattern, item)?;
                }
                Ok(())
            }
            PatternKind::Literal(_) | PatternKind::Wildcard => Ok(()),
            PatternKind::Variant { .. } => Ok(()),
        }
    }

    fn bind_match_payload(&mut self, pattern: &Pattern, value: Value) -> Result<()> {
        if matches!(pattern.kind, PatternKind::Name(_)) {
            self.bind(pattern, value, false)
        } else {
            self.match_bind(pattern, value)
        }
    }

    fn constructor(&mut self, class: &ClassDecl) -> Result<()> {
        let mut names = vec![];
        let mut values = vec![];
        for name in &self.definition.fields {
            let value = if let Some(local) = self.locals.get(name) {
                local.value.clone()
            } else if let Some(default) = class
                .fields
                .iter()
                .find(|field| &field.name == name)
                .and_then(|field| field.default.as_ref())
            {
                self.expr(default)?
            } else {
                self.owned("pear_unit()".into())
            };
            names.push(name.clone());
            values.push(value);
        }
        let transferred = values
            .iter()
            .map(|value| self.transfer(value))
            .collect::<Vec<_>>();
        let array = self.array(&transferred);
        let names = self.names(&names);
        let destructor = if class.destructor.is_some() {
            format!("{}_destruct", symbol(&self.definition.name))
        } else {
            "NULL".into()
        };
        let value = self.owned(format!(
            "pear_object_owned(ctx,{},{},{names},{array},{destructor})",
            quoted(&self.definition.name),
            values.len()
        ));
        self.locals.insert(
            "self".into(),
            Local {
                value: value.clone(),
                mutable_parameter: true,
            },
        );
        if let Some(constructor) = &class.constructor {
            if let Some(body) = &constructor.body {
                self.statements(body, false, false)?;
            }
        }
        self.return_value(value, false);
        Ok(())
    }

    fn state_value(&mut self, state: &StateDecl, target: &StateTarget) -> Result<Value> {
        let stage = self.literal(&Literal::String(target.name.clone()), None);
        let arguments = target
            .arguments
            .iter()
            .map(|arg| self.expr(arg))
            .collect::<Result<Vec<_>>>()?;
        let transferred = arguments
            .iter()
            .map(|value| {
                format!(
                    "pear_is_copyable({0})?pear_clone(ctx,{0}):{1}",
                    value.code,
                    self.transfer(value)
                )
            })
            .collect::<Vec<_>>();
        let array = self.array(&transferred);
        let payload = self.owned(format!(
            "pear_sequence_owned(ctx,PEAR_TUPLE,{},{array})",
            arguments.len()
        ));
        let names = self.names(&["__stage".into(), "__payload".into()]);
        let values = self.array(&[self.transfer(&stage), self.transfer(&payload)]);
        Ok(self.owned(format!(
            "pear_object_owned(ctx,{},2,{names},{values},NULL)",
            quoted(&format!("{}.{}", self.definition.module, state.name))
        )))
    }

    fn event(&mut self, state: &StateDecl, event: &str) -> Result<()> {
        let original = self.locals["self"].value.clone();
        let guarded = state
            .transitions
            .iter()
            .any(|transition| transition.event == event && transition.guard.is_some());
        for transition in state
            .transitions
            .iter()
            .filter(|transition| transition.event == event)
        {
            let stage = self.literal(&Literal::String(transition.source.name.clone()), None);
            self.line(format!(
                "if(pear_equal(pear_field(ctx,{},\"__stage\"),{})){{",
                original.code, stage.code
            ));
            let locals = self.locals.clone();
            for (index, name) in transition.source.bindings.iter().enumerate() {
                let key = self.owned(format!("pear_nat({index})"));
                self.locals.insert(
                    name.clone(),
                    Local {
                        value: Self::borrow(format!(
                            "(PearValue*)pear_index(ctx,pear_field(ctx,{},\"__payload\"),{})",
                            original.code, key.code
                        )),
                        mutable_parameter: false,
                    },
                );
            }
            if let Some(guard) = &transition.guard {
                let condition = self.expr(guard)?;
                self.line(format!("if(!pear_as_bool(ctx,{})){{", condition.code));
                let refusal = self.owned(format!("pear_result(0,{})", self.transfer(&original)));
                self.return_value(refusal, false);
                self.line("}");
            }
            let payload = self.owned(format!(
                "pear_field_take(ctx,{},\"__payload\")",
                original.code
            ));
            for (index, name) in transition.source.bindings.iter().enumerate() {
                let key = self.owned(format!("pear_nat({index})"));
                let value = self.owned(format!(
                    "pear_index_take(ctx,{},{})",
                    payload.code, key.code
                ));
                self.locals.insert(
                    name.clone(),
                    Local {
                        value,
                        mutable_parameter: false,
                    },
                );
            }
            let target = self.state_value(state, &transition.target)?;
            let target = if guarded {
                self.owned(format!("pear_result(1,{})", self.transfer(&target)))
            } else {
                target
            };
            self.return_value(target, false);
            self.locals = locals;
            self.line("}");
        }
        self.line("pear_fail(ctx,\"invalid typestate transition\");goto pear_exit;");
        Ok(())
    }

    fn lambda(
        &mut self,
        expression: &Expr,
        parameters: &[Parameter],
        body: &Block,
        return_type: &Option<TypeExpr>,
    ) -> Result<Value> {
        let mut bound: BTreeSet<_> = parameters
            .iter()
            .map(|parameter| parameter.name.clone())
            .collect();
        let mut free = BTreeSet::new();
        free_block(body, &mut bound, &mut free);
        if free
            .iter()
            .any(|name| self.definition.fields.contains(name))
        {
            free.insert("self".into());
        }
        let captures: Vec<_> = self
            .locals
            .iter()
            .filter(|(name, _)| free.contains(*name))
            .map(|(name, local)| (name.clone(), local.clone()))
            .collect();
        let name = format!(
            "{}.__lambda_{}_{}",
            self.definition.name, expression.span.start.offset, expression.span.end.offset
        );
        let mut declaration_parameters: Vec<_> = captures
            .iter()
            .map(|(name, _)| parameter(name, Ownership::Ref))
            .collect();
        declaration_parameters.extend_from_slice(parameters);
        let function = FunctionDecl {
            name: name.clone(),
            parameters: declaration_parameters.clone(),
            body: Some(body.clone()),
            return_type: return_type.clone(),
            uses: vec![],
            fails: vec![],
            exported: false,
            type_parameters: vec![],
            span: expression.span.clone(),
        };
        self.catalog.insert(
            &self.definition.module,
            name.clone(),
            self.definition.fields.clone(),
            Body::Function(function),
            declaration_parameters,
        );
        let captures = captures
            .iter()
            .map(|(_, local)| local.value.code.clone())
            .collect::<Vec<_>>();
        let array = self.array(&captures);
        Ok(self.owned(format!(
            "pear_function_borrowed(ctx,{},{},{array})",
            quoted(&name),
            captures.len()
        )))
    }
}
