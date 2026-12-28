//! Checker-backed editor features: member completion, hover, signature help,
//! navigation, inlay hints, folding and selection ranges.

use super::{
    COMPLETION_STRUCT, Document, KEYWORDS, Server, analyze_text, identifier_continue,
    lexical_spans, lsp_character_to_byte, path_to_uri, position_to_json,
};
use crate::analysis::{
    Analysis, Node, NodeKind, PROBE, Site, display_name, display_signature, display_type,
    is_method, member_base, signature_label, visible_parameters,
};
use pear_core::{
    Position, SourceFile,
    ast::PatternKind,
    types::{FunctionType, Type},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

const KIND_METHOD: u32 = 2;
const KIND_FUNCTION: u32 = 3;
const KIND_FIELD: u32 = 5;
const KIND_VARIABLE: u32 = 6;
const KIND_CLASS: u32 = 7;
const KIND_MODULE: u32 = 9;

pub(crate) fn cursor_offset(source: &SourceFile, position: Position) -> usize {
    lsp_character_to_byte(
        source,
        position.line.saturating_sub(1),
        position.column.saturating_sub(1),
    )
    .min(source.text.len())
}

/// Names member accesses left without one, so that an unrelated incomplete
/// line does not prevent checking the line being edited.
fn fill_dangling_members(text: &str) -> String {
    let spans = lexical_spans(text);
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    for (index, (start, end, _)) in spans.iter().enumerate() {
        if &text[*start..*end] != "." || text[*end..].starts_with('{') {
            continue;
        }
        // A keyword on a following line starts a new statement, not a member name.
        let named = spans.get(index + 1).is_some_and(|(next, next_end, _)| {
            text[*next..].starts_with(|ch: char| ch.is_alphabetic() || ch == '_' || ch == '$')
                && !(KEYWORDS.contains(&&text[*next..*next_end])
                    && text[*end..*next].contains('\n'))
        });
        if !named {
            output.push_str(&text[copied..*end]);
            output.push_str(PROBE_FILLER);
            copied = *end;
        }
    }
    output.push_str(&text[copied..]);
    output
}

const PROBE_FILLER: &str = "__pear_lsp_hole__";

/// The byte bounds of the identifier touching `cursor`.
pub(super) fn identifier_bounds(text: &str, cursor: usize) -> (usize, usize) {
    let start = text[..cursor]
        .char_indices()
        .rev()
        .take_while(|(_, ch)| identifier_continue(*ch))
        .last()
        .map_or(cursor, |(index, _)| index);
    let end = text[cursor..]
        .char_indices()
        .find(|(_, ch)| !identifier_continue(*ch))
        .map_or(text.len(), |(index, _)| cursor + index);
    (start, end)
}

pub(crate) fn offset_range(source: &SourceFile, start: usize, end: usize) -> Value {
    json!({
        "start": position_to_json(source, source.position(start).unwrap_or_default()),
        "end": position_to_json(source, source.position(end).unwrap_or_default())
    })
}

fn markdown(code: &str, documentation: Option<String>) -> Value {
    let mut value = format!("```pear\n{code}\n```");
    if let Some(documentation) = documentation {
        value.push_str("\n\n---\n\n");
        value.push_str(&documentation);
    }
    json!({"kind": "markdown", "value": value})
}

fn documentation(analysis: &Analysis, canonical: &str) -> Value {
    analysis.documentation(canonical).map_or(
        Value::Null,
        |value| json!({"kind": "markdown", "value": value}),
    )
}

fn node_name(node: &Node) -> &str {
    match &node.kind {
        NodeKind::Name(name) | NodeKind::Member { name, .. } => name,
        NodeKind::Call { .. } => "",
    }
}

/// Members reachable through `value.` for a checked receiver type.
fn value_members(analysis: &Analysis, ty: &Type, items: &mut BTreeMap<String, Value>) {
    let base = member_base(ty);
    if let Some(fields) = analysis.fields.get(&base) {
        for (name, field) in fields {
            items.insert(
                name.clone(),
                json!({
                    "label": name,
                    "kind": KIND_FIELD,
                    "detail": format!("{name}: {}", display_type(field)),
                    "documentation": documentation(analysis, &format!("{base}.{name}")),
                    "sortText": format!("0-{name}")
                }),
            );
        }
    }
    for (canonical, function) in direct_members(analysis, &base) {
        if !is_method(function) {
            continue;
        }
        let name = &canonical[base.len() + 1..];
        items.entry(name.to_owned()).or_insert_with(|| {
            json!({
                "label": name,
                "kind": KIND_METHOD,
                "detail": display_signature(canonical, function),
                "documentation": documentation(analysis, canonical),
                "sortText": format!("1-{name}")
            })
        });
    }
}

/// Members reachable through `Namespace.` for a type, effect or module name.
fn namespace_members(analysis: &Analysis, namespace: &str, items: &mut BTreeMap<String, Value>) {
    for (canonical, function) in direct_members(analysis, namespace) {
        let name = &canonical[namespace.len() + 1..];
        let kind = if analysis.struct_signatures.contains_key(canonical) {
            COMPLETION_STRUCT
        } else if is_method(function) {
            KIND_METHOD
        } else {
            KIND_FUNCTION
        };
        items.insert(
            name.to_owned(),
            json!({
                "label": name,
                "kind": kind,
                "detail": analysis.source_signature(canonical).cloned().unwrap_or_else(|| signature_label(canonical, function, false)),
                "documentation": documentation(analysis, canonical),
                "sortText": format!("1-{name}")
            }),
        );
    }
    let prefix = format!("{namespace}.");
    for canonical in analysis.sites.keys() {
        let Some(name) = canonical.strip_prefix(&prefix) else {
            continue;
        };
        if name.contains('.') || items.contains_key(name) {
            continue;
        }
        let kind =
            if analysis.fields.contains_key(canonical) || name.starts_with(char::is_uppercase) {
                KIND_CLASS
            } else {
                KIND_VARIABLE
            };
        items.insert(
            name.to_owned(),
            json!({
                "label": name,
                "kind": kind,
                "detail": display_name(canonical),
                "documentation": documentation(analysis, canonical),
                "sortText": format!("2-{name}")
            }),
        );
    }
}

fn direct_members<'a>(
    analysis: &'a Analysis,
    base: &str,
) -> impl Iterator<Item = (&'a String, &'a FunctionType)> {
    let prefix = format!("{base}.");
    analysis
        .functions
        .range(prefix.clone()..)
        .take_while(move |(name, _)| name.starts_with(&prefix))
        .filter(move |(name, _)| !name[base.len() + 1..].contains('.'))
}

/// Writes bundled sources that do not exist on disk to a read-only cache so
/// editors can open their definitions.
fn materialize(path: &str, text: &str) -> Option<std::path::PathBuf> {
    let relative = path
        .trim_start_matches(|ch: char| !ch.is_alphanumeric())
        .replace(['<', '>', ':'], "");
    let target = std::env::temp_dir().join("pear-lsp-sources").join(relative);
    if fs::read_to_string(&target).ok().as_deref() != Some(text) {
        fs::create_dir_all(target.parent()?).ok()?;
        fs::write(&target, text).ok()?;
    }
    Some(target)
}

impl Server {
    fn site_location(&self, analysis: &Analysis, site: &Site) -> Option<Value> {
        let text = analysis.sources.get(&site.path)?;
        let uri = if let Some(document) = self
            .documents
            .values()
            .find(|document| document.source.path == site.path)
        {
            document.uri.clone()
        } else if Path::new(&site.path).is_file() {
            path_to_uri(Path::new(&site.path))
        } else {
            path_to_uri(&materialize(&site.path, text)?)
        };
        let source = SourceFile::new(site.path.clone(), text.clone());
        Some(json!({"uri": uri, "range": offset_range(&source, site.start, site.end)}))
    }
}

impl Server {
    /// Completion after `receiver.`: only members of the receiver's checked
    /// type, or of the named module or type namespace.
    pub(crate) fn member_completion(&self, document: &Document, cursor: usize) -> Option<Value> {
        let text = &document.source.text;
        let (start, end) = identifier_bounds(text, cursor);
        if !text[..start].ends_with('.') {
            return None;
        }
        let mut items = BTreeMap::new();
        let qualifier = text[..start - 1]
            .rsplit(|ch: char| !identifier_continue(ch) && ch != '.')
            .next()
            .unwrap_or_default();
        if let Some(members) = document.library_members.get(qualifier) {
            for (name, detail) in members {
                items.insert(
                    name.clone(),
                    json!({"label": name, "detail": detail,
                        "kind": if detail.starts_with("fn ") || detail.starts_with("view ") { KIND_FUNCTION }
                            else if detail.starts_with("struct ") { COMPLETION_STRUCT }
                            else if detail.starts_with("prototype ") { KIND_VARIABLE } else { KIND_CLASS }}),
                );
            }
        } else {
            let probe = format!(
                "{}{PROBE}{}",
                fill_dangling_members(&text[..start - 1]) + ".",
                fill_dangling_members(&text[end..])
            );
            if let Some(analysis) = analyze_text(&document.source.path, probe, &self.roots)
                && let Some((ty, receiver)) = analysis.probe_receiver()
            {
                if ty != Type::Unknown {
                    value_members(&analysis, &ty, &mut items);
                } else if let Some(namespace) = analysis.symbols.get(&receiver.id) {
                    namespace_members(&analysis, namespace, &mut items);
                } else if let NodeKind::Name(name) = &receiver.kind {
                    // Primitive type names such as `Bool` are not value names.
                    namespace_members(&analysis, name, &mut items);
                }
            }
        }
        Some(json!({"isIncomplete": false, "items": items.into_values().collect::<Vec<_>>()}))
    }

    /// Completion of module paths after `import`.
    pub(crate) fn import_completion(&self, document: &Document, cursor: usize) -> Option<Value> {
        let text = &document.source.text;
        let line_start = text[..cursor].rfind('\n').map_or(0, |index| index + 1);
        let line = &text[line_start..cursor];
        let rest = line.trim_start().strip_prefix("import")?;
        if !rest.starts_with(char::is_whitespace)
            || !rest
                .trim()
                .chars()
                .all(|ch| identifier_continue(ch) || ch == '.')
        {
            return None;
        }
        let mut modules = pear_checker::standard_module_names()
            .into_iter()
            .filter(|name| *name != "std.prelude")
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let current = Path::new(&document.source.path).parent();
        for other in self.documents.values() {
            let path = Path::new(&other.source.path);
            if other.uri != document.uri
                && path.parent() == current
                && let Some(stem) = path.file_stem().and_then(|stem| stem.to_str())
            {
                modules.push(stem.to_owned());
            }
        }
        modules.sort();
        modules.dedup();
        // Replace the whole dotted path, since editors stop words at `.`.
        let path_start = cursor - rest.trim_start().len();
        let range = offset_range(&document.source, path_start, cursor);
        Some(json!({
            "isIncomplete": false,
            "items": modules
                .into_iter()
                .map(|name| json!({
                    "label": name,
                    "kind": KIND_MODULE,
                    "detail": "module",
                    "filterText": name,
                    "textEdit": {"range": range, "newText": name}
                }))
                .collect::<Vec<_>>()
        }))
    }

    pub(crate) fn analysis_hover(&self, document: &Document, cursor: usize) -> Option<Value> {
        let analysis = document.analysis.as_ref()?;
        if !document.view_keywords.is_empty() {
            let (start, end) = identifier_bounds(&document.source.text, cursor);
            let name = &document.source.text[start..end];
            let site = analysis.view_sites.get(&start);
            if let Some(ty) = analysis.view_type(&document.source.path, start) {
                let code = if site.is_none() {
                    format!("class {name}")
                } else {
                    format!("{name}: {}", display_type(ty))
                };
                return Some(
                    json!({"contents": markdown(&code, None), "range": offset_range(&document.source, start, end)}),
                );
            }
        }
        if let Some(node) = analysis.identifier_at(cursor) {
            let (start, end) = node.name_range()?;
            let name = node_name(node);
            let symbol = analysis.symbols.get(&node.id);
            let contents = if let Some(symbol) = symbol
                && let Some(function) = analysis.functions.get(symbol)
            {
                markdown(
                    &analysis
                        .source_signature(symbol)
                        .cloned()
                        .unwrap_or_else(|| display_signature(symbol, function)),
                    analysis.documentation(symbol),
                )
            } else if let Some(ty) = analysis.type_of(node.id) {
                let docs = symbol.and_then(|symbol| analysis.documentation(symbol));
                let field = symbol.is_some_and(|symbol| {
                    symbol.rsplit_once('.').is_some_and(|(base, member)| {
                        analysis
                            .fields
                            .get(base)
                            .is_some_and(|fields| fields.contains_key(member))
                    })
                });
                let code = match ty {
                    Type::Function(function) => signature_label(name, function, false),
                    _ if field => format!("(field) {name}: {}", display_type(ty)),
                    _ => format!("{name}: {}", display_type(ty)),
                };
                markdown(&code, docs)
            } else {
                let symbol = symbol?;
                let prefix = format!("{symbol}.");
                let keyword = if analysis.struct_signatures.contains_key(symbol) {
                    "struct"
                } else if analysis.fields.contains_key(symbol) {
                    "class"
                } else if symbol.starts_with(char::is_lowercase)
                    && symbol
                        .rsplit('.')
                        .next()
                        .is_some_and(|last| last.starts_with(char::is_lowercase))
                    && analysis
                        .functions
                        .keys()
                        .any(|key| key.starts_with(&prefix))
                {
                    "module"
                } else {
                    "type"
                };
                markdown(
                    &format!("{keyword} {}", display_name(symbol)),
                    analysis.documentation(symbol),
                )
            };
            return Some(json!({
                "contents": contents,
                "range": offset_range(&document.source, start, end)
            }));
        }
        analysis.bindings.iter().find_map(|binding| {
            let PatternKind::Name(name) = &binding.pattern.kind else {
                return None;
            };
            let span = &binding.pattern.span;
            if !(span.start.offset..=span.end.offset).contains(&cursor) {
                return None;
            }
            let ty = analysis.type_of(binding.value)?;
            Some(json!({
                "contents": markdown(&format!("let {name}: {}", display_type(ty)), None),
                "range": offset_range(&document.source, span.start.offset, span.end.offset)
            }))
        })
    }

    pub(crate) fn analysis_signature_help(
        &self,
        document: &Document,
        cursor: usize,
        active_argument: usize,
    ) -> Option<Value> {
        let text = &document.source.text;
        let rest = fill_dangling_members(&text[cursor..]);
        let repairs = [
            None,
            Some(format!("{}{PROBE}{rest}", &text[..cursor])),
            Some(format!("{}{PROBE}){rest}", &text[..cursor])),
        ];
        for repair in repairs {
            let owned;
            let analysis = match repair {
                None => document.analysis.as_ref(),
                Some(text) => {
                    owned = analyze_text(&document.source.path, text, &self.roots);
                    owned.as_ref()
                }
            };
            let Some(analysis) = analysis else {
                continue;
            };
            let Some((call, callee)) = analysis.call_at(cursor) else {
                continue;
            };
            let symbol = analysis.symbols.get(&callee.id);
            let function = symbol
                .and_then(|symbol| analysis.functions.get(symbol))
                .cloned()
                .or_else(|| match analysis.types.get(&callee.id) {
                    Some(Type::Function(function)) => Some((**function).clone()),
                    _ => None,
                });
            let Some(function) = function else {
                continue;
            };
            let name = symbol.map_or_else(|| node_name(callee).to_owned(), Clone::clone);
            let method_call = is_method(&function)
                && matches!(&callee.kind, NodeKind::Member { value, .. }
                    if analysis.type_of(*value).is_some());
            let label = analysis
                .source_signature(&name)
                .cloned()
                .unwrap_or_else(|| signature_label(&name, &function, method_call));
            let parameters = visible_parameters(&function, method_call);
            let visible = function
                .parameters
                .iter()
                .skip(usize::from(method_call))
                .collect::<Vec<_>>();
            let NodeKind::Call { arguments, .. } = &call.kind else {
                continue;
            };
            let mut active = active_argument.min(parameters.len().saturating_sub(1));
            if let Some(label) = arguments
                .get(active_argument)
                .and_then(|argument| argument.label.as_ref())
                && let Some(index) = visible
                    .iter()
                    .position(|parameter| &parameter.name == label)
            {
                active = index;
            }
            return Some(json!({
                "signatures": [{
                    "label": label,
                    "documentation": symbol
                        .and_then(|symbol| analysis.documentation(symbol))
                        .map_or(Value::Null, |value| json!({"kind": "markdown", "value": value})),
                    "parameters": parameters
                        .into_iter()
                        .map(|label| json!({"label": label}))
                        .collect::<Vec<_>>(),
                    "activeParameter": active
                }],
                "activeSignature": 0,
                "activeParameter": active
            }));
        }
        None
    }

    pub(crate) fn analysis_definition(&self, document: &Document, cursor: usize) -> Option<Value> {
        let analysis = document.analysis.as_ref()?;
        let (start, _) = identifier_bounds(&document.source.text, cursor);
        if let Some(site) = analysis.view_sites.get(&start) {
            return self.site_location(analysis, site);
        }
        if let Some(Type::Named(name, _)) = analysis.view_types.get(&start) {
            return self.site_location(analysis, analysis.sites.get(name)?);
        }
        let node = analysis.identifier_at(cursor)?;
        let symbol = analysis.symbols.get(&node.id)?;
        self.site_location(analysis, analysis.sites.get(symbol)?)
    }

    pub(crate) fn type_definition(&self, params: &Value) -> Value {
        let Some((document, position)) = self.document_and_position(params) else {
            return Value::Null;
        };
        let cursor = cursor_offset(&document.source, position);
        let Some(analysis) = document.analysis.as_ref() else {
            return Value::Null;
        };
        let (start, _) = identifier_bounds(&document.source.text, cursor);
        if let Some(ty) = analysis.view_type(&document.source.path, start) {
            return analysis
                .sites
                .get(&member_base(ty))
                .and_then(|site| self.site_location(analysis, site))
                .unwrap_or(Value::Null);
        }
        if let Some(site) = analysis.view_sites.get(&start)
            && analysis
                .view_signatures
                .keys()
                .any(|k| analysis.sites.get(k) == Some(site))
        {
            return self.site_location(analysis, site).unwrap_or(Value::Null);
        }
        let ty = analysis
            .identifier_at(cursor)
            .and_then(|node| analysis.type_of(node.id))
            .or_else(|| {
                analysis.bindings.iter().find_map(|binding| {
                    let span = &binding.pattern.span;
                    (span.start.offset..=span.end.offset)
                        .contains(&cursor)
                        .then(|| analysis.type_of(binding.value))
                        .flatten()
                })
            });
        let name = match ty {
            Some(Type::Named(name, _)) => name,
            Some(Type::State { machine, .. }) => machine,
            _ => return Value::Null,
        };
        analysis
            .sites
            .get(name)
            .and_then(|site| self.site_location(analysis, site))
            .unwrap_or(Value::Null)
    }

    /// The canonical symbol under the cursor when it names a qualified declaration.
    pub(crate) fn qualified_symbol_at(&self, document: &Document, cursor: usize) -> Option<String> {
        let analysis = document.analysis.as_ref()?;
        if let Some(symbol) = analysis
            .identifier_at(cursor)
            .and_then(|node| analysis.symbols.get(&node.id))
        {
            return symbol.contains('.').then(|| symbol.clone());
        }
        analysis
            .sites
            .iter()
            .find(|(_, site)| {
                site.path == document.source.path && site.start <= cursor && cursor <= site.end
            })
            .map(|(symbol, _)| symbol.clone())
    }

    /// False when an occurrence provably names a different qualified symbol.
    pub(crate) fn occurrence_matches(&self, uri: &str, range: &Value, target: &str) -> bool {
        let Some(document) = self.documents.get(uri) else {
            return true;
        };
        let Some(analysis) = document.analysis.as_ref() else {
            return true;
        };
        let line = range
            .pointer("/start/line")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize;
        let character = range
            .pointer("/start/character")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize;
        let offset = lsp_character_to_byte(&document.source, line, character);
        if let Some(node) = analysis
            .identifier_at(offset)
            .filter(|node| node.name_range().is_some_and(|(start, _)| start == offset))
            && let Some(symbol) = analysis.symbols.get(&node.id)
        {
            return symbol == target || !symbol.contains('.');
        }
        !analysis.sites.iter().any(|(symbol, site)| {
            site.path == document.source.path && site.start == offset && symbol != target
        })
    }

    pub(crate) fn inlay_hints(&self, params: &Value) -> Value {
        let Some(document) = params
            .pointer("/textDocument/uri")
            .and_then(Value::as_str)
            .and_then(|uri| self.documents.get(uri))
        else {
            return json!([]);
        };
        let Some(analysis) = document.analysis.as_ref() else {
            return json!([]);
        };
        let source = &document.source;
        let line_of = |pointer: &str| {
            params
                .pointer(pointer)
                .and_then(Value::as_u64)
                .map(|line| line as usize + 1)
        };
        let (first, last) = (
            line_of("/range/start/line").unwrap_or(1),
            line_of("/range/end/line").unwrap_or(usize::MAX),
        );
        let visible = |offset: usize| {
            source
                .position(offset)
                .is_ok_and(|position| (first..=last).contains(&position.line))
        };
        let mut hints = vec![];
        for binding in &analysis.bindings {
            let PatternKind::Name(_) = &binding.pattern.kind else {
                continue;
            };
            let end = binding.pattern.span.end.offset;
            let Some(ty) = analysis.type_of(binding.value) else {
                continue;
            };
            if !visible(end) || matches!(ty, Type::Function(_)) {
                continue;
            }
            hints.push(json!({
                "position": position_to_json(source, source.position(end).unwrap_or_default()),
                "label": format!(": {}", display_type(ty)),
                "kind": 1
            }));
        }
        for (offset, label) in &analysis.inferred_clauses {
            if visible(*offset) {
                hints.push(json!({
                    "position": position_to_json(
                        source,
                        source.position(*offset).unwrap_or_default()
                    ),
                    "label": label,
                    "kind": 1
                }));
            }
        }
        for node in &analysis.nodes {
            let NodeKind::Call { callee, arguments } = &node.kind else {
                continue;
            };
            let Some(callee_node) = analysis.node(*callee) else {
                continue;
            };
            let function = analysis
                .symbols
                .get(callee)
                .and_then(|symbol| analysis.functions.get(symbol))
                .cloned()
                .or_else(|| match analysis.types.get(callee) {
                    Some(Type::Function(function)) => Some((**function).clone()),
                    _ => None,
                });
            let Some(function) = function else {
                continue;
            };
            let method_call = is_method(&function)
                && matches!(&callee_node.kind, NodeKind::Member { value, .. }
                    if analysis.type_of(*value).is_some());
            let parameters = function
                .parameters
                .iter()
                .skip(usize::from(method_call))
                .collect::<Vec<_>>();
            if parameters.len() < 2 {
                continue;
            }
            for (argument, parameter) in arguments.iter().zip(parameters) {
                if argument.label.is_some() || !argument.literal || !visible(argument.start) {
                    continue;
                }
                hints.push(json!({
                    "position": position_to_json(
                        source,
                        source.position(argument.start).unwrap_or_default()
                    ),
                    "label": format!("{}:", parameter.name),
                    "kind": 2,
                    "paddingRight": true
                }));
            }
        }
        json!(hints)
    }

    pub(crate) fn folding_ranges(&self, params: &Value) -> Value {
        let Some(document) = params
            .pointer("/textDocument/uri")
            .and_then(Value::as_str)
            .and_then(|uri| self.documents.get(uri))
        else {
            return json!([]);
        };
        let source = &document.source;
        let line = |offset: usize| {
            source
                .position(offset)
                .map_or(0, |position| position.line.saturating_sub(1))
        };
        let mut ranges = vec![];
        for (open, close) in bracket_pairs(&source.text) {
            let (start, end) = (line(open), line(close));
            if end > start {
                ranges
                    .push(json!({"startLine": start, "endLine": end.saturating_sub(1).max(start)}));
            }
        }
        let mut run: Option<(usize, usize, &str)> = None;
        let lines = source.text.lines().enumerate().chain([(usize::MAX, "")]);
        for (index, text) in lines {
            let trimmed = text.trim_start();
            let kind = if trimmed.starts_with("//") {
                Some("comment")
            } else if trimmed.starts_with("import ") {
                Some("imports")
            } else {
                None
            };
            match (run, kind) {
                (Some((start, _, current)), Some(kind)) if current == kind => {
                    run = Some((start, index, kind));
                }
                _ => {
                    if let Some((start, end, kind)) = run
                        && end > start
                    {
                        ranges.push(json!({"startLine": start, "endLine": end, "kind": kind}));
                    }
                    run = kind.map(|kind| (index, index, kind));
                }
            }
        }
        json!(ranges)
    }

    pub(crate) fn selection_ranges(&self, params: &Value) -> Value {
        let Some(document) = params
            .pointer("/textDocument/uri")
            .and_then(Value::as_str)
            .and_then(|uri| self.documents.get(uri))
        else {
            return json!([]);
        };
        let source = &document.source;
        let pairs = bracket_pairs(&source.text);
        let positions = params
            .get("positions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        json!(
            positions
                .iter()
                .map(|position| {
                    let line = position.get("line").and_then(Value::as_u64).unwrap_or(0) as usize;
                    let character = position
                        .get("character")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize;
                    let cursor = lsp_character_to_byte(source, line, character);
                    let mut spans = vec![identifier_bounds(&source.text, cursor)];
                    if let Some(analysis) = &document.analysis {
                        spans.extend(
                            analysis
                                .nodes
                                .iter()
                                .filter(|node| node.start <= cursor && cursor <= node.end)
                                .map(|node| (node.start, node.end)),
                        );
                    }
                    for (open, close) in &pairs {
                        if *open < cursor && cursor <= *close {
                            spans.push((open + 1, *close));
                            spans.push((*open, close + 1));
                        }
                    }
                    let line_start = source.text[..cursor].rfind('\n').map_or(0, |i| i + 1);
                    let line_end = source.text[cursor..]
                        .find('\n')
                        .map_or(source.text.len(), |i| cursor + i);
                    let indent = source.text[line_start..line_end].len()
                        - source.text[line_start..line_end].trim_start().len();
                    spans.push((line_start + indent, line_end));
                    spans.push((0, source.text.len()));
                    spans.retain(|(start, end)| start <= &cursor && &cursor <= end);
                    spans.sort_by_key(|(start, end)| (end - start, usize::MAX - start));
                    spans.dedup();
                    let mut nested: Vec<(usize, usize)> = vec![];
                    for span in spans {
                        if nested.last().is_none_or(|last| {
                            span.0 <= last.0 && last.1 <= span.1 && span != *last
                        }) {
                            nested.push(span);
                        }
                    }
                    let mut selection = Value::Null;
                    for (start, end) in nested.into_iter().rev() {
                        selection = if selection.is_null() {
                            json!({"range": offset_range(source, start, end)})
                        } else {
                            json!({"range": offset_range(source, start, end), "parent": selection})
                        };
                    }
                    selection
                })
                .collect::<Vec<_>>()
        )
    }
}

/// Matching `{}`, `()` and `[]` byte offsets outside strings and comments.
fn bracket_pairs(text: &str) -> Vec<(usize, usize)> {
    let mut stack = vec![];
    let mut pairs = vec![];
    for (start, end, _) in lexical_spans(text) {
        match &text[start..end] {
            "{" | "(" | "[" => stack.push((start, &text[start..end])),
            "}" | ")" | "]" => {
                if let Some((open, _)) = stack.pop() {
                    pairs.push((open, start));
                }
            }
            _ => {}
        }
    }
    pairs
}

/// Semantic token overrides keyed by identifier byte range: (token type, modifiers).
pub(crate) fn semantic_overrides(
    analysis: &Analysis,
    path: &str,
) -> BTreeMap<(usize, usize), (usize, usize)> {
    const TYPE: usize = 1;
    const FUNCTION: usize = 2;
    const PROPERTY: usize = 5;
    const DEFAULT_LIBRARY: usize = 1 << 2;
    let mut overrides = BTreeMap::new();
    let library = |symbol: &str| {
        analysis
            .sites
            .get(symbol)
            .is_none_or(|site| site.path != path && !Path::new(&site.path).is_file())
    };
    for node in &analysis.nodes {
        let Some(range) = node.name_range() else {
            continue;
        };
        let Some(symbol) = analysis.symbols.get(&node.id) else {
            continue;
        };
        let modifiers = if library(symbol) && symbol.contains('.') {
            DEFAULT_LIBRARY
        } else {
            0
        };
        let field = symbol.rsplit_once('.').is_some_and(|(base, member)| {
            analysis
                .fields
                .get(base)
                .is_some_and(|fields| fields.contains_key(member))
        });
        let kind = if analysis.struct_signatures.contains_key(symbol) {
            TYPE
        } else if analysis.functions.contains_key(symbol) {
            FUNCTION
        } else if field {
            PROPERTY
        } else if analysis.type_of(node.id).is_none()
            && symbol
                .rsplit('.')
                .next()
                .is_some_and(|last| last.starts_with(char::is_uppercase))
        {
            TYPE
        } else if matches!(analysis.types.get(&node.id), Some(Type::Function(_))) {
            FUNCTION
        } else {
            continue;
        };
        overrides.insert(range, (kind, modifiers));
    }
    overrides
}
