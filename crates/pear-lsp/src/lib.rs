mod analysis;
mod features;

use analysis::Analysis;
use features::{cursor_offset, semantic_overrides};
use pear_core::{
    Diagnostic, Position, SourceFile, Span,
    ast::{self, Block, Pattern, PatternKind, Program, Stmt, StmtKind, TypeExpr},
    contracts::ModuleUnit,
    types::FunctionType,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    io::{self, BufRead, Write},
    path::{Path, PathBuf},
};

const KEYWORDS: &[&str] = &[
    "always",
    "and",
    "as",
    "await",
    "break",
    "class",
    "continue",
    "construct",
    "destruct",
    "effect",
    "else",
    "export",
    "fails",
    "false",
    "fn",
    "for",
    "if",
    "implies",
    "import",
    "in",
    "let",
    "match",
    "model",
    "module",
    "mut",
    "not",
    "on",
    "or",
    "provide",
    "prototype",
    "ref",
    "repeat",
    "return",
    "scope",
    "self",
    "spawn",
    "start",
    "state",
    "take",
    "true",
    "try",
    "type",
    "uses",
    "var",
    "while",
];
const BUILTIN_TYPES: &[&str] = &[
    "Bool", "Bytes", "Float", "Int", "List", "Map", "Nat", "Never", "Option", "Result", "Set",
    "String", "Text", "Tuple", "Unit",
];
const TOKEN_TYPES: &[&str] = &[
    "keyword",
    "type",
    "function",
    "variable",
    "parameter",
    "property",
    "number",
    "string",
    "comment",
    "operator",
];
const TOKEN_MODIFIERS: &[&str] = &["declaration", "readonly", "defaultLibrary"];

#[derive(Clone, Debug)]
struct Declaration {
    name: String,
    detail: String,
    kind: u32,
    uri: String,
    selection: Value,
    container: Option<String>,
    scope: Option<Span>,
}

#[derive(Clone)]
struct Document {
    uri: String,
    source: SourceFile,
    version: Option<i64>,
    declarations: Vec<Declaration>,
    diagnostics: Vec<Diagnostic>,
    function_signatures: BTreeMap<String, String>,
    library_members: BTreeMap<String, BTreeMap<String, String>>,
    analysis: Option<Analysis>,
    view_keywords: BTreeSet<usize>,
}

impl Document {
    fn new(
        uri: String,
        text: String,
        version: Option<i64>,
        check: bool,
        search_paths: &[PathBuf],
    ) -> Self {
        let path = uri_to_path(&uri)
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| uri.clone());
        let source = SourceFile::new(path, text);
        let (program, diagnostics, function_signatures, analysis, view_keywords) =
            match pear_parser::parse_with_view_keywords(&source) {
                Ok((program, keywords)) => {
                    let (diagnostics, function_signatures, analysis) = if check {
                        check_source(&source, &program, search_paths)
                    } else {
                        (vec![], BTreeMap::new(), None)
                    };
                    (
                        Some(program),
                        diagnostics,
                        function_signatures,
                        analysis,
                        keywords,
                    )
                }
                Err(diagnostics) => (None, diagnostics, BTreeMap::new(), None, BTreeSet::new()),
            };
        let declarations = program
            .as_ref()
            .map(|program| collect_declarations(&uri, &source, program))
            .unwrap_or_default();
        let library_members = if check {
            library_members(&source, program.as_ref())
        } else {
            BTreeMap::new()
        };
        Self {
            uri,
            source,
            version,
            declarations,
            diagnostics,
            function_signatures,
            library_members,
            analysis,
            view_keywords,
        }
    }
}

fn library_members(
    source: &SourceFile,
    program: Option<&Program>,
) -> BTreeMap<String, BTreeMap<String, String>> {
    // Recover complete imports while a trailing dot or open call prevents a full parse.
    let recovered;
    let statements = if let Some(program) = program {
        &program.statements
    } else {
        recovered = source
            .text
            .lines()
            .filter(|line| line.trim_start().starts_with("import "))
            .filter_map(|line| pear_parser::parse(&SourceFile::new(&source.path, line)).ok())
            .flat_map(|program| program.statements)
            .collect::<Vec<_>>();
        &recovered
    };
    let mut libraries = BTreeMap::new();
    for statement in statements {
        let StmtKind::Import(import) = &statement.kind else {
            continue;
        };
        if !import.names.is_empty() {
            continue;
        }
        let Some(module) = pear_checker::standard_module(&import.module) else {
            continue;
        };
        let alias = import
            .alias
            .as_deref()
            .unwrap_or_else(|| import.module.rsplit('.').next().unwrap());
        let mut members = BTreeMap::new();
        for item in &module.program.statements {
            match &item.kind {
                StmtKind::Function(f) if f.exported => {
                    if import.module == "std.ui" && pear_checker::hidden_ui_operation(&f.name) {
                        continue;
                    }
                    let detail = if import.module == "std.ui" && pear_checker::is_widget_function(f)
                    {
                        let mut public = f.clone();
                        public.parameters.drain(..2);
                        declaration_signature(&public, &module.source, "view")
                    } else {
                        function_signature(f, &module.source)
                    };
                    members.insert(f.name.clone(), detail);
                }
                StmtKind::View(view) if view.function.exported => {
                    members.insert(
                        view.function.name.clone(),
                        view_signature(view, &module.source),
                    );
                }
                StmtKind::Class(class) if class.exported => {
                    members.insert(class.name.clone(), format!("class {}", class.name));
                }
                StmtKind::Type(ty) if ty.exported => {
                    members.insert(ty.name.clone(), format!("type {}", ty.name));
                }
                StmtKind::Effect(effect) if effect.exported => {
                    members.insert(effect.name.clone(), format!("effect {}", effect.name));
                }
                _ => {}
            }
        }
        libraries.insert(alias.to_owned(), members);
    }
    libraries
}

fn check_source(
    source: &SourceFile,
    program: &Program,
    search_paths: &[PathBuf],
) -> (Vec<Diagnostic>, BTreeMap<String, String>, Option<Analysis>) {
    let mut entry = ModuleUnit {
        source: source.clone(),
        program: program.clone(),
    };
    let mut paths = vec![];
    if let Some(parent) = Path::new(&source.path).parent() {
        paths.push(parent.to_path_buf());
    }
    paths.extend(search_paths.iter().cloned());
    let mut modules = match pear_checker::load_modules(&entry, &paths) {
        Ok(modules) => modules,
        Err(diagnostics) => return (diagnostics, BTreeMap::new(), None),
    };
    if let Err(diagnostics) = pear_checker::expand_macros(&mut entry, &mut modules)
        .and_then(|()| pear_checker::lower_views(&mut entry, &mut modules))
    {
        return (diagnostics, BTreeMap::new(), None);
    }
    let checked = pear_checker::check(entry, modules);
    let analysis = Analysis::new(&checked, program);
    let function_signatures = analysis
        .functions
        .iter()
        .filter(|(name, _)| !name.starts_with("pear.runtime."))
        .map(|(name, signature)| {
            (
                name.clone(),
                analysis
                    .view_signatures
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| format_function_type(name, signature)),
            )
        })
        .collect();
    (checked.diagnostics, function_signatures, Some(analysis))
}

/// Parses and checks `text` as if it were the file at `path`.
fn analyze_text(path: &str, text: String, search_paths: &[PathBuf]) -> Option<Analysis> {
    let source = SourceFile::new(path, text);
    let program = pear_parser::parse(&source).ok()?;
    check_source(&source, &program, search_paths).2
}

pub fn run() -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = stdin.lock();
    let mut output = stdout.lock();
    let mut server = Server::default();
    while let Some(message) = read_message(&mut input)? {
        let responses = server.handle(message);
        for response in responses {
            write_message(&mut output, &response)?;
        }
        if server.exit {
            break;
        }
    }
    Ok(())
}

fn read_message(input: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut content_length = None;
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.trim_end().split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            content_length = Some(value.trim().parse::<usize>().map_err(|error| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid Content-Length: {error}"),
                )
            })?);
        }
    }
    let length = content_length.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "LSP message has no Content-Length header",
        )
    })?;
    if length > 16 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "LSP message exceeds the 16 MiB limit",
        ));
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn write_message(output: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message).map_err(io::Error::other)?;
    write!(output, "Content-Length: {}\r\n\r\n", body.len())?;
    output.write_all(&body)?;
    output.flush()
}

#[derive(Default)]
struct Server {
    documents: HashMap<String, Document>,
    roots: Vec<PathBuf>,
    exit: bool,
}

impl Server {
    fn handle(&mut self, message: Value) -> Vec<Value> {
        let id = message.get("id").cloned();
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let params = message.get("params").cloned().unwrap_or(Value::Null);

        match method {
            "initialize" => {
                self.initialize(&params);
                vec![response(id, initialize_result())]
            }
            "initialized" | "$/cancelRequest" => vec![],
            "shutdown" => vec![response(id, Value::Null)],
            "exit" => {
                self.exit = true;
                vec![]
            }
            "textDocument/didOpen" => self.did_open(&params),
            "textDocument/didChange" => self.did_change(&params),
            "textDocument/didSave" => self.did_save(&params),
            "textDocument/didClose" => self.did_close(&params),
            "workspace/didChangeWatchedFiles" => {
                self.refresh_workspace();
                vec![]
            }
            "textDocument/completion" => vec![response(id, self.completion(&params))],
            "textDocument/hover" => vec![response(id, self.hover(&params))],
            "textDocument/signatureHelp" => vec![response(id, self.signature_help(&params))],
            "textDocument/definition" => vec![response(id, self.definition(&params))],
            "textDocument/references" => vec![response(id, self.references(&params))],
            "textDocument/rename" => vec![response(id, self.rename(&params))],
            "textDocument/documentHighlight" => {
                vec![response(id, self.document_highlights(&params))]
            }
            "textDocument/documentSymbol" => vec![response(id, self.document_symbols(&params))],
            "workspace/symbol" => vec![response(id, self.workspace_symbols(&params))],
            "textDocument/formatting" => vec![response(id, self.formatting(&params))],
            "textDocument/semanticTokens/full" => {
                vec![response(id, self.semantic_tokens(&params))]
            }
            "textDocument/codeAction" => vec![response(id, self.code_actions(&params))],
            "textDocument/typeDefinition" => vec![response(id, self.type_definition(&params))],
            "textDocument/inlayHint" => vec![response(id, self.inlay_hints(&params))],
            "textDocument/foldingRange" => vec![response(id, self.folding_ranges(&params))],
            "textDocument/selectionRange" => vec![response(id, self.selection_ranges(&params))],
            _ if id.is_some() => vec![json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            })],
            _ => vec![],
        }
    }

    fn initialize(&mut self, params: &Value) {
        self.roots = params
            .get("workspaceFolders")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|folder| folder.get("uri").and_then(Value::as_str))
            .filter_map(uri_to_path)
            .collect();
        if self.roots.is_empty()
            && let Some(root) = params
                .get("rootUri")
                .and_then(Value::as_str)
                .and_then(uri_to_path)
        {
            self.roots.push(root);
        }
        self.refresh_workspace();
    }

    fn refresh_workspace(&mut self) {
        let open: HashSet<_> = self
            .documents
            .iter()
            .filter(|(_, document)| document.version.is_some())
            .map(|(uri, _)| uri.clone())
            .collect();
        let mut disk = HashMap::new();
        for root in &self.roots {
            index_directory(root, 0, &mut disk);
        }
        for uri in open {
            disk.remove(&uri);
        }
        self.documents
            .retain(|_, document| document.version.is_some());
        self.documents.extend(disk);
    }

    fn did_open(&mut self, params: &Value) -> Vec<Value> {
        let Some(document) = params.get("textDocument") else {
            return vec![];
        };
        let Some(uri) = document.get("uri").and_then(Value::as_str) else {
            return vec![];
        };
        let text = document
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let version = document.get("version").and_then(Value::as_i64);
        let doc = Document::new(uri.to_owned(), text, version, true, &self.roots);
        let notifications = vec![diagnostics_notification(&doc)];
        self.documents.insert(uri.to_owned(), doc);
        notifications
    }

    fn did_change(&mut self, params: &Value) -> Vec<Value> {
        let Some(document) = params.get("textDocument") else {
            return vec![];
        };
        let Some(uri) = document.get("uri").and_then(Value::as_str) else {
            return vec![];
        };
        let Some(text) = params
            .get("contentChanges")
            .and_then(Value::as_array)
            .and_then(|changes| changes.last())
            .and_then(|change| change.get("text"))
            .and_then(Value::as_str)
        else {
            return vec![];
        };
        let version = document.get("version").and_then(Value::as_i64);
        let doc = Document::new(uri.to_owned(), text.to_owned(), version, true, &self.roots);
        let notifications = vec![diagnostics_notification(&doc)];
        self.documents.insert(uri.to_owned(), doc);
        notifications
    }

    fn did_save(&mut self, params: &Value) -> Vec<Value> {
        let Some(document) = params.get("textDocument") else {
            return vec![];
        };
        let Some(uri) = document.get("uri").and_then(Value::as_str) else {
            return vec![];
        };
        let Some(text) = document
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| uri_to_path(uri).and_then(|path| fs::read_to_string(path).ok()))
        else {
            return vec![];
        };
        let version = self.documents.get(uri).and_then(|doc| doc.version);
        let doc = Document::new(uri.to_owned(), text, version, true, &self.roots);
        let notifications = vec![diagnostics_notification(&doc)];
        self.documents.insert(uri.to_owned(), doc);
        notifications
    }

    fn did_close(&mut self, params: &Value) -> Vec<Value> {
        let Some(uri) = params
            .get("textDocument")
            .and_then(|document| document.get("uri"))
            .and_then(Value::as_str)
        else {
            return vec![];
        };
        self.documents.remove(uri);
        if let Some(path) = uri_to_path(uri)
            && let Ok(text) = fs::read_to_string(&path)
        {
            let doc = Document::new(uri.to_owned(), text, None, false, &self.roots);
            self.documents.insert(uri.to_owned(), doc);
        }
        vec![json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": { "uri": uri, "diagnostics": [] }
        })]
    }

    fn completion(&self, params: &Value) -> Value {
        let Some((document, position)) = self.document_and_position(params) else {
            return json!([]);
        };
        let prefix = word_prefix_at(&document.source, position);
        let cursor = cursor_offset(&document.source, position);
        if let Some(items) = self
            .import_completion(document, cursor)
            .or_else(|| self.member_completion(document, cursor))
        {
            return items;
        }
        let mut items = BTreeMap::<String, Value>::new();
        for keyword in KEYWORDS.iter().chain(["view", "cached"].iter()) {
            if keyword.starts_with(&prefix) {
                items.insert(
                    (*keyword).to_owned(),
                    json!({"label": keyword, "kind": 14, "detail": "Pear keyword"}),
                );
            }
        }
        for ty in BUILTIN_TYPES {
            if ty.starts_with(&prefix) {
                items.insert(
                    (*ty).to_owned(),
                    json!({"label": ty, "kind": 7, "detail": "Pear built-in type"}),
                );
            }
        }
        for declaration in self.all_declarations() {
            if declaration.name.starts_with(&prefix) {
                items.entry(declaration.name.clone()).or_insert_with(|| {
                    json!({
                        "label": declaration.name,
                        "kind": declaration.kind,
                        "detail": declaration.detail,
                        "sortText": format!("1-{}", declaration.name)
                    })
                });
            }
        }
        for (name, signature) in &document.function_signatures {
            let short_name = name.rsplit('.').next().unwrap_or(name);
            if short_name.starts_with(&prefix) {
                items.entry(short_name.to_owned()).or_insert_with(|| {
                    json!({
                        "label": short_name,
                        "kind": 3,
                        "detail": signature,
                        "sortText": format!("2-{short_name}")
                    })
                });
            }
        }
        json!({
            "isIncomplete": false,
            "items": items.into_values().collect::<Vec<_>>()
        })
    }

    fn hover(&self, params: &Value) -> Value {
        let Some((document, position)) = self.document_and_position(params) else {
            return Value::Null;
        };
        if let Some(hover) =
            self.analysis_hover(document, cursor_offset(&document.source, position))
        {
            return hover;
        }
        let word = word_at(&document.source, position);
        if word.is_empty() {
            return Value::Null;
        }
        if let Some(members) = document
            .library_members
            .get(qualifier_at(&document.source, position))
        {
            return members.get(&word).map_or(Value::Null, |detail|
                json!({"contents": {"kind": "markdown", "value": format!("```pear\n{detail}\n```")}}));
        }
        let declaration = self
            .all_declarations()
            .into_iter()
            .find(|declaration| declaration.name == word);
        let signature = document
            .function_signatures
            .iter()
            .find(|(name, _)| name.rsplit('.').next().unwrap_or(name) == word)
            .map(|(_, signature)| signature);
        declaration.map_or_else(
            || {
                signature.map_or(Value::Null, |signature| {
                    json!({"contents": {"kind": "markdown", "value": format!("```pear\n{signature}\n```")}})
                })
            },
            |declaration| {
            json!({
                "contents": { "kind": "markdown", "value": format!("```pear\n{}\n```", declaration.detail) },
                "range": declaration.selection
            })
            },
        )
    }

    fn signature_help(&self, params: &Value) -> Value {
        let Some((document, position)) = self.document_and_position(params) else {
            return Value::Null;
        };
        let Some((callee, active_parameter)) = call_context(&document.source, position) else {
            return Value::Null;
        };
        if let Some(help) = self.analysis_signature_help(
            document,
            cursor_offset(&document.source, position),
            active_parameter,
        ) {
            return help;
        }
        let (qualifier, callee) = callee.rsplit_once('.').unwrap_or(("", &callee));
        let label = if let Some(members) = document.library_members.get(qualifier) {
            members.get(callee).cloned()
        } else {
            let cursor =
                lsp_character_to_byte(&document.source, position.line - 1, position.column - 1);
            let callback = document.declarations.iter().rev().find(|decl| {
                qualifier.is_empty()
                    && decl.name == callee
                    && decl.kind == 6
                    && decl.scope.as_ref().is_none_or(|scope| {
                        (scope.start.offset..scope.end.offset).contains(&cursor)
                    })
                    && (decl.detail.starts_with("fn(") || decl.detail.contains(": fn("))
            });
            callback
                .map(|decl| decl.detail.clone())
                .or_else(|| {
                    self.all_declarations()
                        .into_iter()
                        .find(|decl| decl.name == callee && decl.kind == 3)
                        .map(|decl| decl.detail)
                })
                .or_else(|| {
                    document
                        .function_signatures
                        .iter()
                        .find(|(name, _)| name.rsplit('.').next().unwrap_or(name) == callee)
                        .map(|(_, signature)| signature.clone())
                })
        };
        let Some(label) = label else {
            return Value::Null;
        };
        let params = signature_parameters(&label);
        let active_parameter = active_parameter.min(params.len().saturating_sub(1));
        json!({
            "signatures": [{
                "label": label,
                "parameters": params.into_iter().map(|label| json!({"label": label})).collect::<Vec<_>>(),
                "activeParameter": active_parameter
            }],
            "activeSignature": 0,
            "activeParameter": active_parameter
        })
    }

    fn definition(&self, params: &Value) -> Value {
        let Some((document, position)) = self.document_and_position(params) else {
            return Value::Null;
        };
        if let Some(location) =
            self.analysis_definition(document, cursor_offset(&document.source, position))
        {
            return location;
        }
        let word = word_at(&document.source, position);
        if word.is_empty() {
            return Value::Null;
        }
        let locations = self
            .all_declarations()
            .into_iter()
            .filter(|declaration| declaration.name == word)
            .map(|declaration| {
                json!({
                    "uri": declaration.uri,
                    "range": declaration.selection
                })
            })
            .collect::<Vec<_>>();
        match locations.len() {
            0 => Value::Null,
            1 => locations.into_iter().next().unwrap_or(Value::Null),
            _ => json!(locations),
        }
    }

    fn references(&self, params: &Value) -> Value {
        let Some((document, position)) = self.document_and_position(params) else {
            return json!([]);
        };
        let word = word_at(&document.source, position);
        if word.is_empty() {
            return json!([]);
        }
        let include_declaration = params
            .get("context")
            .and_then(|context| context.get("includeDeclaration"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        json!(
            self.symbol_occurrences(document, position, &word)
                .into_iter()
                .filter(|(uri, range)| {
                    include_declaration
                        || !self.all_declarations().iter().any(|declaration| {
                            declaration.uri == *uri && declaration.selection == *range
                        })
                })
                .map(|(uri, range)| json!({"uri": uri, "range": range}))
                .collect::<Vec<_>>()
        )
    }

    fn rename(&self, params: &Value) -> Value {
        let Some((document, position)) = self.document_and_position(params) else {
            return Value::Null;
        };
        let old_name = word_at(&document.source, position);
        let Some(new_name) = params.get("newName").and_then(Value::as_str) else {
            return Value::Null;
        };
        if old_name.is_empty() || !valid_identifier(new_name) {
            return Value::Null;
        }
        let mut changes = BTreeMap::<String, Vec<Value>>::new();
        for (uri, range) in self.symbol_occurrences(document, position, &old_name) {
            changes
                .entry(uri)
                .or_default()
                .push(json!({"range": range, "newText": new_name}));
        }
        json!({"changes": changes})
    }

    fn document_highlights(&self, params: &Value) -> Value {
        let Some((document, position)) = self.document_and_position(params) else {
            return json!([]);
        };
        let word = word_at(&document.source, position);
        if word.is_empty() {
            return json!([]);
        }
        json!(
            self.symbol_occurrences(document, position, &word)
                .into_iter()
                .filter(|(uri, _)| uri == &document.uri)
                .map(|(_, range)| json!({"range": range, "kind": 1}))
                .collect::<Vec<_>>()
        )
    }

    fn document_symbols(&self, params: &Value) -> Value {
        let Some(uri) = params
            .get("textDocument")
            .and_then(|document| document.get("uri"))
            .and_then(Value::as_str)
        else {
            return json!([]);
        };
        let Some(document) = self.documents.get(uri) else {
            return json!([]);
        };
        json!(
            document
                .declarations
                .iter()
                .map(symbol_information)
                .collect::<Vec<_>>()
        )
    }

    fn workspace_symbols(&self, params: &Value) -> Value {
        let query = params
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_lowercase();
        json!(
            self.all_declarations()
                .into_iter()
                .filter(|declaration| declaration.name.to_lowercase().contains(&query))
                .map(|declaration| symbol_information(&declaration))
                .collect::<Vec<_>>()
        )
    }

    fn formatting(&self, params: &Value) -> Value {
        let Some(uri) = params
            .get("textDocument")
            .and_then(|document| document.get("uri"))
            .and_then(Value::as_str)
        else {
            return Value::Null;
        };
        let Some(document) = self.documents.get(uri) else {
            return Value::Null;
        };
        let Ok(formatted) = pear_parser::format(&document.source) else {
            return Value::Null;
        };
        if formatted == document.source.text {
            return json!([]);
        }
        json!([{
            "range": {
                "start": {"line": 0, "character": 0},
                "end": position_to_json(
                    &document.source,
                    document.source.position(document.source.text.len()).unwrap_or_default()
                )
            },
            "newText": formatted
        }])
    }

    fn semantic_tokens(&self, params: &Value) -> Value {
        let Some(uri) = params
            .get("textDocument")
            .and_then(|document| document.get("uri"))
            .and_then(Value::as_str)
        else {
            return Value::Null;
        };
        let Some(document) = self.documents.get(uri) else {
            return Value::Null;
        };
        let declarations: HashSet<_> = document
            .declarations
            .iter()
            .map(|declaration| json_range_to_tuple(&declaration.selection))
            .collect();
        let overrides = document
            .analysis
            .as_ref()
            .map(|analysis| semantic_overrides(analysis, &document.source.path))
            .unwrap_or_default();
        let views: HashSet<_> = document
            .declarations
            .iter()
            .filter(|d| {
                d.kind == 3
                    && (d.detail.starts_with("view ") || d.detail.starts_with("cached view "))
            })
            .map(|d| json_range_to_tuple(&d.selection))
            .collect();
        let mut tokens = lexical_tokens(&document.source)
            .into_iter()
            .map(|token| {
                let resolved = overrides.get(&(token.start, token.end));
                let token_type = if document.view_keywords.contains(&token.start) {
                    0
                } else if views.contains(&token.range) {
                    2
                } else if declarations.contains(&token.range) {
                    token.declaration_type
                } else {
                    resolved.map_or(token.kind, |(kind, _)| *kind)
                };
                let start = document.source.position(token.start).unwrap_or_default();
                let end = document.source.position(token.end).unwrap_or_default();
                let start_character = utf16_column(&document.source, start);
                let end_character = utf16_column(&document.source, end);
                (
                    start.line.saturating_sub(1),
                    start_character,
                    end_character - start_character,
                    token_type,
                    usize::from(declarations.contains(&token.range))
                        | resolved.map_or(0, |(_, modifiers)| *modifiers),
                )
            })
            .collect::<Vec<_>>();
        tokens.sort_by_key(|token| (token.0, token.1));
        let mut data = Vec::with_capacity(tokens.len() * 5);
        let (mut previous_line, mut previous_character) = (0, 0);
        for (line, character, length, token_type, modifiers) in tokens {
            let delta_line = line - previous_line;
            let delta_character = if delta_line == 0 {
                character - previous_character
            } else {
                character
            };
            data.extend([delta_line, delta_character, length, token_type, modifiers]);
            previous_line = line;
            previous_character = character;
        }
        json!({"data": data})
    }

    fn code_actions(&self, params: &Value) -> Value {
        let Some(uri) = params
            .get("textDocument")
            .and_then(|document| document.get("uri"))
            .and_then(Value::as_str)
        else {
            return json!([]);
        };
        let Some(document) = self.documents.get(uri) else {
            return json!([]);
        };
        let requested = params
            .get("context")
            .and_then(|context| context.get("diagnostics"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        json!(document
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.edit.is_some())
            .filter(|diagnostic| {
                requested.is_empty()
                    || requested.iter().any(|item| {
                        item.get("code").and_then(Value::as_str) == Some(&diagnostic.code)
                    })
            })
            .map(|diagnostic| {
                json!({
                    "title": format!("Apply suggestion: {}", diagnostic.edit.as_deref().unwrap_or_default()),
                    "kind": "quickfix",
                    "diagnostics": [diagnostic_to_json(&document.source, diagnostic)],
                    "edit": {
                        "changes": {
                            (uri): [{
                                "range": span_to_range(&document.source, &diagnostic.span),
                                "newText": diagnostic.edit
                            }]
                        }
                    }
                })
            })
            .collect::<Vec<_>>())
    }

    fn document_and_position<'a>(&'a self, params: &Value) -> Option<(&'a Document, Position)> {
        let document = params.get("textDocument")?;
        let uri = document.get("uri")?.as_str()?;
        let position = params.get("position")?;
        Some((
            self.documents.get(uri)?,
            Position {
                line: position.get("line")?.as_u64()? as usize + 1,
                column: position.get("character")?.as_u64()? as usize + 1,
                offset: 0,
            },
        ))
    }

    fn all_declarations(&self) -> Vec<Declaration> {
        self.documents
            .values()
            .flat_map(|document| document.declarations.clone())
            .collect()
    }

    /// Text occurrences of `word`, excluding those the checker resolves to a
    /// different qualified symbol than the one under the cursor.
    fn symbol_occurrences(
        &self,
        document: &Document,
        position: Position,
        word: &str,
    ) -> Vec<(String, Value)> {
        let target = self.qualified_symbol_at(document, cursor_offset(&document.source, position));
        let mut occurrences = self.occurrences(word);
        if let Some(target) = target {
            occurrences.retain(|(uri, range)| self.occurrence_matches(uri, range, &target));
        }
        occurrences
    }

    fn occurrences(&self, word: &str) -> Vec<(String, Value)> {
        self.documents
            .values()
            .flat_map(|document| {
                scan_identifier_occurrences(&document.source, word)
                    .into_iter()
                    .map(|range| (document.uri.clone(), range))
            })
            .collect()
    }
}

fn initialize_result() -> Value {
    json!({
        "capabilities": {
            "textDocumentSync": 1,
            "completionProvider": {"resolveProvider": false, "triggerCharacters": [".", ":"]},
            "hoverProvider": true,
            "signatureHelpProvider": {"triggerCharacters": ["(", ","], "retriggerCharacters": [")"]},
            "definitionProvider": true,
            "referencesProvider": true,
            "renameProvider": {"prepareProvider": false},
            "documentHighlightProvider": true,
            "documentSymbolProvider": true,
            "workspaceSymbolProvider": true,
            "documentFormattingProvider": true,
            "semanticTokensProvider": {
                "legend": {"tokenTypes": TOKEN_TYPES, "tokenModifiers": TOKEN_MODIFIERS},
                "full": true
            },
            "codeActionProvider": {"codeActionKinds": ["quickfix"]},
            "typeDefinitionProvider": true,
            "inlayHintProvider": true,
            "foldingRangeProvider": true,
            "selectionRangeProvider": true
        },
        "serverInfo": {"name": "pear-lsp", "version": env!("CARGO_PKG_VERSION")}
    })
}

fn response(id: Option<Value>, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id.unwrap_or(Value::Null), "result": result})
}

fn diagnostics_notification(document: &Document) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": {
            "uri": document.uri,
            "version": document.version,
            "diagnostics": document.diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.span.file == document.source.path)
                .map(|diagnostic| diagnostic_to_json(&document.source, diagnostic))
                .collect::<Vec<_>>()
        }
    })
}

fn diagnostic_to_json(source: &SourceFile, diagnostic: &Diagnostic) -> Value {
    let severity = match diagnostic.severity {
        pear_core::Severity::Error => 1,
        pear_core::Severity::Warning => 2,
        pear_core::Severity::Note => 3,
    };
    let mut message = diagnostic.message.clone();
    if !diagnostic.notes.is_empty() {
        message.push_str("\n\n");
        message.push_str(&diagnostic.notes.join("\n"));
    }
    json!({
        "range": span_to_range(source, &diagnostic.span),
        "severity": severity,
        "code": diagnostic.code,
        "source": "pear",
        "message": message
    })
}

fn span_to_range(source: &SourceFile, span: &Span) -> Value {
    json!({
        "start": position_to_json(source, span.start),
        "end": position_to_json(source, span.end)
    })
}

fn position_to_json(source: &SourceFile, position: Position) -> Value {
    json!({
        "line": position.line.saturating_sub(1),
        "character": utf16_column(source, position)
    })
}

fn utf16_column(source: &SourceFile, position: Position) -> usize {
    source
        .line(position.line)
        .unwrap_or_default()
        .chars()
        .take(position.column.saturating_sub(1))
        .map(char::len_utf16)
        .sum()
}

fn lsp_character_to_byte(source: &SourceFile, line: usize, character: usize) -> usize {
    let line_text = source.line(line + 1).unwrap_or_default();
    let line_start = source
        .text
        .split_inclusive('\n')
        .take(line)
        .map(str::len)
        .sum::<usize>();
    let mut utf16 = 0;
    for (offset, ch) in line_text.char_indices() {
        if utf16 >= character {
            return line_start + offset;
        }
        utf16 += ch.len_utf16();
    }
    line_start + line_text.len()
}

fn word_at(source: &SourceFile, position: Position) -> String {
    let cursor = lsp_character_to_byte(
        source,
        position.line.saturating_sub(1),
        position.column.saturating_sub(1),
    );
    let text = &source.text;
    let mut start = cursor.min(text.len());
    let mut end = start;
    while start > 0 {
        let (index, ch) = text[..start]
            .char_indices()
            .next_back()
            .unwrap_or((0, '\0'));
        if !identifier_continue(ch) {
            break;
        }
        start = index;
    }
    while end < text.len() {
        let ch = text[end..].chars().next().unwrap_or('\0');
        if !identifier_continue(ch) {
            break;
        }
        end += ch.len_utf8();
    }
    text[start..end].to_owned()
}

fn word_prefix_at(source: &SourceFile, position: Position) -> String {
    let cursor = lsp_character_to_byte(
        source,
        position.line.saturating_sub(1),
        position.column.saturating_sub(1),
    )
    .min(source.text.len());
    let mut start = cursor;
    while start > 0 {
        let (index, ch) = source.text[..start]
            .char_indices()
            .next_back()
            .unwrap_or((0, '\0'));
        if !identifier_continue(ch) {
            break;
        }
        start = index;
    }
    source.text[start..cursor].to_owned()
}

fn qualifier_at(source: &SourceFile, position: Position) -> &str {
    let cursor = lsp_character_to_byte(
        source,
        position.line.saturating_sub(1),
        position.column.saturating_sub(1),
    );
    let path = source.text[..cursor.min(source.text.len())]
        .rsplit(|c| !identifier_continue(c) && c != '.')
        .next()
        .unwrap_or_default();
    path.rsplit_once('.').map_or("", |(module, _)| module)
}

fn signature_parameters(detail: &str) -> Vec<String> {
    let Some((_, rest)) = detail.split_once('(') else {
        return vec![];
    };
    let mut params = vec![];
    let mut start = 0;
    let mut depth = 0usize;
    for (index, end, _) in lexical_spans(rest) {
        match &rest[index..end] {
            "," | ")" if depth == 0 => {
                let param = rest[start..index].trim();
                if !param.is_empty() {
                    params.push(param.to_owned());
                }
                if &rest[index..end] == ")" {
                    return params;
                }
                start = end;
            }
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    vec![]
}

fn call_context(source: &SourceFile, position: Position) -> Option<(String, usize)> {
    let cursor = lsp_character_to_byte(
        source,
        position.line.saturating_sub(1),
        position.column.saturating_sub(1),
    )
    .min(source.text.len());
    let prefix = &source.text[..cursor];
    let mut depth = 0usize;
    let mut active = 0;
    let open = lexical_spans(prefix)
        .into_iter()
        .rev()
        .find_map(|(start, end, _)| {
            match &prefix[start..end] {
                "(" if depth == 0 => return Some(start),
                "," if depth == 0 => active += 1,
                ")" | "]" | "}" => depth += 1,
                "(" | "[" | "{" => depth = depth.saturating_sub(1),
                _ => {}
            }
            None
        })?;
    let callee_end = prefix[..open].trim_end().len();
    let callee_start = prefix[..callee_end]
        .char_indices()
        .rev()
        .take_while(|(_, ch)| identifier_continue(*ch) || *ch == '.')
        .last()
        .map(|(index, _)| index)
        .unwrap_or(callee_end);
    let callee = prefix[callee_start..callee_end].to_owned();
    (!callee.is_empty()).then_some((callee, active))
}

fn valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_alphanumeric() || ch == '_')
        && !KEYWORDS.contains(&name)
}

fn symbol_information(declaration: &Declaration) -> Value {
    json!({
        "name": declaration.name,
        "kind": declaration.kind,
        "location": {
            "uri": declaration.uri,
            "range": declaration.selection
        },
        "containerName": declaration.container
    })
}

fn collect_declarations(uri: &str, source: &SourceFile, program: &Program) -> Vec<Declaration> {
    let mut declarations = vec![];
    collect_statements(uri, source, &program.statements, None, &mut declarations);
    declarations
}

fn collect_statements(
    uri: &str,
    source: &SourceFile,
    statements: &[Stmt],
    container: Option<&str>,
    declarations: &mut Vec<Declaration>,
) {
    for statement in statements {
        match &statement.kind {
            StmtKind::Function(function) => {
                collect_function(uri, source, function, container, declarations);
            }
            StmtKind::View(view) => {
                let f = &view.function;
                add_declaration(
                    uri,
                    source,
                    &f.name,
                    view_signature(view, source),
                    3,
                    &f.span,
                    container,
                    declarations,
                );
                collect_function_locals(uri, source, f, declarations);
            }
            StmtKind::Type(declaration) => {
                add_declaration(
                    uri,
                    source,
                    &declaration.name,
                    format!(
                        "type {} = {}",
                        declaration.name,
                        type_name(&declaration.target)
                    ),
                    7,
                    &statement.span,
                    container,
                    declarations,
                );
            }
            StmtKind::Class(class) => {
                add_declaration(
                    uri,
                    source,
                    &class.name,
                    format!("class {}", class.name),
                    5,
                    &statement.span,
                    container,
                    declarations,
                );
                for field in &class.fields {
                    add_declaration(
                        uri,
                        source,
                        &field.name,
                        format!("{}: {}", field.name, type_name(&field.annotation)),
                        10,
                        &field.span,
                        Some(&class.name),
                        declarations,
                    );
                }
                for method in &class.methods {
                    collect_function(uri, source, method, Some(&class.name), declarations);
                }
                if let Some(constructor) = &class.constructor {
                    collect_function(uri, source, constructor, Some(&class.name), declarations);
                }
                if let Some(destructor) = &class.destructor {
                    collect_function(uri, source, destructor, Some(&class.name), declarations);
                }
            }
            StmtKind::Effect(effect) => {
                add_declaration(
                    uri,
                    source,
                    &effect.name,
                    format!("effect {}", effect.name),
                    5,
                    &statement.span,
                    container,
                    declarations,
                );
                for operation in &effect.operations {
                    collect_function(uri, source, operation, Some(&effect.name), declarations);
                }
            }
            StmtKind::Import(import) => {
                if let Some(alias) = &import.alias {
                    add_declaration(
                        uri,
                        source,
                        alias,
                        format!("module {} as {alias}", import.module),
                        9,
                        &statement.span,
                        container,
                        declarations,
                    );
                } else {
                    for name in &import.names {
                        add_declaration(
                            uri,
                            source,
                            name,
                            format!("import {}.{}", import.module, name),
                            9,
                            &statement.span,
                            container,
                            declarations,
                        );
                    }
                }
            }
            StmtKind::ValuePrototype { name, .. } => {
                add_declaration(
                    uri,
                    source,
                    name,
                    format!("prototype {name}"),
                    13,
                    &statement.span,
                    container,
                    declarations,
                );
            }
            StmtKind::TypePrototype {
                methods, target, ..
            } => {
                for method in methods {
                    collect_function(uri, source, method, Some(&type_name(target)), declarations);
                }
            }
            StmtKind::Binding {
                pattern,
                annotation,
                value,
                ..
            } => {
                let detail = annotation
                    .as_ref()
                    .map(type_name)
                    .unwrap_or_else(|| "local value".into());
                collect_pattern(uri, source, pattern, &detail, container, declarations);
                collect_expr_blocks(value, &mut |block| {
                    collect_block(uri, source, block, container, declarations)
                });
            }
            StmtKind::Expression(value)
            | StmtKind::Return(Some(value))
            | StmtKind::Assignment { value, .. } => {
                collect_expr_blocks(value, &mut |block| {
                    collect_block(uri, source, block, container, declarations)
                });
            }
            StmtKind::Widget { call, children } => {
                collect_expr_blocks(call, &mut |block| {
                    collect_block(uri, source, block, container, declarations)
                });
                collect_block(uri, source, children, container, declarations);
            }
            StmtKind::ViewFor {
                item,
                index,
                iterable,
                body,
                ..
            } => {
                let offset = statement.span.start.offset;
                if let Some(header) = source.text.get(offset..iterable.span.start.offset) {
                    let names = lexical_spans(header)
                        .into_iter()
                        .filter(|(_, _, kind)| *kind != COMMENT)
                        .skip(1)
                        .step_by(2);
                    for ((start, end, _), (name, detail)) in names.zip(
                        std::iter::once((item, "loop value"))
                            .chain(index.iter().map(|i| (i, "loop index: Nat"))),
                    ) {
                        if let Ok(span) = source.span(offset + start, offset + end) {
                            add_declaration(
                                uri,
                                source,
                                name,
                                detail.into(),
                                6,
                                &span,
                                container,
                                declarations,
                            );
                        }
                    }
                }
                collect_block(uri, source, body, container, declarations);
            }
            StmtKind::For { pattern, body, .. } => {
                collect_pattern(uri, source, pattern, "loop value", container, declarations);
                collect_block(uri, source, body, container, declarations);
            }
            StmtKind::If {
                then_block,
                else_block,
                ..
            } => {
                collect_block(uri, source, then_block, container, declarations);
                if let Some(block) = else_block {
                    collect_block(uri, source, block, container, declarations);
                }
            }
            StmtKind::Repeat { body, .. }
            | StmtKind::While { body, .. }
            | StmtKind::Scope(body)
            | StmtKind::Provide { body, .. } => {
                collect_block(uri, source, body, container, declarations);
            }
            _ => {}
        }
    }
}

fn collect_expr_blocks(expr: &ast::Expr, visit: &mut impl FnMut(&Block)) {
    use ast::ExprKind::*;
    match &expr.kind {
        ViewBlock(body) | Lambda { body, .. } => visit(body),
        If {
            condition,
            then_block,
            else_block,
        } => {
            collect_expr_blocks(condition, visit);
            visit(then_block);
            if let Some(body) = else_block {
                visit(body);
            }
        }
        Match { value, arms } => {
            collect_expr_blocks(value, visit);
            for arm in arms {
                visit(&arm.body);
            }
        }
        Call {
            callee, arguments, ..
        } => {
            collect_expr_blocks(callee, visit);
            for arg in arguments {
                collect_expr_blocks(&arg.value, visit);
            }
        }
        Tuple(items)
        | List(items)
        | Set(items)
        | CompareChain {
            operands: items, ..
        } => {
            for item in items {
                collect_expr_blocks(item, visit);
            }
        }
        Map(entries) => {
            for (k, v) in entries {
                collect_expr_blocks(k, visit);
                collect_expr_blocks(v, visit);
            }
        }
        Binary { left, right, .. }
        | Index {
            value: left,
            index: right,
        } => {
            collect_expr_blocks(left, visit);
            collect_expr_blocks(right, visit);
        }
        Unary { operand, .. }
        | Try(operand)
        | Await(operand)
        | Spawn(operand)
        | Member { value: operand, .. } => collect_expr_blocks(operand, visit),
        With { value, fields } => {
            collect_expr_blocks(value, visit);
            for (_, field) in fields {
                collect_expr_blocks(field, visit);
            }
        }
        Literal(_) | Name(_) => {}
    }
}

fn collect_function(
    uri: &str,
    source: &SourceFile,
    function: &ast::FunctionDecl,
    container: Option<&str>,
    declarations: &mut Vec<Declaration>,
) {
    add_declaration(
        uri,
        source,
        &function.name,
        function_signature(function, source),
        3,
        &function.span,
        container,
        declarations,
    );
    collect_function_locals(uri, source, function, declarations);
}

fn collect_function_locals(
    uri: &str,
    source: &SourceFile,
    function: &ast::FunctionDecl,
    declarations: &mut Vec<Declaration>,
) {
    let start = declarations.len();
    for parameter in &function.parameters {
        add_declaration(
            uri,
            source,
            &parameter.name,
            parameter_detail(parameter),
            6,
            &parameter.span,
            Some(&function.name),
            declarations,
        );
    }
    if let Some(body) = &function.body {
        collect_block(uri, source, body, Some(&function.name), declarations);
        for local in &mut declarations[start..] {
            local.scope = Some(body.span.clone());
        }
    }
}

fn collect_block(
    uri: &str,
    source: &SourceFile,
    block: &Block,
    container: Option<&str>,
    declarations: &mut Vec<Declaration>,
) {
    collect_statements(uri, source, &block.statements, container, declarations);
}

fn collect_pattern(
    uri: &str,
    source: &SourceFile,
    pattern: &Pattern,
    detail: &str,
    container: Option<&str>,
    declarations: &mut Vec<Declaration>,
) {
    match &pattern.kind {
        PatternKind::Name(name) => add_declaration(
            uri,
            source,
            name,
            detail.into(),
            6,
            &pattern.span,
            container,
            declarations,
        ),
        PatternKind::Tuple(items)
        | PatternKind::Variant {
            arguments: items, ..
        } => {
            for item in items {
                collect_pattern(uri, source, item, detail, container, declarations);
            }
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn add_declaration(
    uri: &str,
    source: &SourceFile,
    name: &str,
    detail: String,
    kind: u32,
    span: &Span,
    container: Option<&str>,
    declarations: &mut Vec<Declaration>,
) {
    if let Some(range) = find_name_range(source, span, name) {
        declarations.push(Declaration {
            name: name.to_owned(),
            detail,
            kind,
            uri: uri.to_owned(),
            selection: range,
            container: container.map(str::to_owned),
            scope: None,
        });
    }
}

fn find_name_range(source: &SourceFile, span: &Span, name: &str) -> Option<Value> {
    let start = span.start.offset.min(source.text.len());
    let end = span.end.offset.min(source.text.len());
    let slice = source.text.get(start..end)?;
    let offset = slice.find(name)?;
    let start = start + offset;
    let end = start + name.len();
    Some(span_to_range(source, &source.span(start, end).ok()?))
}

fn function_signature(function: &ast::FunctionDecl, source: &SourceFile) -> String {
    declaration_signature(function, source, "fn")
}

fn view_signature(view: &ast::ViewDecl, source: &SourceFile) -> String {
    declaration_signature(
        &view.function,
        source,
        if view.cached { "cached view" } else { "view" },
    )
}

fn declaration_signature(
    function: &ast::FunctionDecl,
    source: &SourceFile,
    keyword: &str,
) -> String {
    let params = function
        .parameters
        .iter()
        .map(|parameter| {
            let mut detail = parameter_detail(parameter);
            if let Some(default) = &parameter.default
                && let Some(text) = source
                    .text
                    .get(default.span.start.offset..default.span.end.offset)
            {
                match (keyword, text) {
                    ("view", "no_action" | "no_view") => detail.push_str(" (optional)"),
                    ("view", "default_style") => detail.push_str(" = Style()"),
                    _ => {
                        detail.push_str(" = ");
                        detail.push_str(text);
                    }
                }
            }
            detail
        })
        .collect::<Vec<_>>()
        .join(", ");
    let generics = if function.type_parameters.is_empty() {
        String::new()
    } else {
        format!("[{}]", function.type_parameters.join(", "))
    };
    let mut text = format!("{keyword} {}{generics}({params})", function.name);
    if keyword == "fn" {
        text.push_str(" -> ");
        text.push_str(
            &function
                .return_type
                .as_ref()
                .map(type_name)
                .unwrap_or_else(|| "Unit".into()),
        );
    }
    if !function.uses.is_empty() {
        text.push_str(&format!(" uses {}", function.uses.join(", ")));
    }
    if !function.fails.is_empty() {
        text.push_str(&format!(
            " fails {}",
            function
                .fails
                .iter()
                .map(type_name)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    text
}

fn format_function_type(name: &str, function: &FunctionType) -> String {
    let parameters = function
        .parameters
        .iter()
        .map(|parameter| {
            let mode = parameter.mode.parameter_prefix();
            format!("{mode}{}: {}", parameter.name, parameter.ty)
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = format!("fn {name}({parameters}) -> {}", function.returns);
    if !function.uses.is_empty() {
        text.push_str(&format!(
            " uses {}",
            function.uses.iter().cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    if !function.fails.is_empty() {
        text.push_str(&format!(
            " fails {}",
            function
                .fails
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    text
}

fn parameter_detail(parameter: &ast::Parameter) -> String {
    let mode = parameter.mode.parameter_prefix();
    match &parameter.annotation {
        Some(annotation) => format!("{mode}{}: {}", parameter.name, type_name(annotation)),
        None => format!("{mode}{}: <inferred>", parameter.name),
    }
}

fn type_name(ty: &TypeExpr) -> String {
    if let Some(function) = &ty.function {
        let params = function
            .parameters
            .iter()
            .map(|(mode, ty)| format!("{}{}", mode.parameter_prefix(), type_name(ty)))
            .collect::<Vec<_>>()
            .join(", ");
        let mut text = format!("fn({params}) -> {}", type_name(&function.returns));
        if let Some(effect) = &function.uses {
            text.push_str(&format!(" uses {effect}"));
        }
        if let Some(error) = &function.fails {
            text.push_str(&format!(" fails {}", type_name(error)));
        }
        return text;
    }
    if ty.arguments.is_empty() {
        ty.name.clone()
    } else {
        format!(
            "{}[{}]",
            ty.name,
            ty.arguments
                .iter()
                .map(type_name)
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

fn index_directory(path: &Path, depth: usize, documents: &mut HashMap<String, Document>) {
    if depth > 16 {
        return;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if name.starts_with('.') || matches!(name, "target" | "node_modules" | "vendor") {
                continue;
            }
            index_directory(&path, depth + 1, documents);
        } else if file_type.is_file() && path.extension().is_some_and(|extension| extension == "pr")
        {
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let uri = path_to_uri(&path);
            documents.insert(uri.clone(), Document::new(uri, text, None, false, &[]));
        }
    }
}

fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let encoded = uri.strip_prefix("file://")?;
    let mut decoded = percent_decode(encoded)?;
    if cfg!(windows) {
        if decoded.starts_with('/') && decoded.as_bytes().get(2) == Some(&b':') {
            decoded.remove(0);
        }
        decoded = decoded.replace('/', "\\");
    }
    Some(PathBuf::from(decoded))
}

fn path_to_uri(path: &Path) -> String {
    let path = path.to_string_lossy();
    let path = if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.into_owned()
    };
    let path = if cfg!(windows) && !path.starts_with('/') {
        format!("/{path}")
    } else {
        path
    };
    let mut uri = String::from("file://");
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~:".contains(&byte) {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = *bytes.get(index + 1)?;
            let low = *bytes.get(index + 2)?;
            decoded.push((hex(high)? << 4) | hex(low)?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn identifier_continue(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

#[derive(Clone)]
struct LexicalToken {
    start: usize,
    end: usize,
    kind: usize,
    declaration_type: usize,
    range: (usize, usize, usize, usize),
}

fn lexical_tokens(source: &SourceFile) -> Vec<LexicalToken> {
    lexical_spans(&source.text)
        .into_iter()
        .map(|(start, end, kind)| make_lexical_token(source, start, end, kind, kind))
        .collect()
}

const COMMENT: usize = 8;

fn lexical_spans(text: &str) -> Vec<(usize, usize, usize)> {
    let bytes = text.as_bytes();
    let mut tokens = vec![];
    let mut index = 0;
    while index < bytes.len() {
        let rest = &text[index..];
        let ch = rest.chars().next().unwrap_or('\0');
        if ch.is_whitespace() {
            index += ch.len_utf8();
            continue;
        }
        let start = index;
        let kind;
        if rest.starts_with("//") {
            index = text[index..]
                .find('\n')
                .map_or(bytes.len(), |offset| index + offset);
            kind = COMMENT;
        } else if rest.starts_with("/*") {
            index += 2;
            let mut depth = 1;
            while index < bytes.len() && depth > 0 {
                if text[index..].starts_with("/*") {
                    depth += 1;
                    index += 2;
                } else if text[index..].starts_with("*/") {
                    depth -= 1;
                    index += 2;
                } else {
                    index += text[index..].chars().next().unwrap_or('\0').len_utf8();
                }
            }
            kind = COMMENT;
        } else if ch == '"' {
            index += 1;
            while index < bytes.len() {
                let next = text[index..].chars().next().unwrap_or('\0');
                index += next.len_utf8();
                if next == '\\' && index < bytes.len() {
                    index += text[index..].chars().next().unwrap_or('\0').len_utf8();
                } else if next == '"' {
                    break;
                }
            }
            kind = 7;
        } else if ch.is_ascii_digit() {
            index += ch.len_utf8();
            while index < bytes.len() {
                let next = text[index..].chars().next().unwrap_or('\0');
                if !next.is_ascii_alphanumeric() && next != '_' && next != '.' {
                    break;
                }
                index += next.len_utf8();
            }
            kind = 6;
        } else if ch.is_alphabetic() || ch == '_' || ch == '$' {
            index += ch.len_utf8();
            while index < bytes.len() {
                let next = text[index..].chars().next().unwrap_or('\0');
                if !identifier_continue(next) {
                    break;
                }
                index += next.len_utf8();
            }
            let word = &text[start..index];
            kind = if KEYWORDS.contains(&word) {
                0
            } else if word.chars().next().is_some_and(char::is_uppercase) {
                1
            } else if text[index..].trim_start().starts_with('(') {
                2
            } else {
                3
            };
        } else {
            index += ch.len_utf8();
            kind = 9;
        }
        tokens.push((start, index, kind));
    }
    tokens
}

fn make_lexical_token(
    source: &SourceFile,
    start: usize,
    end: usize,
    kind: usize,
    declaration_type: usize,
) -> LexicalToken {
    let start_position = source.position(start).unwrap_or_default();
    let end_position = source.position(end).unwrap_or_default();
    LexicalToken {
        start,
        end,
        kind,
        declaration_type,
        range: (
            start_position.line.saturating_sub(1),
            utf16_column(source, start_position).saturating_sub(1),
            end_position.line.saturating_sub(1),
            utf16_column(source, end_position).saturating_sub(1),
        ),
    }
}

fn json_range_to_tuple(range: &Value) -> (usize, usize, usize, usize) {
    (
        range
            .pointer("/start/line")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize,
        range
            .pointer("/start/character")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize,
        range
            .pointer("/end/line")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize,
        range
            .pointer("/end/character")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize,
    )
}

fn scan_identifier_occurrences(source: &SourceFile, target: &str) -> Vec<Value> {
    lexical_tokens(source)
        .into_iter()
        .filter(|token| token.kind == 2 || token.kind == 3 || token.kind == 1)
        .filter(|token| source.text.get(token.start..token.end) == Some(target))
        .map(|token| {
            span_to_range(
                source,
                &source.span(token.start, token.end).unwrap_or_default(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(server: &mut Server, id: u64, method: &str, params: Value) -> Value {
        server
            .handle(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .into_iter()
            .find(|message| message.get("id").is_some())
            .unwrap_or(Value::Null)
    }

    #[test]
    fn initialization_advertises_language_features() {
        let mut server = Server::default();
        let result = request(&mut server, 1, "initialize", json!({}));
        let capabilities = &result["result"]["capabilities"];
        assert_eq!(capabilities["textDocumentSync"], 1);
        assert_eq!(capabilities["hoverProvider"], true);
        assert_eq!(capabilities["renameProvider"]["prepareProvider"], false);
        assert_eq!(capabilities["semanticTokensProvider"]["full"], true);
    }

    #[test]
    fn open_document_publishes_parser_errors() {
        let mut server = Server::default();
        let messages = server.handle(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {
                "uri": "file:///tmp/pear-lsp-test.pr",
                "version": 1,
                "text": "fn broken( {"
            }}
        }));
        assert_eq!(messages.len(), 1);
        assert!(
            !messages[0]["params"]["diagnostics"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn open_document_publishes_type_errors() {
        let mut server = Server::default();
        let messages = server.handle(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {
                "uri": "file:///tmp/pear-lsp-type-error.pr",
                "version": 1,
                "text": "fn broken() -> Bool { return 1 }"
            }}
        }));
        assert!(
            messages[0]["params"]["diagnostics"]
                .as_array()
                .is_some_and(|diagnostics| !diagnostics.is_empty())
        );
    }

    #[test]
    fn joining_text_with_a_secret_is_a_warning_in_the_editor() {
        let mut server = Server::default();
        let messages = server.handle(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {
                "uri": "file:///tmp/pear-lsp-secret.pr",
                "version": 1,
                "text": "import std.secret as secret\nlog(\"key: \" + secret.create(\"x\"))"
            }}
        }));
        let diagnostics = &messages[0]["params"]["diagnostics"];
        assert_eq!(diagnostics.as_array().unwrap().len(), 1, "{diagnostics}");
        assert_eq!(diagnostics[0]["code"], "P602");
        assert_eq!(diagnostics[0]["severity"], 2);
    }

    #[test]
    fn callback_signatures_and_qualified_ui_members() {
        let mut server = Server::default();
        let uri = "file:///tmp/pear-lsp-ui.pr";
        let at = |line, character| json!({"textDocument":{"uri":uri},"position":{"line":line,"character":character}});
        server.handle(json!({
            "jsonrpc":"2.0", "method":"textDocument/didOpen",
            "params":{"textDocument":{"uri":uri,"version":1,"text":
                "fn apply(f: fn(Nat, Nat) -> String, x: Nat) -> String { f(x,x) }\nfn show(a:Nat,b:Nat)->String {a.to_string()}\napply(show, 1)"
            }}
        }));
        let help = server.signature_help(&at(2, 12));
        assert_eq!(
            help["signatures"][0]["parameters"][0]["label"],
            "f: fn(Nat, Nat) -> String"
        );
        assert_eq!(help["activeParameter"], 1);
        let callback = server.signature_help(&at(0, 60));
        assert_eq!(
            callback["signatures"][0]["label"],
            "f: fn(Nat, Nat) -> String"
        );
        assert_eq!(callback["activeParameter"], 1);
        server.handle(json!({
            "jsonrpc":"2.0", "method":"textDocument/didChange",
            "params":{"textDocument":{"uri":uri,"version":2},"contentChanges":[{"text":
                "import std.desktop as d\nimport std.terminal\nd.\nterminal.read_key(\nd.open(\"a, b\", "
            }]}
        }));
        let completion = server.completion(&at(2, 2));
        let items = completion["items"].as_array().unwrap();
        assert!(items.iter().any(|item| item["label"] == "dropdown"));
        assert!(
            !items
                .iter()
                .any(|item| item["label"] == "read_key" || item["label"] == "add")
        );
        let help = server.signature_help(&at(3, 18));
        assert_eq!(
            help["signatures"][0]["label"],
            "fn read_key() -> String fails TerminalError"
        );
        assert!(
            server.hover(&at(3, 11))["contents"]["value"]
                .as_str()
                .unwrap()
                .contains("TerminalError")
        );
        let open = server.signature_help(&at(4, 15));
        assert_eq!(open["activeParameter"], 1);
        assert_eq!(
            open["signatures"][0]["parameters"][1]["label"],
            "width: Nat = 480"
        );
    }

    #[test]
    fn completion_and_hover_use_parsed_declarations() {
        let mut server = Server::default();
        let uri = "file:///tmp/pear-lsp-test.pr";
        server.handle(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {
                "uri": uri,
                "version": 1,
                "text": "fn greet(name: String) -> String { return name }\ngre\nlo"
            }}
        }));
        let completion = request(
            &mut server,
            2,
            "textDocument/completion",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": 1, "character": 3}
            }),
        );
        assert!(
            completion["result"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["label"] == "greet")
        );
        let builtin_completion = request(
            &mut server,
            9,
            "textDocument/completion",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": 2, "character": 2}
            }),
        );
        assert!(
            builtin_completion["result"]["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["label"] == "log")
        );
        let hover = request(
            &mut server,
            3,
            "textDocument/hover",
            json!({
                "textDocument": {"uri": uri},
                "position": {"line": 0, "character": 4}
            }),
        );
        assert!(
            hover["result"]["contents"]["value"]
                .as_str()
                .unwrap()
                .contains("fn greet(name: String) -> String")
        );
    }

    #[test]
    fn formatting_uses_the_pear_formatter() {
        let mut server = Server::default();
        let uri = "file:///tmp/pear-lsp-test.pr";
        server.handle(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {
                "uri": uri,
                "version": 1,
                "text": "fn main(){log(1)}"
            }}
        }));
        let result = request(
            &mut server,
            4,
            "textDocument/formatting",
            json!({
                "textDocument": {"uri": uri},
                "options": {"tabSize": 2, "insertSpaces": true}
            }),
        );
        assert!(
            result["result"][0]["newText"]
                .as_str()
                .unwrap()
                .contains("fn main() {")
        );
    }

    #[test]
    fn definition_references_and_rename_cover_the_workspace_text() {
        let mut server = Server::default();
        let uri = "file:///tmp/pear-lsp-test.pr";
        let text = "fn pear() -> Nat { return 1 }\nfn call() -> Nat { return pear() }";
        server.handle(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": uri, "version": 1, "text": text}}
        }));
        let cursor = text.lines().nth(1).unwrap().find("pear").unwrap() + 1;
        let position = json!({"line": 1, "character": cursor});
        let definition = request(
            &mut server,
            5,
            "textDocument/definition",
            json!({"textDocument": {"uri": uri}, "position": position}),
        );
        assert_eq!(definition["result"]["uri"], uri);

        let references = request(
            &mut server,
            6,
            "textDocument/references",
            json!({
                "textDocument": {"uri": uri},
                "position": position,
                "context": {"includeDeclaration": true}
            }),
        );
        assert_eq!(references["result"].as_array().unwrap().len(), 2);

        let rename = request(
            &mut server,
            7,
            "textDocument/rename",
            json!({
                "textDocument": {"uri": uri},
                "position": position,
                "newName": "fruit"
            }),
        );
        assert_eq!(
            rename["result"]["changes"][uri].as_array().unwrap().len(),
            2
        );
    }

    #[test]
    fn document_symbols_use_utf16_positions() {
        let mut server = Server::default();
        let uri = "file:///tmp/pear-lsp-unicode.pr";
        server.handle(json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {"textDocument": {
                "uri": uri,
                "version": 1,
                "text": "// 🍐\nfn pear() -> Nat { return 1 }"
            }}
        }));
        let symbols = request(
            &mut server,
            8,
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": uri}}),
        );
        assert_eq!(
            symbols["result"][0]["location"]["range"]["start"]["line"],
            1
        );
        assert_eq!(
            symbols["result"][0]["location"]["range"]["start"]["character"], 3,
            "{symbols}"
        );
    }

    fn open(server: &mut Server, uri: &str, text: &str) {
        server.handle(json!({
            "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": {"textDocument": {"uri": uri, "version": 1, "text": text}}
        }));
    }

    fn at(uri: &str, line: u64, character: u64) -> Value {
        json!({"textDocument": {"uri": uri}, "position": {"line": line, "character": character}})
    }

    fn labels(completion: &Value) -> Vec<String> {
        completion["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["label"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn views_expose_source_signatures_and_definition_sites() {
        let mut server = Server::default();
        let uri = "file:///pear-view-features.pr";
        open(
            &mut server,
            uri,
            "import std.ui as ui\ncached view Label(title: String) { ui.Text(title) }\nview App() { Label(\"Hello\") }",
        );
        let detail = server.hover(&at(uri, 2, 15));
        assert!(
            detail["contents"]["value"]
                .as_str()
                .unwrap()
                .contains("cached view Label(title: String)"),
            "{detail}"
        );
        let location = server.definition(&at(uri, 2, 15));
        assert_eq!(location["range"]["start"]["line"], 1);
        let widget = server.hover(&at(uri, 1, 39));
        assert!(
            widget["contents"]["value"]
                .as_str()
                .unwrap()
                .contains("view Text(value: String"),
            "{widget}"
        );
        let completion = labels(&server.completion(&at(uri, 1, 38)));
        assert!(completion.iter().any(|n| n == "Text"));
        assert!(!completion.iter().any(|n| n == "restore"));
    }

    #[test]
    fn dot_completion_lists_members_of_the_checked_receiver_type() {
        let mut server = Server::default();
        let uri = "file:///tmp/pear-lsp-members.pr";
        let text = "fn fib(n: Nat) -> Nat { n }\nclass Point {\n  construct(x: Nat, y: Nat) { }\n  fn sum() -> Nat { x + y }\n}\nfn main() {\n  fib(10).\n  let p = Point(1, 2)\n  p.s\n  Bool.\n}";
        open(&mut server, uri, text);
        let nat = labels(&server.completion(&at(uri, 6, 10)));
        assert!(nat.contains(&"to_string".to_owned()), "{nat:?}");
        assert!(nat.contains(&"is_even".to_owned()));
        assert!(
            !nat.iter()
                .any(|label| label == "fn" || label == "Bool" || label == "fib")
        );
        let point = labels(&server.completion(&at(uri, 8, 5)));
        assert!(
            point.contains(&"sum".to_owned()) && point.contains(&"x".to_owned()),
            "{point:?}"
        );
        assert!(!point.contains(&"to_string".to_owned()));
        let bool_items = server.completion(&at(uri, 9, 7));
        let to_string = bool_items["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["label"] == "to_string")
            .expect("Bool.to_string");
        assert_eq!(
            to_string["detail"],
            "fn Bool.to_string(self: Bool) -> String"
        );
    }

    #[test]
    fn hover_signature_and_definition_resolve_prototype_methods() {
        let mut server = Server::default();
        let uri = "file:///tmp/pear-lsp-hover.pr";
        let text = "fn show(flag: Bool, n: Nat) -> String {\n  let total = n.max(3)\n  flag.to_string() + total.to_string() + Bool.to_string(flag)\n}";
        open(&mut server, uri, text);
        let hover = server.hover(&at(uri, 2, 9));
        let value = hover["contents"]["value"].as_str().unwrap();
        assert!(value.contains("fn Bool.to_string() -> String"), "{value}");
        let hover = server.hover(&at(uri, 1, 7));
        assert!(
            hover["contents"]["value"]
                .as_str()
                .unwrap()
                .contains("let total: Nat")
        );
        let hover = server.hover(&at(uri, 1, 17));
        assert!(
            hover["contents"]["value"]
                .as_str()
                .unwrap()
                .contains("fn Nat.max(other: Nat) -> Nat")
        );
        let help = server.signature_help(&at(uri, 1, 21));
        assert_eq!(
            help["signatures"][0]["label"],
            "fn Nat.max(other: Nat) -> Nat"
        );
        assert_eq!(
            help["signatures"][0]["parameters"][0]["label"],
            "other: Nat"
        );
        let help = server.signature_help(&at(uri, 2, 59));
        assert_eq!(
            help["signatures"][0]["label"],
            "fn Bool.to_string(self: Bool) -> String"
        );
        let definition = server.definition(&at(uri, 2, 9));
        let target = uri_to_path(definition["uri"].as_str().unwrap()).unwrap();
        assert!(
            fs::read_to_string(target)
                .unwrap()
                .contains("export prototype Bool")
        );
    }

    #[test]
    fn import_completion_replaces_the_dotted_module_path() {
        let mut server = Server::default();
        let uri = "file:///tmp/pear-lsp-import.pr";
        open(&mut server, uri, "import std.fi");
        let completion = server.completion(&at(uri, 0, 13));
        let files = completion["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["label"] == "std.files")
            .expect("std.files");
        assert_eq!(files["textEdit"]["range"]["start"]["character"], 7);
        assert_eq!(files["textEdit"]["newText"], "std.files");
    }

    #[test]
    fn signature_help_recovers_while_a_call_is_incomplete() {
        let mut server = Server::default();
        let uri = "file:///tmp/pear-lsp-incomplete.pr";
        open(
            &mut server,
            uri,
            "fn pair(left: Nat, right: String) -> Nat { left }\nfn main() {\n  pair(1, \n}",
        );
        let help = server.signature_help(&at(uri, 2, 10));
        assert_eq!(
            help["signatures"][0]["label"],
            "fn pair(left: Nat, right: String) -> Nat"
        );
        assert_eq!(help["activeParameter"], 1);
    }

    #[test]
    fn references_distinguish_same_named_members() {
        let mut server = Server::default();
        let uri = "file:///tmp/pear-lsp-members-refs.pr";
        let text = "fn main(n: Nat, b: Bool) -> String {\n  n.to_string() + b.to_string() + n.to_string()\n}";
        open(&mut server, uri, text);
        let mut params = at(uri, 1, 5);
        params["context"] = json!({"includeDeclaration": false});
        let references = server.references(&params);
        let characters = references
            .as_array()
            .unwrap()
            .iter()
            .map(|reference| reference["range"]["start"]["character"].as_u64().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(characters, vec![4, 36]);
    }

    #[test]
    fn inlay_hints_folding_selection_and_capabilities() {
        let mut server = Server::default();
        let capabilities =
            request(&mut server, 1, "initialize", json!({}))["result"]["capabilities"].clone();
        for capability in [
            "inlayHintProvider",
            "foldingRangeProvider",
            "selectionRangeProvider",
            "typeDefinitionProvider",
        ] {
            assert_eq!(capabilities[capability], true, "{capability}");
        }
        let uri = "file:///tmp/pear-lsp-hints.pr";
        open(
            &mut server,
            uri,
            "fn pair(left: Nat, right: Nat) -> Nat {\n  left\n}\nfn main() {\n  let value = pair(1, 2)\n}",
        );
        let hints = server.inlay_hints(&json!({"textDocument": {"uri": uri}}));
        let hint_labels = hints
            .as_array()
            .unwrap()
            .iter()
            .map(|hint| hint["label"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert!(hint_labels.contains(&": Nat"), "{hint_labels:?}");
        assert!(hint_labels.contains(&"left:") && hint_labels.contains(&"right:"));
        let folds = server.folding_ranges(&json!({"textDocument": {"uri": uri}}));
        assert!(
            folds
                .as_array()
                .unwrap()
                .iter()
                .any(|fold| fold["startLine"] == 0 && fold["endLine"] == 1)
        );
        let selection = server.selection_ranges(&json!({
            "textDocument": {"uri": uri},
            "positions": [{"line": 4, "character": 15}]
        }));
        assert_eq!(selection[0]["range"]["start"]["character"], 14);
        assert!(selection[0]["parent"]["parent"].is_object());
    }

    #[test]
    fn inlay_hints_show_inferred_effects_and_errors() {
        let mut server = Server::default();
        let uri = "file:///tmp/pear-lsp-effect-hints.pr";
        let text = r#"import std.files as files
class Problem {}
effect Store { fn load() -> Nat fails Problem }
fn read(path: String) -> String { try files.read(path) }
fn outer() /* { */
{ log(try read("a")) }
fn both() { log(try Store.load())
 log(try files.read("a")) }
fn declared() -> String uses files.Files fails files.FileError { try files.read("a") }
fn uses_only() -> String uses files.Files { try files.read("a") }
fn fails_only() -> String fails files.FileError { try files.read("a") }
export fn api() -> String uses files.Files fails files.FileError { try files.read("a") }
fn pure(n: Nat) -> Nat { n }
fn callback() -> fn() -> Nat { log(try files.read("a"))
 fn() -> Nat { 1 } }
class Reader {
  construct() { log(try files.read("a")) }
  fn load() -> String { try files.read("a") }
}
macro reader() on function {
  fn read_$target() -> String { try files.read("a") }
}
@reader()
fn annotated() {}
"#;
        open(&mut server, uri, text);
        assert!(
            server.documents[uri].diagnostics.is_empty(),
            "{:?}",
            server.documents[uri].diagnostics
        );
        let clauses = |params: Value| {
            server
                .inlay_hints(&params)
                .as_array()
                .unwrap()
                .iter()
                .filter(|hint| hint["label"].as_str().unwrap().starts_with(' '))
                .map(|hint| {
                    (
                        hint["position"]["line"].as_u64().unwrap() as usize,
                        hint["position"]["character"].as_u64().unwrap() as usize,
                        hint["label"].as_str().unwrap().to_owned(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let expected = [
            (
                3,
                "fn read(path: String) -> String",
                " uses Files fails FileError",
            ),
            (4, "fn outer()", " uses Files fails FileError"),
            (
                6,
                "fn both()",
                " uses Store, Files fails Problem, FileError",
            ),
            (
                9,
                "fn uses_only() -> String uses files.Files",
                " fails FileError",
            ),
            (10, "fn fails_only() -> String", " uses Files"),
            (16, "  construct()", " uses Files fails FileError"),
            (17, "  fn load() -> String", " uses Files fails FileError"),
        ]
        .map(|(line, before, label)| (line, before.len(), label.to_owned()));
        assert_eq!(clauses(json!({"textDocument": {"uri": uri}})), expected);
        assert_eq!(
            clauses(json!({
                "textDocument": {"uri": uri},
                "range": {
                    "start": {"line": 4, "character": 0},
                    "end": {"line": 5, "character": 0}
                }
            })),
            expected[1..2]
        );
    }

    #[test]
    fn lsp_framing_round_trips_json_messages() {
        let expected = json!({"jsonrpc": "2.0", "id": 9, "result": "ok"});
        let mut wire = vec![];
        write_message(&mut wire, &expected).unwrap();
        let mut input = io::Cursor::new(wire);
        assert_eq!(read_message(&mut input).unwrap(), Some(expected));
        assert_eq!(read_message(&mut input).unwrap(), None);
    }

    #[test]
    fn file_uris_round_trip_encoded_paths() {
        let path = PathBuf::from("/tmp/pear source.pr");
        let uri = path_to_uri(&path);
        assert_eq!(uri, "file:///tmp/pear%20source.pr");
        assert_eq!(uri_to_path(&uri), Some(path));
    }
}
