mod records;

use super::facts::{Abi, Layout, Storage};
use super::*;
use pear_core::types::Type;
use std::fmt::Write;

#[derive(Clone)]
enum Owner {
    Frame(String),
    Global(String),
    Borrow,
    /// The code allocates a new value, so it may be used only once.
    Fresh,
    /// A local that holds a `PearScalar` instead of a boxed value.
    Scalar,
    Record(Layout),
    Records(Layout, usize),
    /// A nonescaping scalar Result; code is its payload and tag is its Ok flag.
    Compact(String),
}

#[derive(Clone)]
struct Value {
    code: String,
    owner: Owner,
}

/// An unboxed operand. Code that is not ready can fail and has to be evaluated
/// where the boxed operand would have been.
#[derive(Clone)]
struct Scalar {
    code: String,
    ready: bool,
}

/// Where a block leaves the value of its last expression.
enum Tail {
    Value { result: String, frame: String },
    Scalar(String),
    Record(String, Layout),
    Discard,
}

enum Called {
    Owned(String),
    Scalar(Scalar),
    Record(String, Layout),
}

/// Only checked private operations with owned returns. Fallible entries
/// must produce a fresh Result, never a view into an argument.
fn direct_primitive(name: &str) -> Option<(&'static str, &'static str)> {
    let name = name.strip_prefix("pear.runtime.")?;
    if let Some((_, operation)) = pear_runtime::ui_primitive(name) {
        return Some(("pear_ui_op", operation));
    }
    Some(match name {
        "json.doc_field" => ("pear_json_lookup", "PEAR_JSON_FIELD"),
        "json.doc_item" => ("pear_json_lookup", "PEAR_JSON_ITEM"),
        "json.doc_root" => ("pear_json_lookup", "PEAR_JSON_ROOT"),
        "json.doc_next" => ("pear_json_lookup", "PEAR_JSON_NEXT"),
        "json.doc_kind" => ("pear_json_lookup", "PEAR_JSON_KIND"),
        "json.doc_emit" => ("pear_json_lookup", "PEAR_JSON_EMIT"),
        "json.doc_number" => ("pear_json_lookup", "PEAR_JSON_NUMBER"),
        "json.doc_bool" => ("pear_json_lookup", "PEAR_JSON_BOOL"),
        "json.doc_string" => ("pear_json_lookup", "PEAR_JSON_STRING"),
        "json.doc_int" => ("pear_json_lookup", "PEAR_JSON_INT"),
        "json.doc_float" => ("pear_json_lookup", "PEAR_JSON_FLOAT"),
        "builder.create" => ("pear_builder_op", "PEAR_BUILDER_CREATE"),
        "builder.append" => ("pear_builder_op", "PEAR_BUILDER_APPEND"),
        "builder.append_bytes" => ("pear_builder_op", "PEAR_BUILDER_APPEND_BYTES"),
        "builder.to_text" => ("pear_builder_op", "PEAR_BUILDER_TO_TEXT"),
        "builder.to_bytes" => ("pear_builder_op", "PEAR_BUILDER_TO_BYTES"),
        "builder.drain_bytes" => ("pear_builder_op", "PEAR_BUILDER_DRAIN_BYTES"),
        "data.get" => ("pear_data_op", "PEAR_DATA_GET"),
        "data.put" => ("pear_data_op", "PEAR_DATA_PUT"),
        "data.contains" => ("pear_data_op", "PEAR_DATA_CONTAINS"),
        "data.append" => ("pear_data_op", "PEAR_DATA_APPEND"),
        "data.remove" => ("pear_data_op", "PEAR_DATA_REMOVE"),
        "data.text" => ("pear_data_op", "PEAR_DATA_TEXT"),
        "data.slice_bytes" => ("pear_data_op", "PEAR_DATA_SLICE_BYTES"),
        "data.packed_ints_get" => ("pear_data_op", "PEAR_DATA_PACKED_INT"),
        "data.packed_nats_get" => ("pear_data_op", "PEAR_DATA_PACKED_NAT"),
        _ => return None,
    })
}

/// These operations still use ordinary dispatch, but construct both Result
/// arms from owned payloads. In particular, tree access copies the selected
/// member once inside the runtime, not a second time in the wrapper.
fn fresh_result(name: &str) -> bool {
    direct_primitive(name).is_some()
        || matches!(
            name,
            "pear.runtime.json.parse"
                | "pear.runtime.json.stringify"
                | "pear.runtime.json.from_float"
                | "pear.runtime.json.field"
                | "pear.runtime.json.item"
                | "pear.runtime.json.as_bool"
                | "pear.runtime.json.as_int"
                | "pear.runtime.json.as_float"
                | "pear.runtime.json.as_string"
                | "pear.runtime.json.as_list"
                | "pear.runtime.json.as_map"
                | "pear.runtime.convert.int_to_nat"
                | "pear.runtime.convert.nat_to_int"
                | "pear.runtime.convert.parse_int"
                | "pear.runtime.convert.parse_nat"
                | "pear.runtime.string.split"
                | "pear.runtime.string.repeated"
        )
}

enum Step<'p> {
    None,
    Scalar(&'p Pattern, String),
    Record(&'p Pattern, String, Layout),
    Value(&'p Pattern, String, Owner),
    Entry(&'p Pattern, String, String),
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
    abi: Abi,
    boxed: BTreeSet<String>,
    compact_names: BTreeSet<String>,
    list_escapes: BTreeSet<String>,
    lazy: bool,
    direct: BTreeSet<String>,
}

const OPERATORS: [(&str, &str, Option<&str>); 13] = [
    ("+", "PEAR_ADD", Some("pear_scalar_add")),
    ("-", "PEAR_SUBTRACT", Some("pear_scalar_subtract")),
    ("*", "PEAR_MULTIPLY", Some("pear_scalar_multiply")),
    ("/", "PEAR_DIVIDE", Some("pear_scalar_divide")),
    ("%", "PEAR_REMAINDER", Some("pear_scalar_remainder")),
    ("**", "PEAR_POWER", None),
    ("==", "PEAR_EQUAL", Some("pear_scalar_equal")),
    ("!=", "PEAR_NOT_EQUAL", Some("pear_scalar_not_equal")),
    ("<", "PEAR_LESS", Some("pear_scalar_less")),
    ("<=", "PEAR_LESS_EQUAL", Some("pear_scalar_less_equal")),
    (">", "PEAR_GREATER", Some("pear_scalar_greater")),
    (
        ">=",
        "PEAR_GREATER_EQUAL",
        Some("pear_scalar_greater_equal"),
    ),
    ("in", "PEAR_IN", None),
];

fn operator(name: &str) -> Result<(&'static str, Option<&'static str>)> {
    OPERATORS
        .iter()
        .find(|(operator, ..)| *operator == name)
        .map(|(_, code, scalar)| (*code, *scalar))
        .ok_or_else(|| error(format!("unknown checked operator {name}")))
}

fn compares(operator: &str) -> bool {
    ["==", "!=", "<", "<=", ">", ">=", "in"].contains(&operator)
}

fn compact_patterns(arms: &[MatchArm]) -> bool {
    arms.iter().all(|arm| match &arm.pattern.kind {
        PatternKind::Wildcard => true,
        PatternKind::Variant { name, arguments } => {
            matches!(name.as_str(), "Ok" | "Err")
                && arguments.len() == 1
                && matches!(
                    arguments[0].kind,
                    PatternKind::Name(_) | PatternKind::Wildcard
                )
        }
        _ => false,
    })
}

fn compact_result_names(body: &Block) -> BTreeSet<String> {
    use super::analysis::{Node, walk_block};
    let mut uses = BTreeMap::<String, usize>::new();
    let mut matches = BTreeSet::new();
    let mut captures = BTreeSet::new();
    walk_block(body, false, &mut |node, _| {
        if let Node::Expression(expression) = node {
            match &expression.kind {
                ExprKind::Name(name) => *uses.entry(name.clone()).or_default() += 1,
                ExprKind::Match { value, arms } if compact_patterns(arms) => {
                    if let ExprKind::Name(name) = &value.kind {
                        matches.insert(name.clone());
                    }
                }
                ExprKind::Lambda { .. } => {
                    free_expr(expression, &BTreeSet::new(), &mut captures);
                }
                _ => {}
            }
        }
    });
    matches.retain(|name| uses.get(name) == Some(&1) && !captures.contains(name));
    matches
}

fn identifier(code: &str) -> bool {
    code.bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

fn is_place(expression: &Expr) -> bool {
    matches!(
        expression.kind,
        ExprKind::Name(_) | ExprKind::Member { .. } | ExprKind::Index { .. }
    )
}

fn mode(catalog: &Catalog<'_>, definition: &Definition, index: usize) -> Ownership {
    catalog
        .checked
        .functions
        .get(&definition.name)
        .and_then(|signature| signature.parameters.get(index))
        .map_or(definition.parameters[index].mode, |parameter| {
            parameter.mode
        })
}

fn parameter_types(abi: &Abi) -> String {
    let mut types = String::from("PearContext*");
    for storage in &abi.parameters {
        write!(types, ",{}", storage.c_type()).unwrap();
    }
    types
}

/// Drops the lines that create and free a frame that never tracks a value.
fn remove_unused_frames(declarations: &mut String, code: &mut String, scopes: &[Scope]) {
    let mut unused = BTreeSet::new();
    for scope in scopes {
        let frame = &scope.frame;
        if !code.contains(&format!("_track({frame},")) && !code.contains(&format!("_take({frame},"))
        {
            unused.insert(format!("{frame}=pear_frame_new(ctx);"));
            unused.insert(format!(
                "if({frame}){{pear_frame_free({frame});{frame}=NULL;}}"
            ));
            unused.insert(format!("PearFrame *{frame}=NULL;"));
        }
    }
    for text in [declarations, code] {
        *text = text
            .split_inclusive('\n')
            .filter(|line| !unused.contains(line.trim_end()))
            .collect();
    }
}

fn free_expr(expression: &Expr, bound: &BTreeSet<String>, free: &mut BTreeSet<String>) {
    match &expression.kind {
        ExprKind::Name(name) => {
            if !bound.contains(name) {
                free.insert(name.clone());
            }
        }
        ExprKind::Literal(_) | ExprKind::ViewBlock(_) => {}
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

pub(super) fn emit(
    catalog: &mut Catalog<'_>,
    definition: &Definition,
    lazy: bool,
) -> Result<Function> {
    let failing = catalog
        .checked
        .functions
        .get(&definition.name)
        .is_some_and(|signature| !signature.fails.is_empty());
    let abi = catalog.abi(definition);
    let body = match &definition.body {
        Body::Function(FunctionDecl {
            body: Some(body), ..
        })
        | Body::Script(body, _)
        | Body::Constructor(ClassDecl {
            constructor: Some(FunctionDecl {
                body: Some(body), ..
            }),
            ..
        }) => Some(body),
        _ => None,
    };
    let boxed = body
        .map(|body| catalog.boxed_names(body))
        .unwrap_or_default();
    let compact_names = match &definition.body {
        Body::Function(FunctionDecl {
            body: Some(body), ..
        }) => compact_result_names(body),
        _ => BTreeSet::new(),
    };
    let list_escapes = body
        .filter(|_| catalog.layouts.values().any(|layout| layout.is_struct))
        .map(|body| records::list_escapes(catalog, body))
        .unwrap_or_default();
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
        abi,
        boxed,
        compact_names,
        list_escapes,
        lazy,
        direct: BTreeSet::new(),
    };
    emitter.enter_scope(None, None);
    for (index, parameter) in definition.parameters.iter().enumerate() {
        let local = format!("arg_{index}");
        let mode = mode(emitter.catalog, definition, index);
        let storage = emitter.abi.parameters[index].clone();
        let missing = "pear_fail(ctx,\"compiled function argument is missing\");goto pear_exit;";
        let value = if let Storage::Record(layout) = storage {
            emitter.line(format!("if({local}.fields[0].tag==PEAR_OMITTED){{"));
            if let Some(default) = &parameter.default {
                let value = emitter.record(default, &layout)?;
                emitter.line(format!("{local}={value};"));
            } else {
                emitter.line(missing);
            }
            emitter.line("}");
            if emitter.boxed.contains(&parameter.name) {
                emitter.owned(layout.boxed(&local))
            } else {
                Value {
                    code: local,
                    owner: Owner::Record(layout),
                }
            }
        } else if storage == Storage::Scalar {
            emitter.line(format!("if({local}.tag==PEAR_OMITTED){{"));
            if let Some(default) = &parameter.default {
                let value = emitter.scalar(default)?;
                emitter.store_scalar(&local, &value);
            } else {
                emitter.line(missing);
            }
            emitter.line("}");
            if emitter.boxed.contains(&parameter.name) {
                emitter.owned(format!("pear_box({local})"))
            } else {
                Value {
                    code: local,
                    owner: Owner::Scalar,
                }
            }
        } else {
            emitter.line(format!("if({local}){{"));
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
                // UI widget defaults are frozen prototypes. Borrow them for the
                // call instead of duplicating the entire style tree per widget.
                let ui_prototype = definition.module == "std.ui"
                    && mode == Ownership::Ref
                    && matches!(&value.owner, Owner::Global(_));
                if !ui_prototype && matches!(value.owner, Owner::Borrow | Owner::Global(_)) {
                    let frame = emitter.frame();
                    emitter.line(format!(
                        "{local}=pear_frame_track({frame},pear_clone(ctx,{}));",
                        value.code
                    ));
                } else {
                    emitter.line(format!("{local}={};", value.code));
                }
            } else {
                emitter.line(missing);
            }
            emitter.line("}");
            Value { code: local, owner }
        };
        emitter.locals.insert(
            parameter.name.clone(),
            Local {
                value,
                mutable_parameter: mode == Ownership::Mut,
            },
        );
    }
    match &definition.body {
        Body::Function(function) => {
            if let Some(block) = &function.body {
                if !emitter.forward_result(block)? {
                    emitter.statements(block, true, false)?;
                }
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
            let condition = emitter.condition(predicate)?;
            let this = emitter.locals["self"].value.code.clone();
            emitter.line(format!("if({condition}){{"));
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
            let value = emitter.owned(value);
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
    if emitter.abi.result == Storage::Boxed {
        emitter.line("if(!out) out=pear_unit();");
    }
    if emitter.failing {
        emitter.line("if(pear_tag(out)!=PEAR_RESULT)out=pear_result(1,out);");
    }
    emitter.line("pear_exit:;");
    for scope in emitter.all_scopes.clone().iter().rev() {
        emitter.cleanup(scope, false);
    }
    emitter.line(match emitter.abi.result {
        Storage::Scalar => "if(*failed)return pear_no_scalar();\nif(out.tag==PEAR_OMITTED)out=pear_scalar_unit();\nreturn out;",
        Storage::Record(_) => "return out;",
        Storage::Boxed => "if(!out)out=pear_unit();\nreturn out;",
    });
    let all_scopes = std::mem::take(&mut emitter.all_scopes);
    remove_unused_frames(&mut emitter.declarations, &mut emitter.code, &all_scopes);
    let symbol = symbol(&definition.name);
    let mut prefix =
        String::from("#include \"pear_scalar.h\"\n#include <string.h>\n#include <stdint.h>\n");
    if emitter.declarations.contains("PearRecord")
        || matches!(emitter.abi.result, Storage::Record(_))
        || emitter
            .abi
            .parameters
            .iter()
            .any(|p| matches!(p, Storage::Record(_)))
    {
        prefix.push_str(records::DECLARATIONS);
    }
    prefix.push_str(&emitter.boundaries.source());
    if let Body::Constructor(class) = &definition.body {
        if class.destructor.is_some() {
            writeln!(prefix,
                "static void {symbol}_destruct(PearContext *ctx,PearValue *self){{PearValue *r=pear_call(ctx,{},1,&self);pear_drop(ctx,r);}}",
                quoted(&format!("{}.destruct", definition.name))).unwrap();
        }
    }
    emitter.direct_declarations(&mut prefix);
    let abi = &emitter.abi;
    let mut parameters = String::from("PearContext *ctx");
    let mut unboxed = String::new();
    let mut invalid = vec![];
    let mut takes = String::new();
    let mut arguments = String::from("ctx");
    for (index, storage) in abi.parameters.iter().enumerate() {
        write!(parameters, ",{}arg_{index}", storage.c_type()).unwrap();
        if let Storage::Record(layout) = storage {
            writeln!(unboxed, "{}arg_{index}={{0}};\nif(argc>{index}&&argv[{index}]){{{}}}else arg_{index}.fields[0].tag=PEAR_OMITTED;",
                storage.c_type(), layout.unbox(&format!("arg_{index}"), &format!("argv[{index}]"))).unwrap();
            invalid.push("pear_context_failed(ctx)".into());
            write!(arguments, ",arg_{index}").unwrap();
        } else if storage == &Storage::Scalar {
            writeln!(
                unboxed,
                "PearScalar arg_{index}=argc>{index}&&argv[{index}]?pear_unbox(ctx,argv[{index}]):pear_omitted();"
            )
            .unwrap();
            invalid.push(format!("arg_{index}.tag==PEAR_NO_SCALAR"));
            write!(arguments, ",arg_{index}").unwrap();
        } else {
            write!(arguments, ",argc>{index}?argv[{index}]:NULL").unwrap();
        }
        if mode(emitter.catalog, definition, index) == Ownership::Take {
            write!(takes, "if(argc>{index})pear_drop(ctx,argv[{index}]);").unwrap();
        }
    }
    let mut wrapper = format!(
        "PearValue *{symbol}(PearContext *ctx,size_t argc,PearValue *const *argv){{\n\
         (void)argv;\n\
         if(argc>{}){{pear_fail(ctx,\"compiled function arity mismatch\");return pear_unit();}}\n{unboxed}",
        definition.parameters.len()
    );
    if !invalid.is_empty() {
        writeln!(
            wrapper,
            "if({}){{{takes}return pear_unit();}}",
            invalid.join("||")
        )
        .unwrap();
    }
    wrapper.push_str(&match &abi.result {
        Storage::Scalar => format!(
            "PearScalar out={symbol}_d({arguments});\nreturn out.tag<0?pear_unit():pear_box(out);\n}}\n"
        ),
        Storage::Record(layout) => format!(
            "{}out={symbol}_d({arguments});\nreturn pear_context_failed(ctx)?pear_unit():{};\n}}\n",
            abi.result.c_type(), layout.boxed("out")
        ),
        Storage::Boxed => format!("return {symbol}_d({arguments});\n}}\n"),
    });
    let source = format!(
        "{prefix}{}{symbol}_d({parameters}){{\n\
         {};\nconst char *const failed=pear_context_error(ctx);\n{}\
         {}\n}}\n{wrapper}",
        abi.result.c_type(),
        match &abi.result {
            Storage::Scalar => "PearScalar out=pear_omitted()".into(),
            Storage::Record(_) => format!("{}out={{0}}", abi.result.c_type()),
            Storage::Boxed => "PearValue *out=NULL".into(),
        },
        emitter.declarations,
        emitter.code
    );
    let modes = definition
        .parameters
        .iter()
        .enumerate()
        .map(
            |(index, _)| match mode(emitter.catalog, definition, index) {
                Ownership::Ref => 'r',
                Ownership::Mut => 'm',
                Ownership::Take => 't',
            },
        )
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
        self.line("if(*failed)goto pear_exit;");
    }

    fn scalar_variable(&mut self) -> String {
        let name = self.fresh("s");
        writeln!(self.declarations, "PearScalar {name};").unwrap();
        name
    }

    fn store_scalar(&mut self, target: &str, value: &Scalar) {
        self.line(format!("{target}={};", value.code));
        if !value.ready {
            self.line(format!("if({target}.tag<0)goto pear_exit;"));
        }
    }

    /// Evaluates scalar code now. Every failure of the code gives an invalid tag.
    fn settle(&mut self, code: String) -> Scalar {
        let name = self.scalar_variable();
        self.store_scalar(&name, &Scalar { code, ready: false });
        Scalar {
            code: name,
            ready: true,
        }
    }

    /// Evaluates code that can fail and still give a valid tag.
    fn settle_checked(&mut self, code: String, ready: bool) -> Scalar {
        let name = self.scalar_variable();
        self.line(format!("{name}={code};"));
        if !ready {
            self.guard();
        }
        Scalar {
            code: name,
            ready: true,
        }
    }

    fn operand(&mut self, value: &Scalar) -> String {
        if value.ready {
            return value.code.clone();
        }
        let name = self.scalar_variable();
        self.line(format!("{name}={};", value.code));
        name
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
    fn callback_result(&mut self, call: String, result: Option<&Type>) -> Called {
        if !matches!(result, Some(Type::Result(..))) {
            return Called::Owned(call);
        }
        let raw = self.variable("callback");
        self.line(format!("{raw}={call};"));
        Called::Owned(format!(
            "{raw} && pear_tag({raw})!=PEAR_RESULT ? pear_result(1,{raw}) : {raw}"
        ))
    }

    fn called(&mut self, called: Called) -> Value {
        match called {
            Called::Owned(code) => self.owned(code),
            Called::Scalar(value) => self.owned(format!("pear_box({})", value.code)),
            Called::Record(code, layout) => self.owned(layout.boxed(&code)),
        }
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
            Owner::Fresh => value.code.clone(),
            Owner::Scalar => format!("pear_box({})", value.code),
            Owner::Record(layout) => layout.boxed(&value.code),
            Owner::Records(..) => unreachable!("direct list cannot escape"),
            Owner::Compact(_) => unreachable!("compact Result cannot escape its match"),
        }
    }

    fn return_scalar(&mut self, value: &Scalar) {
        self.line(format!("out={};", value.code));
        self.line("goto pear_exit;");
    }

    /// Only forward a whole wrapper body, never a named Result or a nested `try`.
    fn forward_result(&mut self, block: &Block) -> Result<bool> {
        let [statement] = block.statements.as_slice() else {
            return Ok(false);
        };
        let StmtKind::Expression(Expr {
            kind: ExprKind::Try(operand),
            ..
        }) = &statement.kind
        else {
            return Ok(false);
        };
        let ExprKind::Call {
            callee, arguments, ..
        } = &operand.kind
        else {
            return Ok(false);
        };
        let Some(name) = self.call_name(callee) else {
            return Ok(false);
        };
        if !fresh_result(&name) || self.catalog.definitions.contains_key(&name) {
            return Ok(false);
        }
        let checked = self.catalog.checked;
        let Some(wrapper) = checked.functions.get(&self.definition.name) else {
            return Ok(false);
        };
        let primitive = &checked.functions[&name];
        if wrapper.returns != primitive.returns
            || wrapper.fails != primitive.fails
            || wrapper.fails.len() != 1
            || !wrapper.uses.is_empty()
            || !primitive.uses.is_empty()
            || wrapper.type_parameters != primitive.type_parameters
            || wrapper.parameters.len() != primitive.parameters.len()
            || !wrapper
                .parameters
                .iter()
                .zip(&primitive.parameters)
                .all(|(w, p)| w.mode == Ownership::Ref && p.mode == Ownership::Ref && w.ty == p.ty)
            || arguments.len() != self.definition.parameters.len()
            || !arguments
                .iter()
                .zip(&self.definition.parameters)
                .all(|(arg, param)| {
                    param.mode == Ownership::Ref
                        && param.default.is_none()
                        && arg.mode == Ownership::Ref
                        && arg.label.is_none()
                        && matches!(&arg.value.kind, ExprKind::Name(n) if n == &param.name)
                })
        {
            return Ok(false);
        }
        // A scalar argument may need a box. Do not allocate it if its frame failed.
        self.guard();
        let ty = checked.types.get(&operand.id).cloned();
        let Called::Owned(call) = self.call(callee, arguments, false, ty)? else {
            return Err(error("expected an owned primitive Result"));
        };
        self.line(format!("out={call};"));
        self.line("if(!out)pear_fail(ctx,\"missing owned value\");");
        self.line("if(*failed){pear_drop(ctx,out);out=NULL;}");
        self.line("goto pear_exit;");
        Ok(true)
    }

    fn return_expression(&mut self, expression: &Expr) -> Result<()> {
        match self.abi.result.clone() {
            Storage::Scalar => {
                let value = self.scalar(expression)?;
                self.return_scalar(&value);
            }
            Storage::Record(layout) => {
                let value = self.record(expression, &layout)?;
                self.line(format!("out={value};goto pear_exit;"));
            }
            Storage::Boxed => {
                let value = self.expr(expression)?;
                self.return_value(value, true);
            }
        }
        Ok(())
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
            self.line(match self.abi.result {
                Storage::Scalar => "if(out.tag!=PEAR_OMITTED||*failed)goto pear_exit;",
                Storage::Record(_) => "if(*failed)goto pear_exit;",
                Storage::Boxed => "if(out||*failed)goto pear_exit;",
            });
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

    fn field(receiver: &str, position: Option<usize>, name: &str) -> Value {
        Self::borrow(match position {
            Some(position) => format!(
                "(PearValue*)pear_field_at(ctx,{receiver},{position},{})",
                quoted(name)
            ),
            None => format!("(PearValue*)pear_field(ctx,{receiver}, {})", quoted(name)),
        })
    }

    fn field_position(&self, receiver: &Expr, name: &str) -> Option<usize> {
        let ty = self
            .catalog
            .base(self.catalog.checked.types.get(&receiver.id)?);
        let Type::Named(class, _) = ty else {
            return None;
        };
        self.catalog
            .definitions
            .get(class)?
            .fields
            .iter()
            .position(|field| field == name)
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
            let value = local.value.clone();
            return Ok(match value.owner {
                Owner::Scalar | Owner::Record(_) => self.owned(self.transfer(&value)),
                Owner::Records(..) => return Err(error("direct list used outside a checked read")),
                _ => value,
            });
        }
        if let Some(field) = canonical.strip_prefix("self.") {
            let this = self
                .locals
                .get("self")
                .ok_or_else(|| error("field has no receiver"))?;
            let position = self.definition.fields.iter().position(|name| name == field);
            return Ok(Self::field(&this.value.code, position, field));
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
        let expression = match literal {
            Literal::String(value) => format!("pear_string({},{})", quoted(value), value.len()),
            _ => format!("pear_box({})", self.scalar_literal(literal, ty)),
        };
        self.owned(expression)
    }

    fn scalar_literal(&self, literal: &Literal, ty: Option<&Type>) -> String {
        let ty = match ty {
            Some(Type::Named(name, _)) => {
                self.catalog.checked.refinements.get(name).map(|r| &r.base)
            }
            ty => ty,
        };
        match literal {
            Literal::Unit | Literal::String(_) => "pear_scalar_unit()".into(),
            Literal::Bool(value) => format!("pear_scalar_bool({})", i32::from(*value)),
            Literal::Int(value) if *value >= 0 && ty == Some(&Type::Nat) => {
                format!("pear_scalar_nat(UINT64_C({value}))")
            }
            Literal::Int(value) if ty == Some(&Type::Float) => {
                format!("pear_scalar_float({value}.0)")
            }
            Literal::Int(i64::MIN) => "pear_scalar_int(INT64_MIN)".into(),
            Literal::Int(value) => format!("pear_scalar_int(INT64_C({value}))"),
            Literal::Nat(value) if ty == Some(&Type::Int) => {
                format!("pear_scalar_int(INT64_C({value}))")
            }
            Literal::Nat(value) if ty == Some(&Type::Float) => {
                format!("pear_scalar_float({value}.0)")
            }
            Literal::Nat(value) => format!("pear_scalar_nat(UINT64_C({value}))"),
            Literal::Float(value) => format!("pear_scalar_float({value:e})"),
        }
    }

    fn raw_local(&self, expression: &Expr) -> Option<String> {
        if !matches!(expression.kind, ExprKind::Name(_)) {
            return None;
        }
        let symbol = self.catalog.checked.symbols.get(&expression.id)?;
        let value = &self.locals.get(symbol)?.value;
        matches!(value.owner, Owner::Scalar).then(|| value.code.clone())
    }

    /// The type of these expressions proves an unboxed result, and `scalar`
    /// evaluates them without a box for the value itself.
    fn computes_scalar(&self, expression: &Expr) -> bool {
        if !self.catalog.scalar_expression(expression) {
            return false;
        }
        match &expression.kind {
            ExprKind::Unary { operator, .. } => ["-", "not", "!"].contains(&operator.as_str()),
            ExprKind::Binary { .. } => true,
            ExprKind::CompareChain { operands, .. } => operands
                .iter()
                .all(|operand| self.catalog.scalar_expression(operand)),
            ExprKind::If {
                then_block,
                else_block,
                ..
            } => {
                self.catalog.scalar_block(then_block)
                    && else_block
                        .as_ref()
                        .is_none_or(|block| self.catalog.scalar_block(block))
            }
            ExprKind::Match { arms, .. } => {
                arms.iter().all(|arm| self.catalog.scalar_block(&arm.body))
            }
            _ => false,
        }
    }

    fn scalar(&mut self, expression: &Expr) -> Result<Scalar> {
        if let Some(code) = self.raw_local(expression) {
            return Ok(Scalar { code, ready: true });
        }
        if let Some(value) = self.record_field(expression)? {
            return Ok(value);
        }
        let computes = self.computes_scalar(expression);
        match &expression.kind {
            ExprKind::Literal(literal) if !matches!(literal, Literal::String(_)) => {
                let ty = self.catalog.checked.types.get(&expression.id);
                return Ok(Scalar {
                    code: self.scalar_literal(literal, ty),
                    ready: true,
                });
            }
            ExprKind::Unary { operator, operand } if computes => {
                let ready = self.scalar(operand)?;
                return Ok(if operator == "-" {
                    self.settle(format!("pear_scalar_negate(ctx,{})", ready.code))
                } else {
                    self.settle_checked(
                        format!("pear_scalar_bool(!pear_truth(ctx,{}))", ready.code),
                        ready.ready,
                    )
                });
            }
            ExprKind::Binary {
                left,
                operator,
                right,
            } if computes => return self.scalar_binary(left, operator, right),
            ExprKind::CompareChain {
                operands,
                operators,
            } if computes => {
                let flag = self.scalar_variable();
                let first = operands.first().ok_or_else(|| error("empty comparison"))?;
                let mut left = self.scalar(first)?;
                self.line(format!("{flag}=pear_scalar_bool(1);"));
                for (operator, right) in operators.iter().zip(&operands[1..]) {
                    self.line(format!("if({flag}.as.natural){{"));
                    let right = self.scalar(right)?;
                    let value = self.scalar_operation(operator, &left, &right)?;
                    self.line(format!("{flag}={};", value.code));
                    left = right;
                }
                for _ in operators {
                    self.line("}");
                }
                return Ok(Scalar {
                    code: flag,
                    ready: true,
                });
            }
            ExprKind::Index { value, index }
                if self.catalog.scalar_expression(index)
                    && self
                        .catalog
                        .checked
                        .types
                        .get(&value.id)
                        .is_some_and(|ty| self.catalog.base(ty) == &Type::Bytes) =>
            {
                let value = self.expr(value)?;
                let index = self.scalar(index)?;
                return Ok(Scalar {
                    code: format!("pear_byte_at(ctx,{},{})", value.code, index.code),
                    ready: false,
                });
            }
            ExprKind::Call {
                callee, arguments, ..
            } => {
                let canonical = self.call_name(callee);
                if canonical.as_deref() == Some("len")
                    && !self.catalog.definitions.contains_key("len")
                    && let [argument] = arguments.as_slice()
                    && argument.mode == Ownership::Ref
                {
                    if let Some((_, _, count)) = self.records(&argument.value)? {
                        return Ok(Scalar {
                            code: format!("pear_scalar_nat({count})"),
                            ready: true,
                        });
                    }
                    let value = self.expr(&argument.value)?;
                    return Ok(self.settle_checked(
                        format!("pear_scalar_nat(pear_length(ctx,{}))", value.code),
                        false,
                    ));
                }
                let ty = self.catalog.checked.types.get(&expression.id).cloned();
                return Ok(match self.call(callee, arguments, false, ty)? {
                    Called::Scalar(value) => value,
                    Called::Owned(code) => self.settle(format!("pear_unbox_owned(ctx,{code})")),
                    Called::Record(..) => return Err(error("expected a scalar call result")),
                });
            }
            ExprKind::Try(operand) => {
                let value = self.tried(operand)?;
                return Ok(self.settle(format!("pear_unbox(ctx,pear_result_value(ctx,{value}))")));
            }
            ExprKind::Await(operand) => {
                let value = self.expr(operand)?;
                return Ok(self.settle(format!(
                    "pear_unbox_owned(ctx,pear_await(ctx,{}))",
                    value.code
                )));
            }
            ExprKind::If {
                condition,
                then_block,
                else_block,
            } if computes => {
                let condition = self.condition(condition)?;
                let result = self.scalar_variable();
                self.line(format!("if({condition}){{"));
                self.run_block(then_block, None, None, &Tail::Scalar(result.clone()))?;
                self.line("}else{");
                if let Some(block) = else_block {
                    self.run_block(block, None, None, &Tail::Scalar(result.clone()))?;
                } else {
                    self.line(format!("{result}=pear_scalar_unit();"));
                }
                self.line("}");
                return Ok(Scalar {
                    code: result,
                    ready: true,
                });
            }
            ExprKind::Match { value, arms } if computes => {
                let result = self.scalar_variable();
                self.match_arms(value, arms, &Tail::Scalar(result.clone()))?;
                return Ok(Scalar {
                    code: result,
                    ready: true,
                });
            }
            _ => {}
        }
        let value = self.expr(expression)?;
        Ok(Scalar {
            code: format!("pear_unbox(ctx,{})", value.code),
            ready: false,
        })
    }

    fn condition(&mut self, expression: &Expr) -> Result<String> {
        Ok(if self.catalog.scalar_expression(expression) {
            let value = self.scalar(expression)?;
            format!("pear_truth(ctx,{})", value.code)
        } else {
            let value = self.expr(expression)?;
            format!("pear_as_bool(ctx,{})", value.code)
        })
    }

    fn scalar_operation(&mut self, name: &str, left: &Scalar, right: &Scalar) -> Result<Scalar> {
        let (code, function) = operator(name)?;
        let left = self.operand(left);
        let right = self.operand(right);
        Ok(self.settle(match function {
            Some(function) => format!("{function}(ctx,{left},{right})"),
            None => format!("pear_operate_scalar(ctx,{code},{left},{right})"),
        }))
    }

    fn scalar_binary(&mut self, left: &Expr, name: &str, right: &Expr) -> Result<Scalar> {
        if ["and", "or", "implies"].contains(&name) {
            let left = self.condition(left)?;
            let result = self.scalar_variable();
            let negate = if name == "or" { "!" } else { "" };
            self.line(format!("if({negate}{left}){{"));
            let right = self.condition(right)?;
            self.line(format!("{result}=pear_scalar_bool({right});"));
            self.line(format!(
                "}}else{{{result}=pear_scalar_bool({});}}",
                i32::from(name != "and")
            ));
            self.guard();
            return Ok(Scalar {
                code: result,
                ready: true,
            });
        }
        if self.catalog.scalar_expression(left) && self.catalog.scalar_expression(right) {
            let left = self.scalar(left)?;
            let right = self.scalar(right)?;
            return self.scalar_operation(name, &left, &right);
        }
        if name == "==" || name == "!=" {
            for (literal, other) in [(right, left), (left, right)] {
                if let ExprKind::Literal(Literal::String(text)) = &literal.kind {
                    let value = self.expr(other)?;
                    let negate = if name == "!=" { "!" } else { "" };
                    return Ok(self.settle_checked(
                        format!(
                            "pear_scalar_bool({negate}pear_is_text({},{},{}))",
                            value.code,
                            quoted(text),
                            text.len()
                        ),
                        identifier(&value.code),
                    ));
                }
            }
        }
        let left = self.expr(left)?;
        let right = self.expr(right)?;
        if compares(name) {
            let (code, _) = operator(name)?;
            Ok(self.settle_checked(
                format!("pear_test(ctx,{code},{},{})", left.code, right.code),
                false,
            ))
        } else {
            let value = self.operate(name, &left, &right)?;
            Ok(self.settle(format!("pear_unbox(ctx,{})", value.code)))
        }
    }

    fn operate(&mut self, name: &str, left: &Value, right: &Value) -> Result<Value> {
        let (code, _) = operator(name)?;
        Ok(self.owned(format!(
            "pear_operate(ctx,{code},{},{})",
            left.code, right.code
        )))
    }

    /// Returns a failed Result to the caller and gives the code of an Ok one.
    fn tried(&mut self, operand: &Expr) -> Result<String> {
        let value = self.expr(operand)?;
        self.line(format!("if(!pear_result_is_ok(ctx,{})){{", value.code));
        self.return_value(value.clone(), false);
        self.line("}");
        Ok(value.code)
    }

    fn expr(&mut self, expression: &Expr) -> Result<Value> {
        if let Some(value) = self.record_field(expression)? {
            return Ok(self.owned(format!("pear_box({})", value.code)));
        }
        if (self.record_index(expression) || matches!(expression.kind, ExprKind::With { .. }))
            && let Some(layout) = self.catalog.record_expression(expression)
        {
            let code = self.record(expression, &layout)?;
            return Ok(self.owned(layout.boxed(&code)));
        }
        if self.computes_scalar(expression) {
            let value = self.scalar(expression)?;
            return Ok(self.owned(format!("pear_box({})", value.code)));
        }
        match &expression.kind {
            ExprKind::ViewBlock(_) => Err(error(
                "internal error: view block reached the backend before lowering",
            )),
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
                if ["and", "or", "implies"].contains(&operator.as_str()) {
                    let value = self.scalar_binary(left, operator, right)?;
                    return Ok(self.owned(format!("pear_box({})", value.code)));
                }
                let left = self.expr(left)?;
                let right = self.expr(right)?;
                self.operate(operator, &left, &right)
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
                    let value = self.operate(operator, &left, &right)?;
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
            } => {
                let ty = self.catalog.checked.types.get(&expression.id).cloned();
                let called = self.call(callee, arguments, false, ty)?;
                Ok(self.called(called))
            }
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
                let position = self.field_position(value, name);
                let value = self.expr(value)?;
                Ok(Self::field(&value.code, position, name))
            }
            ExprKind::Index { value, index } => {
                let value = self.expr(value)?;
                Ok(Self::borrow(if self.catalog.scalar_expression(index) {
                    let index = self.scalar(index)?;
                    format!(
                        "(PearValue*)pear_index_at(ctx,{},{})",
                        value.code, index.code
                    )
                } else {
                    let index = self.expr(index)?;
                    format!("(PearValue*)pear_index(ctx,{}, {})", value.code, index.code)
                }))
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
                let value = self.tried(operand)?;
                // A call returns a fresh owner. Move its buffer through `try`;
                // named results can be read again and still need the copy below.
                if matches!(operand.kind, ExprKind::Call { .. })
                    && matches!(
                        self.catalog.checked.types.get(&expression.id),
                        Some(Type::Bytes | Type::String)
                    )
                {
                    return Ok(self.owned(format!("pear_result_take(ctx,{value})")));
                }
                Ok(self.owned(format!(
                    "pear_is_copyable(pear_result_value(ctx,{value}))?\
                     pear_clone(ctx,pear_result_value(ctx,{value})):pear_result_take(ctx,{value})"
                )))
            }

            ExprKind::Spawn(value) => {
                if let ExprKind::Call {
                    callee, arguments, ..
                } = &value.kind
                {
                    let ty = self.catalog.checked.types.get(&value.id).cloned();
                    let called = self.call(callee, arguments, true, ty)?;
                    Ok(self.called(called))
                } else {
                    Err(error("spawn requires a checked function call"))
                }
            }
            ExprKind::Await(value) => {
                let value = self.expr(value)?;
                let ty = self.catalog.checked.types.get(&expression.id).cloned();
                let called =
                    self.callback_result(format!("pear_await(ctx,{})", value.code), ty.as_ref());
                Ok(self.called(called))
            }
            ExprKind::If {
                condition,
                then_block,
                else_block,
            } => {
                let condition = self.condition(condition)?;
                let result = self.variable("branch");
                self.line(format!("if({condition}){{"));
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
        if self.catalog.scalar_expression(expression) {
            let value = self.scalar(expression)?;
            return Ok(Value {
                code: format!("pear_box({})", value.code),
                owner: Owner::Fresh,
            });
        }
        let mut value = self.expr(expression)?;
        if is_place(expression) {
            value.owner = Owner::Borrow;
        }
        Ok(value)
    }

    fn take(&mut self, expression: &Expr) -> Result<Value> {
        let transferred = match &expression.kind {
            ExprKind::Index { value, index } => {
                let value = self.expr(value)?;
                if self.catalog.scalar_expression(index) {
                    let index = self.scalar(index)?;
                    format!("pear_index_take_at(ctx,{},{})", value.code, index.code)
                } else {
                    let index = self.expr(index)?;
                    format!("pear_index_take(ctx,{},{})", value.code, index.code)
                }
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
    ) -> Result<Called> {
        let canonical = self.call_name(callee);
        if !spawn
            && canonical.as_deref() == Some("len")
            && !self.catalog.definitions.contains_key("len")
            && let [argument] = arguments
            && let Some((_, _, count)) = self.records(&argument.value)?
        {
            return Ok(Called::Scalar(Scalar {
                code: format!("pear_scalar_nat({count})"),
                ready: true,
            }));
        }
        if !spawn
            && let Some((_, op)) = canonical
                .as_deref()
                .and_then(|name| name.strip_prefix("pear.runtime."))
                .and_then(pear_runtime::ui_primitive)
            && arguments.iter().all(|arg| arg.mode != Ownership::Take)
            && arguments
                .iter()
                .any(|arg| self.raw_local(&arg.value).is_some())
        {
            return self.ui_call(op, arguments);
        }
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
            return Ok(Called::Owned(format!(
                "pear_result({},{})",
                i32::from(name == "Ok"),
                self.transfer(&value)
            )));
        }
        let direct = canonical
            .as_ref()
            .filter(|_| !spawn)
            .and_then(|name| self.catalog.definitions.get(name))
            .filter(|definition| !matches!(definition.body, Body::Script(..)))
            .map(|definition| self.catalog.abi(definition));
        let storage = |index: usize| {
            direct
                .as_ref()
                .and_then(|abi| abi.parameters.get(index))
                .unwrap_or(&Storage::Boxed)
        };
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
                values.push(self.argument(value, storage(0))?);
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
            for index in values.len()..parameters.len() {
                values.push(match storage(index) {
                    Storage::Scalar => "pear_omitted()".into(),
                    Storage::Record(_) => format!(
                        "({}){{.fields={{pear_omitted()}}}}",
                        storage(index).c_type()
                    ),
                    Storage::Boxed => "NULL".into(),
                });
            }
        }
        for argument in arguments {
            let position = match (&parameters, &argument.label) {
                (Some(parameters), Some(label)) => parameters
                    .iter()
                    .position(|name| name == label)
                    .ok_or_else(|| {
                        error(format!("checked call has unknown argument label {label}"))
                    })?,
                _ => {
                    positional += 1;
                    positional - 1
                }
            };
            let value = if argument.mode == Ownership::Take {
                let value = self.take(&argument.value)?;
                self.transfer(&value)
            } else {
                self.argument(&argument.value, storage(position))?
            };
            if parameters.is_some() {
                *values
                    .get_mut(position)
                    .ok_or_else(|| error("checked call has too many arguments"))? = value;
            } else {
                values.push(value);
            }
        }
        if let (Some(name), Some(abi)) = (&canonical, &direct) {
            return self.direct_call(name, abi, &values);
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
            } else if let Some((effect, operation)) = self.catalog.effect_operation(&name) {
                let ty =
                    output_type.ok_or_else(|| error("checked effect call has no result type"))?;
                return self
                    .effect_call(&effect, &operation, &values, &array, &ty)
                    .map(Called::Owned);
            } else if let Some((entry, operation)) = direct_primitive(&name) {
                format!("{entry}(ctx,{operation},{},{array})", values.len())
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
        Ok(Called::Owned(call))
    }

    fn argument(&mut self, expression: &Expr, storage: &Storage) -> Result<String> {
        match storage {
            Storage::Scalar => {
                let value = self.scalar(expression)?;
                Ok(if value.ready {
                    value.code
                } else {
                    self.settle(value.code).code
                })
            }
            Storage::Record(layout) => self.record(expression, layout),
            Storage::Boxed => Ok(self.expr(expression)?.code),
        }
    }

    // Preserve the unboxed site and style scalars across the last call into C.
    // Mut arguments must still refer to the original Pear storage.
    fn ui_call(&mut self, op: &str, arguments: &[Argument]) -> Result<Called> {
        let name = self.fresh("ui_args");
        let count = arguments.len();
        writeln!(self.declarations, "PearUiArg {name}[{count}];").unwrap();
        for (i, arg) in arguments.iter().enumerate() {
            let field = if arg.mode == Ownership::Ref && self.catalog.scalar_expression(&arg.value)
            {
                format!(".scalar={}", self.scalar(&arg.value)?.code)
            } else {
                format!(".value={}", self.expr(&arg.value)?.code)
            };
            self.line(format!("{name}[{i}]=(PearUiArg){{{field}}};"));
        }
        Ok(Called::Owned(format!(
            "pear_ui_args(ctx,{op},{count},{name})"
        )))
    }

    /// Calls a compiled function without the name lookup of `pear_call`. The
    /// checks and the ownership of refused arguments are the same.
    fn direct_call(&mut self, name: &str, abi: &Abi, values: &[String]) -> Result<Called> {
        if values.len() != abi.parameters.len() {
            return Err(error(format!(
                "checked call to {name} has a different argument count"
            )));
        }
        let mut arguments = String::from("ctx");
        let mut takes = String::new();
        for (index, value) in values.iter().enumerate() {
            let argument = if identifier(value) || value == "pear_omitted()" {
                value.clone()
            } else {
                let argument = match &abi.parameters[index] {
                    Storage::Scalar => self.scalar_variable(),
                    Storage::Record(layout) => self.record_variable(layout),
                    Storage::Boxed => self.variable("a"),
                };
                self.line(format!("{argument}={value};"));
                argument
            };
            if value != "NULL"
                && mode(self.catalog, &self.catalog.definitions[name], index) == Ownership::Take
            {
                write!(takes, "pear_drop(ctx,{argument});").unwrap();
            }
            write!(arguments, ",{argument}").unwrap();
        }
        let mut target = format!("{}_d", symbol(name));
        let mut ready = String::from("!pear_ready(ctx)");
        if name != self.definition.name {
            self.direct.insert(name.into());
            if self.lazy {
                let entry = self.fresh("entry");
                writeln!(self.declarations, "{target}_t {entry};").unwrap();
                write!(ready, "||!({entry}={target}_entry(ctx))").unwrap();
                target = entry;
            }
        }
        self.line(format!("if({ready}){{{takes}goto pear_exit;}}"));
        let call = format!("{target}({arguments})");
        Ok(match &abi.result {
            Storage::Scalar => Called::Scalar(self.settle(call)),
            Storage::Record(layout) => {
                let result = self.record_variable(layout);
                self.line(format!("{result}={call};"));
                self.guard();
                Called::Record(result, layout.clone())
            }
            Storage::Boxed => Called::Owned(call),
        })
    }

    /// Declares the direct entries that this function calls. The JIT compiles
    /// each one on its first call and keeps the address in an atomic slot.
    fn direct_declarations(&self, source: &mut String) {
        for name in &self.direct {
            let abi = self.catalog.abi(&self.catalog.definitions[name]);
            let (result, parameters) = (abi.result.c_type(), parameter_types(&abi));
            let target = format!("{}_d", symbol(name));
            // Reachability scans look for the registered symbol of each callee.
            writeln!(
                source,
                "PearValue *{}(PearContext*,size_t,PearValue*const*);",
                symbol(name)
            )
            .unwrap();
            if self.lazy {
                writeln!(
                    source,
                    "typedef {result}(*{target}_t)({parameters});\n\
                     static {target}_t {target}_entry(PearContext *ctx){{\n\
                     static _Atomic({target}_t) slot;\n\
                     {target}_t entry=__c11_atomic_load(&slot,__ATOMIC_ACQUIRE);\n\
                     if(!entry){{void *address=pear_resolve_direct(ctx,{});\n\
                     memcpy(&entry,&address,sizeof(entry));\n\
                     if(entry)__c11_atomic_store(&slot,entry,__ATOMIC_RELEASE);}}\n\
                     return entry;}}",
                    quoted(name)
                )
                .unwrap();
            } else {
                writeln!(source, "{result}{target}({parameters});").unwrap();
            }
        }
    }

    fn effect_call(
        &mut self,
        effect: &str,
        operation: &str,
        values: &[String],
        array: &str,
        ty: &Type,
    ) -> Result<String> {
        Ok(if effect == "std.files.Files" {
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
        })
    }

    fn bind_scalar(&mut self, name: &str, value: &Scalar) {
        if self.boxed.contains(name) {
            let value = self.owned(format!("pear_box({})", value.code));
            self.bind_name(name, value);
            return;
        }
        let variable = self.fresh("local");
        writeln!(self.declarations, "PearScalar {variable};").unwrap();
        self.store_scalar(&variable, value);
        self.bind_name(
            name,
            Value {
                code: variable,
                owner: Owner::Scalar,
            },
        );
    }

    fn bind_name(&mut self, name: &str, value: Value) {
        self.locals.insert(
            name.into(),
            Local {
                value,
                mutable_parameter: false,
            },
        );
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
                    self.bind_name(
                        name,
                        Value {
                            code: variable,
                            owner: value.owner,
                        },
                    );
                }
            }
            PatternKind::Tuple(patterns) => {
                for (index, pattern) in patterns.iter().enumerate() {
                    let operation = if matches!(value.owner, Owner::Borrow) {
                        format!(
                            "pear_clone(ctx,pear_index_at(ctx,{},pear_scalar_nat({index})))",
                            value.code
                        )
                    } else {
                        format!(
                            "pear_index_take_at(ctx,{},pear_scalar_nat({index}))",
                            value.code
                        )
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
                    let operation = if matches!(value.owner, Owner::Borrow) {
                        format!(
                            "pear_clone(ctx,pear_index_at(ctx,{},pear_scalar_nat({index})))",
                            value.code
                        )
                    } else {
                        format!(
                            "pear_index_take_at(ctx,{},pear_scalar_nat({index}))",
                            value.code
                        )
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
                if self.catalog.scalar_expression(index) {
                    let index = self.scalar(index)?;
                    self.line(format!(
                        "pear_set_index_at(ctx,{},{},{});",
                        receiver.code,
                        index.code,
                        self.transfer(&value)
                    ));
                } else {
                    let index = self.expr(index)?;
                    self.line(format!(
                        "pear_set_index_owned(ctx,{}, {},{});",
                        receiver.code,
                        index.code,
                        self.transfer(&value)
                    ));
                }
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
        let frame = self.frame();
        let result = self.variable("block");
        self.line(format!("{result}=NULL;"));
        let tail = Tail::Value {
            result: result.clone(),
            frame: frame.clone(),
        };
        self.run_block(block, provider, group, &tail)?;
        Ok(Value {
            code: result,
            owner: Owner::Frame(frame),
        })
    }

    /// Runs a block for its effects. A value without a destructor is ignored in
    /// place; any other value is dropped after the scope of the block has ended.
    fn effect_block(
        &mut self,
        block: &Block,
        provider: Option<String>,
        group: Option<String>,
    ) -> Result<()> {
        if self.catalog.scalar_block(block) {
            return self.run_block(block, provider, group, &Tail::Discard);
        }
        let value = self.block(block, provider, group)?;
        self.discard(value);
        Ok(())
    }

    fn run_block(
        &mut self,
        block: &Block,
        provider: Option<String>,
        group: Option<String>,
        tail: &Tail,
    ) -> Result<()> {
        let locals = self.locals.clone();
        self.enter_scope(provider, group);
        let mut finished = false;
        for (index, statement) in block.statements.iter().enumerate() {
            if index + 1 < block.statements.len() {
                self.statement(statement, false)?;
                continue;
            }
            let StmtKind::Expression(expression) = &statement.kind else {
                self.statement(statement, false)?;
                continue;
            };
            finished = true;
            match tail {
                Tail::Value { result, frame } => {
                    let value = self.struct_copy(expression)?;
                    let transferred = if matches!(value.owner, Owner::Global(_)) {
                        format!("pear_clone(ctx,{})", value.code)
                    } else {
                        self.transfer(&value)
                    };
                    self.line(format!("{result}=pear_frame_track({frame},{transferred});"));
                }
                Tail::Scalar(result) => {
                    let value = self.scalar(expression)?;
                    self.store_scalar(result, &value);
                }
                Tail::Record(result, layout) => {
                    let value = self.record(expression, layout)?;
                    self.line(format!("{result}={value};"));
                }
                Tail::Discard => {
                    let value = self.scalar(expression)?;
                    if !value.ready {
                        self.settle(value.code);
                    }
                }
            }
        }
        match tail {
            Tail::Value { result, frame } => self.line(format!(
                "if(!{result}){result}=pear_frame_track({frame},pear_unit());"
            )),
            Tail::Scalar(result) if !finished => {
                self.line(format!("{result}=pear_scalar_unit();"));
            }
            _ => {}
        }
        let scope = self.scopes.pop().unwrap();
        self.cleanup(&scope, true);
        self.locals = locals;
        Ok(())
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
                    self.return_expression(expression)?;
                    continue;
                }
            }
            self.statement(statement, global)?;
        }
        Ok(())
    }

    fn statement(&mut self, statement: &Stmt, global: bool) -> Result<()> {
        match &statement.kind {
            StmtKind::View(_) | StmtKind::Widget { .. } | StmtKind::ViewFor { .. } => {
                return Err(error(
                    "internal error: view statement reached the backend before lowering",
                ));
            }
            StmtKind::Expression(expression) => {
                if let Some(layout) = self.catalog.record_expression(expression) {
                    self.record(expression, &layout)?;
                } else if is_place(expression) {
                    self.expr(expression)?;
                } else if self.catalog.scalar_expression(expression) {
                    let value = self.scalar(expression)?;
                    if !value.ready {
                        self.settle(value.code);
                    }
                } else {
                    let value = self.expr(expression)?;
                    self.discard(value);
                }
            }
            StmtKind::Binding {
                pattern,
                value,
                mutable,
                ..
            } => {
                let source = value;
                if let PatternKind::Name(name) = &pattern.kind
                    && !global
                    && !mutable
                    && self.compact_names.contains(name)
                    && let Some(value) = self.compact_if(source)?
                {
                    self.bind_name(name, value);
                    return Ok(());
                }
                if let PatternKind::Name(name) = &pattern.kind
                    && !global
                    && self.catalog.scalar_expression(source)
                {
                    let value = self.scalar(source)?;
                    self.bind_scalar(name, &value);
                    return Ok(());
                }
                if let PatternKind::Name(name) = &pattern.kind
                    && !global
                    && !self.boxed.contains(name)
                {
                    if let Some(layout) = self.catalog.record_expression(source)
                        && (layout.is_struct
                            || !is_place(source)
                            || self.raw_record(source).is_some())
                    {
                        let value = self.record(source, &layout)?;
                        self.bind_record(name, &value, layout);
                        return Ok(());
                    }
                    if matches!(source.kind, ExprKind::List(_))
                        && !self.list_escapes.contains(name)
                        && let Some((code, layout, count)) = self.records(source)?
                    {
                        self.bind_name(
                            name,
                            Value {
                                code,
                                owner: Owner::Records(layout, count),
                            },
                        );
                        return Ok(());
                    }
                }
                let mut value = self.struct_copy(source)?;
                let ty = self.catalog.checked.types.get(&source.id);
                if is_place(source) && !ty.is_some_and(|ty| self.catalog.is_struct(ty)) {
                    if ty.is_some_and(|ty| {
                        self.catalog.is_scalar(ty)
                            || matches!(self.catalog.base(ty), Type::Unit | Type::Never)
                    }) {
                        value = self.owned(format!("pear_clone(ctx,{})", value.code));
                    } else {
                        value.owner = Owner::Borrow;
                    }
                }
                self.bind(pattern, value, global)?;
            }
            StmtKind::ValuePrototype { name, value, .. } => {
                let value = self.struct_copy(value)?;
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
                if let Some((raw, layout)) = self.raw_record(target) {
                    let replacement = self.record(value, &layout)?;
                    self.line(format!("{raw}={replacement};"));
                    return Ok(());
                }
                let raw = self.raw_local(target);
                if raw.as_ref().is_some_and(|code| code.starts_with("arg_")) {
                    return Err(error("cannot assign borrowed local"));
                }
                let compound = operator != "=";
                let operator = operator.trim_end_matches('=');
                if raw.is_some()
                    || (compound
                        && self.catalog.scalar_expression(target)
                        && self.catalog.scalar_expression(value))
                {
                    let result = if compound {
                        let left = self.scalar(target)?;
                        let right = self.scalar(value)?;
                        self.scalar_operation(operator, &left, &right)?
                    } else {
                        self.scalar(value)?
                    };
                    if let Some(raw) = raw {
                        self.store_scalar(&raw, &result);
                        return Ok(());
                    }
                    let value = Value {
                        code: format!("pear_box({})", result.code),
                        owner: Owner::Fresh,
                    };
                    return self.assign(target, value);
                }
                let value = if compound {
                    let left = self.expr(target)?;
                    let right = self.expr(value)?;
                    self.operate(operator, &left, &right)?
                } else {
                    self.input(value)?
                };
                self.assign(target, value)?;
            }
            StmtKind::Return(value) => {
                if matches!(self.definition.body, Body::Constructor(_)) {
                    let value = self.locals["self"].value.clone();
                    self.return_value(value, false);
                    return Ok(());
                }
                if let Some(value) = value {
                    self.return_expression(value)?;
                } else if self.abi.result == Storage::Scalar {
                    self.line("out=pear_scalar_unit();goto pear_exit;");
                } else {
                    let value = self.owned("pear_unit()".into());
                    self.return_value(value, true);
                }
            }
            StmtKind::If {
                condition,
                then_block,
                else_block,
            } => {
                let condition = self.condition(condition)?;
                self.line(format!("if({condition}){{"));
                self.effect_block(then_block, None, None)?;
                self.line("}else{");
                if let Some(block) = else_block {
                    self.effect_block(block, None, None)?;
                }
                self.line("}");
            }
            StmtKind::Repeat { count, body } => {
                let count = if self.catalog.scalar_expression(count) {
                    format!("pear_scalar_to_nat(ctx,{})", self.scalar(count)?.code)
                } else {
                    format!("pear_as_nat(ctx,{})", self.expr(count)?.code)
                };
                let limit = self.fresh("limit");
                let index = self.fresh("iteration");
                writeln!(self.declarations, "uint64_t {limit}=0,{index}=0;").unwrap();
                self.line(format!("{limit}={count};{index}=0;"));
                self.guard();
                self.loop_body(
                    body,
                    Step::None,
                    format!("{index}<{limit}"),
                    &format!("++{index};"),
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
                let condition = self.condition(condition)?;
                let test = self.fresh("test");
                writeln!(self.declarations, "int {test}=0;").unwrap();
                self.line(format!("{test}={condition};"));
                let scope = self.scopes.pop().unwrap();
                self.cleanup(&scope, true);
                self.line(format!("if(!{test})goto {done};"));
                self.effect_block(body, None, None)?;
                self.line(format!("goto {next};\n{done}:;"));
                self.loops.pop();
            }
            StmtKind::For {
                pattern,
                iterable,
                body,
            } => {
                self.for_loop(pattern, iterable, body)?;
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
                self.effect_block(body, Some(scope), None)?;
            }
            StmtKind::Scope(body) => {
                let group = self.fresh("group");
                writeln!(self.declarations, "PearTaskGroup *{group}=NULL;").unwrap();
                self.line(format!("{group}=pear_scope_enter(ctx);"));
                self.effect_block(body, None, Some(group))?;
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

    /// The bounds of a loop over a direct `std.data.range` call, in the order
    /// begin, end. The loop counts instead of building the list.
    fn range_arguments<'e>(&self, iterable: &'e Expr) -> Option<[(usize, &'e Expr); 2]> {
        let ExprKind::Call {
            callee, arguments, ..
        } = &iterable.kind
        else {
            return None;
        };
        if self.call_name(callee).as_deref() != Some("std.data.range") || arguments.len() != 2 {
            return None;
        }
        let parameters = &self.catalog.definitions.get("std.data.range")?.parameters;
        let mut bounds = [None, None];
        let mut positional = 0;
        for (order, argument) in arguments.iter().enumerate() {
            let position = match &argument.label {
                Some(label) => parameters.iter().position(|p| &p.name == label)?,
                None => {
                    positional += 1;
                    positional - 1
                }
            };
            if argument.mode != Ownership::Ref || !self.catalog.scalar_expression(&argument.value) {
                return None;
            }
            *bounds.get_mut(position)? = Some((order, &argument.value));
        }
        Some([bounds[0]?, bounds[1]?])
    }

    /// True when nothing outside this function can change a loop's collection
    /// while the body runs: it is a temporary, an owned local, or the program
    /// has no global that a callee could change.
    fn private_iterable(&self, iterable: &Expr) -> bool {
        match self.catalog.iterable_root(iterable) {
            None => true,
            Some(root) => match self.locals.get(&root) {
                Some(local) => {
                    matches!(local.value.owner, Owner::Frame(_)) || !self.catalog.mutable_globals
                }
                None => !self.catalog.mutable_globals && self.catalog.globals.contains(&root),
            },
        }
    }

    fn for_loop(&mut self, pattern: &Pattern, iterable: &Expr, body: &Block) -> Result<()> {
        let index = self.fresh("iteration");
        if let Some(bounds) = self.range_arguments(iterable) {
            let mut codes = [String::new(), String::new()];
            for order in 0..2 {
                for (position, (at, value)) in bounds.iter().enumerate() {
                    if *at == order {
                        codes[position] = self.scalar(value)?.code;
                    }
                }
            }
            let end = self.fresh("end");
            writeln!(self.declarations, "int64_t {index}=0,{end}=0;").unwrap();
            for (name, code) in [&index, &end].into_iter().zip(codes) {
                self.line(format!("{name}=pear_scalar_to_int(ctx,{code});"));
            }
            self.line("if(!pear_ready(ctx))goto pear_exit;");
            return self.loop_body(
                body,
                Step::Scalar(pattern, format!("pear_scalar_int({index})")),
                format!("{index}<{end}"),
                &format!("++{index};"),
            );
        }
        if let Some((items, layout, count)) = self.records(iterable)? {
            writeln!(self.declarations, "size_t {index};").unwrap();
            self.line(format!("{index}=0;"));
            return self.loop_body(
                body,
                Step::Record(pattern, format!("{items}[{index}]"), layout),
                format!("{index}<{count}"),
                &format!("++{index};"),
            );
        }
        let ty = self
            .catalog
            .checked
            .types
            .get(&iterable.id)
            .map(|ty| self.catalog.base(ty).clone());
        let stable =
            self.private_iterable(iterable) && self.catalog.reads_only(iterable, None, body);
        let share = stable
            && self.catalog.reads_only(iterable, Some(pattern), body)
            && !matches!(pattern.kind, PatternKind::Tuple(_));
        let source = self.expr(iterable)?.code;
        writeln!(self.declarations, "size_t {index}=0;").unwrap();
        self.line(format!("{index}=0;"));
        let mut condition = format!("{index}<pear_length(ctx,{source})");
        let mut increment = format!("++{index};");
        let step = match &ty {
            Some(Type::Bytes) => Step::Scalar(pattern, format!("pear_byte(ctx,{source},{index})")),
            Some(Type::String) if stable => {
                condition = format!("{index}<pear_text_size(ctx,{source})");
                increment.clear();
                Step::Value(
                    pattern,
                    format!("pear_character(ctx,{source},&{index})"),
                    Owner::Fresh,
                )
            }
            Some(Type::Named(name, arguments)) if name == "Map" && arguments.len() == 2 => {
                Step::Entry(
                    pattern,
                    format!("pear_item_key(ctx,{source},{index})"),
                    format!("pear_item(ctx,{source},{index})"),
                )
            }
            Some(Type::Named(name, arguments))
                if ["List", "Set"].contains(&name.as_str()) && arguments.len() == 1 =>
            {
                let item = format!("pear_item(ctx,{source},{index})");
                if self.catalog.is_scalar(&arguments[0]) {
                    Step::Scalar(pattern, format!("pear_unbox(ctx,{item})"))
                } else if share && self.catalog.copyable(&arguments[0]) {
                    Step::Value(pattern, format!("pear_share(ctx,{item})"), Owner::Borrow)
                } else {
                    Step::Value(pattern, format!("pear_clone(ctx,{item})"), Owner::Fresh)
                }
            }
            _ => Step::Value(
                pattern,
                format!("pear_clone(ctx,pear_index_at(ctx,{source},pear_scalar_nat({index})))"),
                Owner::Fresh,
            ),
        };
        self.loop_body(body, step, condition, &increment)
    }

    fn step(&mut self, step: Step<'_>) -> Result<()> {
        match step {
            Step::None => Ok(()),
            Step::Scalar(pattern, code) => match &pattern.kind {
                PatternKind::Name(name) => {
                    let ready = code.starts_with("pear_scalar_int(");
                    self.bind_scalar(name, &Scalar { code, ready });
                    Ok(())
                }
                PatternKind::Wildcard => Ok(()),
                _ => Err(error("a scalar loop value cannot be taken apart")),
            },
            Step::Record(pattern, code, layout) => {
                if let PatternKind::Name(name) = &pattern.kind {
                    self.bind_record(name, &code, layout);
                }
                Ok(())
            }
            Step::Value(pattern, code, owner) => {
                let mut value = self.owned(code);
                if matches!(owner, Owner::Borrow) {
                    value.owner = Owner::Borrow;
                }
                self.bind(pattern, value, false)
            }
            Step::Entry(pattern, key, item) => match &pattern.kind {
                PatternKind::Tuple(patterns) if patterns.len() == 2 => {
                    for (pattern, code) in patterns.iter().zip([key, item]) {
                        let value = self.owned(format!("pear_clone(ctx,{code})"));
                        self.bind(pattern, value, false)?;
                    }
                    Ok(())
                }
                _ => {
                    let array = self.array(&[
                        format!("pear_clone(ctx,{key})"),
                        format!("pear_clone(ctx,{item})"),
                    ]);
                    let value =
                        self.owned(format!("pear_sequence_owned(ctx,PEAR_TUPLE,2,{array})"));
                    self.bind(pattern, value, false)
                }
            },
        }
    }

    fn loop_body(
        &mut self,
        body: &Block,
        step: Step<'_>,
        condition: String,
        increment: &str,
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
        self.step(step)?;
        self.statements(body, false, false)?;
        let scope = self.scopes.pop().unwrap();
        self.cleanup(&scope, true);
        self.locals = locals;
        self.line(format!("{next}:;\n{increment}"));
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
            PatternKind::Literal(literal) => Ok(if let Literal::String(text) = literal {
                format!(
                    "pear_is_text({},{},{})",
                    value.code,
                    quoted(text),
                    text.len()
                )
            } else {
                format!(
                    "pear_is_scalar({},{})",
                    value.code,
                    self.scalar_literal(literal, None)
                )
            }),
            PatternKind::Tuple(patterns) => {
                let mut tests = vec![
                    format!("pear_tag({})==PEAR_TUPLE", value.code),
                    format!("pear_length(ctx,{})=={}", value.code, patterns.len()),
                ];
                for (index, pattern) in patterns.iter().enumerate() {
                    let item = Self::borrow(format!(
                        "(PearValue*)pear_index_at(ctx,{},pear_scalar_nat({index}))",
                        value.code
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
        let result = self.variable("match");
        let frame = self.frame();
        let tail = Tail::Value {
            result: result.clone(),
            frame: frame.clone(),
        };
        self.match_arms(expression, arms, &tail)?;
        Ok(Value {
            code: result,
            owner: Owner::Frame(frame),
        })
    }

    fn compact_constructor<'e>(&self, expression: &'e Expr) -> Option<(bool, &'e Expr)> {
        let ExprKind::Call {
            callee, arguments, ..
        } = &expression.kind
        else {
            return None;
        };
        let name = self.call_name(callee)?;
        let [argument] = arguments.as_slice() else {
            return None;
        };
        if !matches!(name.as_str(), "Ok" | "Err")
            || argument.mode != Ownership::Ref
            || !self.catalog.scalar_expression(&argument.value)
        {
            return None;
        }
        Some((name == "Ok", &argument.value))
    }

    fn compact_pure_scalar(&self, expression: &Expr) -> bool {
        if !self.catalog.scalar_expression(expression) {
            return false;
        }
        match &expression.kind {
            ExprKind::Literal(_) | ExprKind::Name(_) => true,
            ExprKind::Unary { operator, operand } => {
                ["-", "not", "!"].contains(&operator.as_str()) && self.compact_pure_scalar(operand)
            }
            ExprKind::Binary { left, right, .. } => {
                self.compact_pure_scalar(left) && self.compact_pure_scalar(right)
            }
            _ => false,
        }
    }

    fn compact_if(&mut self, expression: &Expr) -> Result<Option<Value>> {
        let ExprKind::If {
            condition,
            then_block,
            else_block: Some(other),
        } = &expression.kind
        else {
            return Ok(None);
        };
        let [
            Stmt {
                kind: StmtKind::Expression(yes),
                ..
            },
        ] = then_block.statements.as_slice()
        else {
            return Ok(None);
        };
        let [
            Stmt {
                kind: StmtKind::Expression(no),
                ..
            },
        ] = other.statements.as_slice()
        else {
            return Ok(None);
        };
        let Some((yes_tag, yes)) = self.compact_constructor(yes) else {
            return Ok(None);
        };
        let Some((no_tag, no)) = self.compact_constructor(no) else {
            return Ok(None);
        };
        if yes_tag == no_tag || !self.compact_pure_scalar(yes) || !self.compact_pure_scalar(no) {
            return Ok(None);
        }
        let tag = self.fresh("result_ok");
        writeln!(self.declarations, "int {tag}=0;").unwrap();
        let payload = self.scalar_variable();
        let condition = self.condition(condition)?;
        self.line(format!("if({condition}){{"));
        let value = self.scalar(yes)?;
        self.store_scalar(&payload, &value);
        self.line(format!("{tag}={};", i32::from(yes_tag)));
        self.line("}else{");
        let value = self.scalar(no)?;
        self.store_scalar(&payload, &value);
        self.line(format!("{tag}={};", i32::from(no_tag)));
        self.line("}");
        Ok(Some(Value {
            code: payload,
            owner: Owner::Compact(tag),
        }))
    }

    fn match_arms(&mut self, expression: &Expr, arms: &[MatchArm], tail: &Tail) -> Result<()> {
        let compact = self.compact_result(expression, arms)?;
        let unboxed = self.catalog.scalar_expression(expression)
            && arms.iter().all(|arm| {
                matches!(
                    arm.pattern.kind,
                    PatternKind::Name(_)
                        | PatternKind::Wildcard
                        | PatternKind::Literal(
                            Literal::Unit
                                | Literal::Bool(_)
                                | Literal::Int(_)
                                | Literal::Nat(_)
                                | Literal::Float(_)
                        )
                )
            });
        let value = if let Some((tag, payload, _)) = &compact {
            Value {
                code: payload.clone(),
                owner: Owner::Compact(tag.clone()),
            }
        } else if unboxed {
            let value = self.scalar(expression)?;
            let code = if value.ready {
                value.code
            } else {
                self.settle(value.code).code
            };
            Value {
                code,
                owner: Owner::Scalar,
            }
        } else {
            self.expr(expression)?
        };
        let done = self.fresh("match_done");
        for arm in arms {
            if let Some((_, _, Some(ok))) = &compact
                && let PatternKind::Variant { name, .. } = &arm.pattern.kind
                && (name == "Ok") != *ok
            {
                continue;
            }
            let locals = self.locals.clone();
            let condition = match &arm.pattern.kind {
                PatternKind::Variant { name, .. } if compact.is_some() => {
                    format!(
                        "({})=={}",
                        compact.as_ref().unwrap().0,
                        i32::from(name == "Ok")
                    )
                }
                _ if compact.is_some() => "1".into(),
                PatternKind::Literal(literal) if unboxed => format!(
                    "pear_scalar_equal(ctx,{},{}).as.natural",
                    value.code,
                    self.scalar_literal(literal, None)
                ),
                _ if unboxed => "1".into(),
                _ => self.pattern(&arm.pattern, &value)?,
            };
            self.line(format!("if({condition}){{"));
            self.enter_scope(None, None);
            if unboxed && let PatternKind::Name(name) = &arm.pattern.kind {
                self.bind_scalar(
                    name,
                    &Scalar {
                        code: value.code.clone(),
                        ready: true,
                    },
                );
            }
            if compact.is_some()
                && let PatternKind::Variant { arguments, .. } = &arm.pattern.kind
                && let PatternKind::Name(binding) = &arguments[0].kind
            {
                self.bind_scalar(
                    binding,
                    &Scalar {
                        code: value.code.clone(),
                        ready: true,
                    },
                );
            }
            if let Some(guard) = &arm.guard {
                let guard = self.condition(guard)?;
                self.line(format!("if({guard}){{"));
            }
            if !unboxed && compact.is_none() {
                self.match_bind(&arm.pattern, value.clone())?;
            }
            if let Tail::Value { result, frame } = tail {
                let arm_value = self.block(&arm.body, None, None)?;
                self.line(format!(
                    "{result}=pear_frame_track({frame},{});",
                    self.transfer(&arm_value)
                ));
            } else {
                self.run_block(&arm.body, None, None, tail)?;
            }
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
        Ok(())
    }

    /// Scalar constructors and proven nonescaping locals need no Result box.
    fn compact_result(
        &mut self,
        expression: &Expr,
        arms: &[MatchArm],
    ) -> Result<Option<(String, String, Option<bool>)>> {
        if !compact_patterns(arms) {
            return Ok(None);
        }
        let local = if let ExprKind::Name(name) = &expression.kind {
            self.locals
                .get(name)
                .and_then(|local| match &local.value.owner {
                    Owner::Compact(tag) => Some((tag.clone(), local.value.code.clone())),
                    _ => None,
                })
        } else {
            None
        };
        Ok(if let Some((tag, stored)) = local {
            Some((tag, stored, None))
        } else if let Some((ok, argument)) = self.compact_constructor(expression) {
            let payload = self.scalar(argument)?;
            let stored = self.scalar_variable();
            self.store_scalar(&stored, &payload);
            Some((i32::from(ok).to_string(), stored, Some(ok)))
        } else {
            None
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
                    let item = self.owned(format!(
                        "pear_is_copyable({0})?pear_clone(ctx,pear_index_at(ctx,{0},pear_scalar_nat({index}))):\
                         pear_index_take_at(ctx,{0},pear_scalar_nat({index}))",
                        value.code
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
        if matches!(self.abi.result, Storage::Record(_)) {
            for (index, field) in self.definition.fields.iter().enumerate() {
                let value = &self.locals[field].value;
                self.line(format!("out.fields[{index}]={};", value.code));
            }
            return Ok(());
        }
        let mut names = vec![];
        let mut values = vec![];
        for name in &self.definition.fields {
            let value = if let Some(local) = self.locals.get(name) {
                match local.value.owner {
                    Owner::Scalar => Value {
                        code: format!("pear_box({})", local.value.code),
                        owner: Owner::Fresh,
                    },
                    _ => local.value.clone(),
                }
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
            self.line(format!(
                "if(pear_is_text(pear_field(ctx,{},\"__stage\"),{},{})){{",
                original.code,
                quoted(&transition.source.name),
                transition.source.name.len()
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
                let condition = self.condition(guard)?;
                self.line(format!("if(!{condition}){{"));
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
            .map(|(_, local)| match local.value.owner {
                Owner::Scalar | Owner::Record(_) => self.owned(self.transfer(&local.value)).code,
                _ => local.value.code.clone(),
            })
            .collect::<Vec<_>>();
        let array = self.array(&captures);
        Ok(self.owned(format!(
            "pear_function_borrowed(ctx,{},{},{array})",
            quoted(&name),
            captures.len()
        )))
    }
}
