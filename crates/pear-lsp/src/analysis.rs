//! Checker-backed facts for editor features: expression types, resolved
//! symbols, member tables, and declaration sites across loaded modules.

use crate::{COMMENT, Declaration, class_signature, declaration_signature, lexical_spans};
use pear_core::{
    SourceFile,
    ast::{
        Block, Expr, ExprKind, FunctionDecl, Literal, NodeId, Pattern, Program, Stmt, StmtKind,
        ViewDecl,
    },
    contracts::{CheckedProgram, ModuleUnit},
    types::{FunctionType, Type},
};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Identifier substituted after a dot so an incomplete member access parses.
pub(crate) const PROBE: &str = "__pear_lsp_probe__";

#[derive(Clone, Debug)]
pub(crate) struct ArgumentNode {
    pub label: Option<String>,
    pub start: usize,
    pub end: usize,
    pub literal: bool,
    pub view_block: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum NodeKind {
    Name(String),
    Member {
        name: String,
        value: NodeId,
    },
    Call {
        callee: NodeId,
        arguments: Vec<ArgumentNode>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub id: NodeId,
    pub start: usize,
    pub end: usize,
    pub kind: NodeKind,
}

impl Node {
    /// Byte range of the identifier this node names, if any.
    pub fn name_range(&self) -> Option<(usize, usize)> {
        match &self.kind {
            NodeKind::Name(name) => Some((self.start, self.start + name.len())),
            NodeKind::Member { name, .. } => Some((self.end.saturating_sub(name.len()), self.end)),
            NodeKind::Call { .. } => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct BindingNode {
    pub pattern: Pattern,
    pub value: NodeId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Site {
    pub path: String,
    pub start: usize,
    pub end: usize,
}

impl Site {
    fn new(path: &str, start: usize, name: &str) -> Self {
        Self {
            path: path.into(),
            start,
            end: start + name.len(),
        }
    }
}

type ViewParameters = BTreeMap<String, BTreeMap<String, (Site, Type)>>;

#[derive(Clone, Debug, Default)]
pub(crate) struct Analysis {
    pub types: BTreeMap<NodeId, Type>,
    pub symbols: BTreeMap<NodeId, String>,
    pub functions: BTreeMap<String, FunctionType>,
    pub view_signatures: BTreeMap<String, String>,
    pub struct_signatures: BTreeMap<String, String>,
    /// Source offsets, including named argument labels, mapped to their declarations.
    pub view_sites: BTreeMap<usize, Site>,
    pub view_types: BTreeMap<usize, Type>,
    pub view_blocks: Vec<(std::ops::Range<usize>, bool)>,
    pub fields: BTreeMap<String, BTreeMap<String, Type>>,
    pub nodes: Vec<Node>,
    pub bindings: Vec<BindingNode>,
    /// Inferred `uses` and `fails` text by the entry offset where it belongs.
    pub inferred_clauses: Vec<(usize, String)>,
    pub sites: BTreeMap<String, Site>,
    /// Source text by path for every loaded module, including the entry.
    pub sources: BTreeMap<String, String>,
    index: HashMap<NodeId, usize>,
}

impl Analysis {
    pub fn source_signature(&self, name: &str) -> Option<&String> {
        self.struct_signatures
            .get(name)
            .or_else(|| self.view_signatures.get(name))
    }

    pub fn new(checked: &CheckedProgram, original: &Program) -> Self {
        let mut analysis = Self {
            types: checked.types.clone(),
            symbols: checked.symbols.clone(),
            functions: checked.functions.clone(),
            fields: checked.fields.clone(),
            ..Self::default()
        };
        let entry_path = checked.entry.source.path.clone();
        let mut collector = Collector {
            path: &entry_path,
            nodes: &mut analysis.nodes,
            bindings: &mut analysis.bindings,
            view_blocks: &mut analysis.view_blocks,
        };
        let entry = if original.has_views || checked.entry.program.statements.iter().any(|s|
            matches!(&s.kind, StmtKind::Import(i) if i.alias.as_deref() == Some("$widgets$"))) {
            original
        } else { &checked.entry.program };
        collector.statements(&entry.statements);
        analysis.index = analysis
            .nodes
            .iter()
            .enumerate()
            .map(|(index, node)| (node.id, index))
            .collect();
        let mut parameters = ViewParameters::new();
        for (module, unit) in std::iter::once(("__main__".to_owned(), &checked.entry)).chain(
            checked
                .modules
                .iter()
                .map(|(name, unit)| (name.clone(), unit)),
        ) {
            let module = unit.program.module.clone().unwrap_or(module);
            if unit.source.path == entry_path {
                analysis.inferred_clauses = inferred_clauses(&module, unit, checked);
            }
            analysis
                .sources
                .insert(unit.source.path.clone(), unit.source.text.clone());
            collect_sites(&module, unit, &checked.symbols, &mut analysis);
            if !checked.modules.contains_key("std.ui") {
                continue;
            }
            for s in &unit.program.statements {
                if let StmtKind::TypePrototype { target, .. } = &s.kind
                    && module == "std.prelude"
                    && original.has_views
                {
                    analysis.sites.insert(
                        target.name.clone(),
                        Site::new(&unit.source.path, target.span.start.offset, &target.name),
                    );
                }
                let StmtKind::Function(f) = &s.kind else {
                    continue;
                };
                let canonical = format!("{module}.{}", f.name);
                if module == "std.ui" && (!f.exported || pear_checker::hidden_ui_operation(&f.name))
                {
                    analysis.functions.remove(&canonical);
                    analysis.sites.remove(&canonical);
                    continue;
                }
                let keyword = if module == "std.ui" && pear_checker::is_widget_function(f) {
                    "view"
                } else if let Some(keyword) = pear_checker::lowered_view_keyword(f) {
                    keyword
                } else {
                    continue;
                };
                let detail =
                    declaration_signature(f, &unit.source, keyword, 2).replace("$widgets$.", "");
                analysis.view_signatures.insert(canonical.clone(), detail);
                let Some(signature) = analysis.functions.get_mut(&canonical) else {
                    continue;
                };
                signature.parameters.drain(..2);
                if module != "std.ui" {
                    let sites = view_parameters(
                        &unit.source,
                        f,
                        signature,
                        (unit.source.path == entry_path).then_some(&mut analysis.view_types),
                    );
                    parameters.insert(canonical, sites);
                }
            }
        }
        if !checked.modules.contains_key("std.ui") {
            return analysis;
        }
        for name in ["View", "Action", "Painter", "Signal"] {
            let ty = format!("std.ui.{name}");
            analysis.functions.remove(&ty);
            if let Some(fields) = analysis.fields.get_mut(&ty) {
                for field in fields.keys() {
                    analysis.sites.remove(&format!("{ty}.{field}"));
                }
                fields.clear();
            }
        }
        analysis.symbols.retain(|id, symbol| {
            if symbol == "std.ui.begin_canvas" {
                *symbol = "std.ui.Canvas".into();
            } else if matches!(
                symbol.as_str(),
                "std.ui.View" | "std.ui.Action" | "std.ui.Painter" | "std.ui.Signal"
            ) {
                analysis.types.remove(id);
            } else if symbol
                .strip_prefix("std.ui.")
                .is_some_and(pear_checker::hidden_ui_operation)
            {
                analysis.types.remove(id);
                return false;
            }
            true
        });
        if original.has_views {
            analysis.resolve_view_calls(&checked.entry.source, &parameters);
        }
        analysis
    }

    fn resolve_view_calls(&mut self, source: &SourceFile, parameters: &ViewParameters) {
        for node in &self.nodes {
            let NodeKind::Call { callee, arguments } = &node.kind else {
                continue;
            };
            let Some(&index) = self.index.get(callee) else {
                continue;
            };
            let callee = &self.nodes[index];
            let Some((start, end)) = callee.name_range() else {
                continue;
            };
            // Only the three UI roots discard their callee when lowering a view block.
            if let Some(name @ ("run" | "draw" | "test")) = source.text.get(start..end)
                && !self.symbols.contains_key(&callee.id)
                && arguments.last().is_some_and(|arg| arg.view_block)
            {
                self.symbols.insert(callee.id, format!("std.ui.{name}"));
            }
            let Some(symbol) = self
                .symbols
                .get(&callee.id)
                .filter(|s| self.view_signatures.contains_key(*s))
            else {
                continue;
            };
            if let Some(site) = self.sites.get(symbol) {
                self.view_sites.insert(start, site.clone());
            }
            let Some(params) = parameters.get(symbol) else {
                continue;
            };
            let mut from = callee.end;
            for arg in arguments {
                if let Some(label) = &arg.label
                    && let Some((site, ty)) = params.get(label)
                    && let Some(prefix) = source.text.get(from..arg.start)
                    && let Some((offset, _, _)) = lexical_spans(prefix)
                        .into_iter()
                        .find(|&(start, end, _)| &prefix[start..end] == label)
                {
                    self.view_sites.insert(from + offset, site.clone());
                    self.view_types.insert(from + offset, ty.clone());
                }
                from = arg.end;
            }
        }
    }

    pub(super) fn resolve_view_locals(
        &mut self,
        source: &SourceFile,
        declarations: &[Declaration],
    ) {
        let views = declarations
            .iter()
            .filter(|d| d.is_view())
            .map(|d| &d.name)
            .collect::<HashSet<_>>();
        let mut locals: HashMap<&str, Vec<&Declaration>> = HashMap::new();
        for decl in declarations {
            if decl.is_view()
                || decl.scope.is_some()
                    && decl.container.as_ref().is_some_and(|n| views.contains(n))
            {
                self.view_sites.insert(
                    decl.offset,
                    Site::new(&source.path, decl.offset, &decl.name),
                );
                if decl.scope.is_some() {
                    locals.entry(&decl.name).or_default().push(decl);
                }
            }
        }
        for node in &self.nodes {
            let NodeKind::Name(name) = &node.kind else {
                continue;
            };
            let Some(candidates) = locals.get(name.as_str()) else {
                continue;
            };
            if let Some(local) = candidates.iter().rev().find(|d| {
                d.offset < node.start
                    && d.scope
                        .as_ref()
                        .is_some_and(|s| (s.start.offset..s.end.offset).contains(&node.start))
            }) {
                self.view_sites
                    .insert(node.start, self.view_sites[&local.offset].clone());
                if let Some(ty) = self.types.get(&node.id) {
                    self.view_types
                        .entry(local.offset)
                        .or_insert_with(|| ty.clone());
                }
            }
        }
    }

    pub(super) fn view_type(&self, path: &str, offset: usize) -> Option<&Type> {
        self.view_types.get(&offset).or_else(|| {
            let site = self
                .view_sites
                .get(&offset)
                .filter(|site| site.path == path)?;
            self.view_types.get(&site.start)
        })
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.index.get(&id).map(|index| &self.nodes[*index])
    }

    pub fn type_of(&self, id: NodeId) -> Option<&Type> {
        self.types.get(&id).filter(|ty| **ty != Type::Unknown)
    }

    /// The innermost name or member node whose identifier covers `cursor`.
    pub fn identifier_at(&self, cursor: usize) -> Option<&Node> {
        self.nodes
            .iter()
            .filter(|node| {
                node.name_range()
                    .is_some_and(|(start, end)| start <= cursor && cursor <= end)
            })
            .min_by_key(|node| node.end - node.start)
    }

    /// The innermost call whose argument list contains `cursor`.
    pub fn call_at(&self, cursor: usize) -> Option<(&Node, &Node)> {
        self.nodes
            .iter()
            .filter_map(|node| match &node.kind {
                NodeKind::Call { callee, .. } => {
                    let callee = self.node(*callee)?;
                    (callee.end < cursor && cursor < node.end).then_some((node, callee))
                }
                _ => None,
            })
            .min_by_key(|(node, _)| node.end - node.start)
    }

    /// The type of the receiver in the first member access named [`PROBE`].
    pub fn probe_receiver(&self) -> Option<(Type, &Node)> {
        self.nodes.iter().find_map(|node| match &node.kind {
            NodeKind::Member { name, value } if name == PROBE => {
                let receiver = self.node(*value)?;
                Some((
                    self.types.get(value).cloned().unwrap_or(Type::Unknown),
                    receiver,
                ))
            }
            _ => None,
        })
    }

    /// Doc comments (`//` lines) directly above a declaration site.
    pub fn documentation(&self, canonical: &str) -> Option<String> {
        let site = self.sites.get(canonical)?;
        let text = self.sources.get(&site.path)?;
        let line_start = text[..site.start.min(text.len())]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let mut lines = vec![];
        for line in text[..line_start].lines().rev() {
            let trimmed = line.trim();
            if let Some(comment) = trimmed
                .strip_prefix("///")
                .or_else(|| trimmed.strip_prefix("//"))
            {
                lines.push(comment.strip_prefix(' ').unwrap_or(comment).to_owned());
            } else if trimmed.starts_with('@') {
                continue;
            } else {
                break;
            }
        }
        lines.reverse();
        let docs = lines.join("\n").trim().to_owned();
        (!docs.is_empty()).then_some(docs)
    }
}

fn view_parameters(
    source: &SourceFile,
    f: &FunctionDecl,
    signature: &FunctionType,
    mut local_types: Option<&mut BTreeMap<usize, Type>>,
) -> BTreeMap<String, (Site, Type)> {
    let mut sites = BTreeMap::new();
    for (param, ty) in f.parameters.iter().skip(2).zip(&signature.parameters) {
        let Some(span) = crate::find_name_range(source, &param.span, &param.name) else {
            continue;
        };
        sites.insert(
            param.name.clone(),
            (
                Site::new(&source.path, span.start.offset, &param.name),
                ty.ty.clone(),
            ),
        );
        let Some(types) = &mut local_types else {
            continue;
        };
        types.insert(span.start.offset, ty.ty.clone());
        if let Some(annotation) = &param.annotation
            && let Type::Named(name, _) = &ty.ty
            && matches!(name.as_str(), "std.ui.View" | "std.ui.Action")
            && let Some(span) =
                crate::find_name_range(source, &annotation.span, &display_type(&ty.ty))
        {
            types.insert(span.start.offset, ty.ty.clone());
        }
    }
    sites
}

/// The checker's member namespace for a value type.
pub(crate) fn member_base(ty: &Type) -> String {
    match ty {
        Type::Named(name, _) => name.clone(),
        Type::State { machine, .. } => machine.clone(),
        _ => ty.to_string(),
    }
}

/// Drops lowercase module qualifiers from canonical names for display.
pub(crate) fn display_name(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut path = String::new();
    let flush = |path: &mut String, output: &mut String| {
        let segments = path.split('.').collect::<Vec<_>>();
        let first_kept = segments
            .iter()
            .position(|segment| !segment.starts_with(|ch: char| ch.is_lowercase() || ch == '_'))
            .unwrap_or(segments.len() - 1);
        output.push_str(&segments[first_kept..].join("."));
        path.clear();
    };
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '.' || ch == '$' {
            path.push(ch);
        } else {
            if !path.is_empty() {
                flush(&mut path, &mut output);
            }
            output.push(ch);
        }
    }
    if !path.is_empty() {
        flush(&mut path, &mut output);
    }
    output
}

pub(crate) fn display_type(ty: &Type) -> String {
    display_name(&ty.to_string())
}

pub(crate) fn is_method(function: &FunctionType) -> bool {
    function
        .parameters
        .first()
        .is_some_and(|parameter| parameter.name == "self")
}

/// Parameters as written at a call site; methods hide their receiver.
pub(crate) fn visible_parameters(function: &FunctionType, method_call: bool) -> Vec<String> {
    function
        .parameters
        .iter()
        .skip(usize::from(method_call && is_method(function)))
        .map(|parameter| {
            if parameter.name.is_empty() {
                return display_type(&parameter.ty);
            }
            format!(
                "{}{}: {}",
                parameter.mode.parameter_prefix(),
                parameter.name,
                display_type(&parameter.ty)
            )
        })
        .collect()
}

/// A readable signature: `fn Nat.to_string() -> String` for methods.
pub(crate) fn display_signature(canonical: &str, function: &FunctionType) -> String {
    signature_label(canonical, function, true)
}

/// A signature label; `hide_self` drops a method receiver, as at `value.method(...)`.
pub(crate) fn signature_label(canonical: &str, function: &FunctionType, hide_self: bool) -> String {
    let method = is_method(function);
    let short = canonical.rsplit('.').next().unwrap_or(canonical);
    if function
        .parameters
        .iter()
        .all(|parameter| parameter.name.is_empty())
        && !function.parameters.is_empty()
    {
        // A callable value has parameter types but no parameter names.
        return format!(
            "{short}: {}",
            display_type(&Type::Function(Box::new(function.clone())))
        );
    }
    let name = if method {
        let receiver = display_type(&function.parameters[0].ty);
        let receiver = receiver.split('[').next().unwrap_or(&receiver).to_owned();
        format!("{receiver}.{short}")
    } else {
        short.to_owned()
    };
    let generics = if function.type_parameters.is_empty() {
        String::new()
    } else {
        format!("[{}]", function.type_parameters.join(", "))
    };
    let mut text = format!(
        "fn {name}{generics}({}) -> {}",
        visible_parameters(function, method && hide_self).join(", "),
        display_type(&function.returns)
    );
    text.push_str(&display_uses(function));
    text.push_str(&display_fails(function));
    text
}

fn display_uses(function: &FunctionType) -> String {
    if function.uses.is_empty() {
        return String::new();
    }
    let effects = function.uses.iter().map(|effect| display_name(effect));
    format!(" uses {}", effects.collect::<Vec<_>>().join(", "))
}

fn display_fails(function: &FunctionType) -> String {
    if function.fails.is_empty() {
        return String::new();
    }
    let errors = function.fails.iter().map(display_type);
    format!(" fails {}", errors.collect::<Vec<_>>().join(", "))
}

struct Collector<'a> {
    path: &'a str,
    nodes: &'a mut Vec<Node>,
    bindings: &'a mut Vec<BindingNode>,
    view_blocks: &'a mut Vec<(std::ops::Range<usize>, bool)>,
}

impl Collector<'_> {
    fn statements(&mut self, statements: &[Stmt]) {
        for statement in statements {
            self.statement(statement);
        }
    }

    fn block(&mut self, block: &Block) {
        self.statements(&block.statements);
    }

    fn function(&mut self, function: &FunctionDecl) {
        for parameter in &function.parameters {
            if let Some(default) = &parameter.default {
                self.expression(default);
            }
        }
        if let Some(body) = &function.body {
            self.block(body);
        }
    }

    fn statement(&mut self, statement: &Stmt) {
        match &statement.kind {
            StmtKind::Expression(value) | StmtKind::ValuePrototype { value, .. } => {
                self.expression(value)
            }
            StmtKind::Binding {
                pattern,
                value,
                annotation,
                ..
            } => {
                if annotation.is_none() && pattern.span.file == self.path {
                    self.bindings.push(BindingNode {
                        pattern: pattern.clone(),
                        value: value.id,
                    });
                }
                self.expression(value);
            }
            StmtKind::Assignment { target, value, .. } => {
                self.expression(target);
                self.expression(value);
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.expression(value);
                }
            }
            StmtKind::If {
                condition,
                then_block,
                else_block,
            } => {
                self.expression(condition);
                self.block(then_block);
                if let Some(block) = else_block {
                    self.block(block);
                }
            }
            StmtKind::Repeat { count: value, body }
            | StmtKind::Widget {
                call: value,
                children: body,
            }
            | StmtKind::While {
                condition: value,
                body,
            }
            | StmtKind::For {
                iterable: value,
                body,
                ..
            }
            | StmtKind::Provide {
                provider: value,
                body,
                ..
            } => {
                self.expression(value);
                self.block(body);
            }
            StmtKind::Scope(body) => self.block(body),
            StmtKind::Function(function) => self.function(function),
            StmtKind::View(view) => {
                let span = &view.function.span;
                self.view_blocks
                    .push((span.start.offset..span.end.offset, true));
                self.function(&view.function)
            }
            StmtKind::ViewFor {
                iterable,
                key,
                body,
                ..
            } => {
                self.expression(iterable);
                if let Some(key) = key {
                    self.expression(key);
                }
                self.block(body);
            }
            StmtKind::Class(class) => {
                for field in &class.fields {
                    if let Some(default) = &field.default {
                        self.expression(default);
                    }
                }
                for method in class
                    .methods
                    .iter()
                    .chain(&class.constructor)
                    .chain(&class.destructor)
                {
                    self.function(method);
                }
            }
            StmtKind::TypePrototype { methods, .. } => {
                for method in methods {
                    self.function(method);
                }
            }
            StmtKind::Effect(effect) => {
                for operation in &effect.operations {
                    self.function(operation);
                }
            }
            StmtKind::Type(alias) => {
                if let Some(predicate) = &alias.target.refinement {
                    self.expression(predicate);
                }
            }
            StmtKind::State(state) => {
                for value in &state.start.arguments {
                    self.expression(value);
                }
                for transition in &state.transitions {
                    if let Some(guard) = &transition.guard {
                        self.expression(guard);
                    }
                    for value in &transition.target.arguments {
                        self.expression(value);
                    }
                }
            }
            StmtKind::Model(model) => {
                for property in &model.properties {
                    self.expression(&property.predicate);
                }
            }
            StmtKind::Break | StmtKind::Continue | StmtKind::Import(_) => {}
        }
    }

    fn push(&mut self, expression: &Expr, kind: NodeKind) {
        if expression.span.file == self.path {
            self.nodes.push(Node {
                id: expression.id,
                start: expression.span.start.offset,
                end: expression.span.end.offset,
                kind,
            });
        }
    }

    fn expression(&mut self, expression: &Expr) {
        match &expression.kind {
            ExprKind::Name(name) => self.push(expression, NodeKind::Name(name.clone())),
            ExprKind::Member { value, name } => {
                self.push(
                    expression,
                    NodeKind::Member {
                        name: name.clone(),
                        value: value.id,
                    },
                );
                self.expression(value);
            }
            ExprKind::Call {
                callee, arguments, ..
            } => {
                self.push(
                    expression,
                    NodeKind::Call {
                        callee: callee.id,
                        arguments: arguments
                            .iter()
                            .map(|argument| ArgumentNode {
                                label: argument.label.clone(),
                                start: argument.value.span.start.offset,
                                end: argument.value.span.end.offset,
                                view_block: matches!(argument.value.kind, ExprKind::ViewBlock(_)),
                                literal: matches!(
                                    argument.value.kind,
                                    ExprKind::Literal(
                                        Literal::Bool(_)
                                            | Literal::Int(_)
                                            | Literal::Nat(_)
                                            | Literal::Float(_)
                                            | Literal::String(_)
                                    )
                                ),
                            })
                            .collect(),
                    },
                );
                self.expression(callee);
                for argument in arguments {
                    self.expression(&argument.value);
                }
            }
            ExprKind::Tuple(items) | ExprKind::List(items) | ExprKind::Set(items) => {
                for item in items {
                    self.expression(item);
                }
            }
            ExprKind::Map(items) => {
                for (key, value) in items {
                    self.expression(key);
                    self.expression(value);
                }
            }
            ExprKind::Unary { operand, .. }
            | ExprKind::Try(operand)
            | ExprKind::Async(operand)
            | ExprKind::Spawn(operand)
            | ExprKind::Await(operand) => self.expression(operand),
            ExprKind::Binary { left, right, .. } => {
                self.expression(left);
                self.expression(right);
            }
            ExprKind::CompareChain { operands, .. } => {
                for operand in operands {
                    self.expression(operand);
                }
            }
            ExprKind::Index { value, index } => {
                self.expression(value);
                self.expression(index);
            }
            ExprKind::With { value, fields } => {
                self.expression(value);
                for (_, value) in fields {
                    self.expression(value);
                }
            }
            ExprKind::Match { value, arms } => {
                self.expression(value);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        self.expression(guard);
                    }
                    self.block(&arm.body);
                }
            }
            ExprKind::If {
                condition,
                then_block,
                else_block,
            } => {
                self.expression(condition);
                self.block(then_block);
                if let Some(block) = else_block {
                    self.block(block);
                }
            }
            ExprKind::Lambda {
                parameters, body, ..
            } => {
                for parameter in parameters {
                    if let Some(default) = &parameter.default {
                        self.expression(default);
                    }
                }
                if !self.view_blocks.is_empty() {
                    self.view_blocks
                        .push((body.span.start.offset..body.span.end.offset, false));
                }
                self.block(body);
            }
            ExprKind::ViewBlock(body) => {
                self.view_blocks
                    .push((body.span.start.offset..body.span.end.offset, true));
                self.block(body);
            }
            ExprKind::Literal(_) => {}
        }
    }
}

fn inferred_clauses(
    module: &str,
    unit: &ModuleUnit,
    checked: &CheckedProgram,
) -> Vec<(usize, String)> {
    let mut clauses = vec![];
    let mut add = |canonical: String, declaration: &FunctionDecl| {
        if let Some(function) = checked.functions.get(&canonical) {
            clauses.extend(inferred_clause(&unit.source.text, declaration, function));
        }
    };
    for statement in &unit.program.statements {
        match &statement.kind {
            StmtKind::Function(function) | StmtKind::View(ViewDecl { function, .. }) => {
                add(format!("{module}.{}", function.name), function)
            }
            StmtKind::Class(class) => {
                if let Some(constructor) = &class.constructor {
                    add(format!("{module}.{}", class.name), constructor);
                }
                for method in &class.methods {
                    add(format!("{module}.{}.{}", class.name, method.name), method);
                }
            }
            StmtKind::TypePrototype { methods, .. } => {
                if let Some(base) = checked.symbols.get(&statement.id) {
                    for method in methods {
                        add(format!("{base}.{}", method.name), method);
                    }
                }
            }
            _ => {}
        }
    }
    clauses
}

fn inferred_clause(
    text: &str,
    declaration: &FunctionDecl,
    function: &FunctionType,
) -> Option<(usize, String)> {
    let body = declaration.body.as_ref()?;
    let mut label = String::new();
    if declaration.uses.is_empty() {
        // Clauses written after `-> fn() -> T` belong to the returned function.
        let returned = declaration.return_type.as_ref();
        if returned.is_some_and(|ty| ty.function.as_ref().is_some_and(|ty| ty.fails.is_none())) {
            return None;
        }
        label.push_str(&display_uses(function));
    }
    if declaration.fails.is_empty() {
        label.push_str(&display_fails(function));
    }
    if label.is_empty() {
        return None;
    }
    let start = declaration.span.start.offset;
    let end = declaration
        .fails
        .first()
        .map_or(body.span.start.offset, |error| error.span.start.offset);
    // Macro-generated declarations have no header text, so they yield no tokens.
    let mut tokens = lexical_spans(text.get(start..end)?);
    tokens.retain(|(_, _, kind)| *kind != COMMENT);
    if !declaration.fails.is_empty() {
        tokens.pop();
    }
    let (_, end, _) = tokens.last()?;
    Some((start + end, label))
}

fn collect_sites(
    module: &str,
    unit: &ModuleUnit,
    symbols: &BTreeMap<NodeId, String>,
    analysis: &mut Analysis,
) {
    let sites = &mut analysis.sites;
    let text = &unit.source.text;
    let mut add = |canonical: String, span: &pear_core::Span, name: &str| {
        if span.file != unit.source.path {
            return;
        }
        let start = span.start.offset.min(text.len());
        let end = span.end.offset.min(text.len()).max(start);
        let Some(slice) = text.get(start..end) else {
            return;
        };
        let offset = find_identifier(slice, name).unwrap_or(0);
        sites.entry(canonical).or_insert(Site {
            path: unit.source.path.clone(),
            start: start + offset,
            end: (start + offset + name.len()).min(text.len()),
        });
    };
    for statement in &unit.program.statements {
        match &statement.kind {
            StmtKind::Function(function) | StmtKind::View(ViewDecl { function, .. }) => {
                add(
                    format!("{module}.{}", function.name),
                    &function.span,
                    &function.name,
                );
            }
            StmtKind::Class(class) => {
                let canonical = format!("{module}.{}", class.name);
                let span = if let Some(constructor) =
                    class.constructor.as_ref().filter(|_| class.is_struct)
                {
                    analysis
                        .struct_signatures
                        .insert(canonical.clone(), class_signature(class, &unit.source));
                    &constructor.span
                } else {
                    &statement.span
                };
                add(canonical, span, &class.name);
                for field in &class.fields {
                    add(
                        format!("{module}.{}.{}", class.name, field.name),
                        &field.span,
                        &field.name,
                    );
                }
                for method in &class.methods {
                    add(
                        format!("{module}.{}.{}", class.name, method.name),
                        &method.span,
                        &method.name,
                    );
                }
                if let Some(constructor) = &class.constructor {
                    for parameter in &constructor.parameters {
                        add(
                            format!("{module}.{}.{}", class.name, parameter.name),
                            &parameter.span,
                            &parameter.name,
                        );
                    }
                }
            }
            StmtKind::TypePrototype { methods, .. } => {
                let Some(base) = symbols.get(&statement.id) else {
                    continue;
                };
                for method in methods {
                    add(
                        format!("{base}.{}", method.name),
                        &method.span,
                        &method.name,
                    );
                }
            }
            StmtKind::Type(alias) => {
                add(
                    format!("{module}.{}", alias.name),
                    &statement.span,
                    &alias.name,
                );
            }
            StmtKind::Effect(effect) => {
                add(
                    format!("{module}.{}", effect.name),
                    &statement.span,
                    &effect.name,
                );
                for operation in &effect.operations {
                    add(
                        format!("{module}.{}.{}", effect.name, operation.name),
                        &operation.span,
                        &operation.name,
                    );
                }
            }
            StmtKind::State(state) => {
                add(
                    format!("{module}.{}", state.name),
                    &statement.span,
                    &state.name,
                );
            }
            _ => {}
        }
    }
}

/// Finds `name` as a whole identifier within `text`.
pub(super) fn find_identifier(text: &str, name: &str) -> Option<usize> {
    let is_ident = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
    text.match_indices(name)
        .map(|(index, _)| index)
        .find(|index| {
            let before = text[..*index].chars().next_back();
            let after = text[index + name.len()..].chars().next();
            !before.is_some_and(is_ident) && !after.is_some_and(is_ident)
        })
}
