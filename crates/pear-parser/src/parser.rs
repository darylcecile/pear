use crate::lexer::{Kind, Token};
use pear_core::{Diagnostic, Span, ast::*};
use std::collections::BTreeSet;

type Result<T> = std::result::Result<T, Diagnostic>;

#[derive(Default)]
pub(crate) struct Layout {
    pub before: BTreeSet<usize>,
    pub after: BTreeSet<usize>,
    pub opens: BTreeSet<usize>,
    pub closes: BTreeSet<usize>,
    pub tight_after: BTreeSet<usize>,
    pub space_after: BTreeSet<usize>,
    pub view_keywords: BTreeSet<usize>,
    pub async_keywords: BTreeSet<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum Region {
    Code,
    View,
    Action,
    Condition,
}

pub(crate) struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
    layout: Layout,
    annotations: Vec<Annotation>,
    in_template: bool,
    has_views: bool,
    region: Region,
}

impl<'a> Parser<'a> {
    pub fn new(tokens: &[Token], source: &'a str) -> Self {
        Self {
            source,
            annotations: vec![],
            in_template: false,
            has_views: false,
            region: Region::Code,
            tokens: tokens
                .iter()
                .filter_map(|token| match token.kind {
                    Kind::Comment if token.span.start.line == token.span.end.line => None,
                    Kind::Comment => {
                        let mut token = token.clone();
                        token.kind = Kind::Newline;
                        token.text = "\n".into();
                        Some(token)
                    }
                    _ => Some(token.clone()),
                })
                .collect(),
            at: 0,
            depth: 0,
            layout: Layout::default(),
        }
    }

    fn token(&self) -> &Token {
        &self.tokens[self.at]
    }

    fn is(&self, text: &str) -> bool {
        self.token().text == text
    }

    fn end(&self) -> bool {
        self.token().kind == Kind::End
    }

    fn bump(&mut self) -> Token {
        let token = self.token().clone();
        if !self.end() {
            self.at += 1;
        }
        token
    }

    fn eat(&mut self, text: &str) -> bool {
        if self.is(text) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn error(&self, message: impl Into<String>) -> Diagnostic {
        Diagnostic::error("P002", message, self.token().span.clone())
    }

    fn expect(&mut self, text: &str) -> Result<Token> {
        if self.is(text) {
            Ok(self.bump())
        } else if self.is("{") && self.at > 0 && self.tokens[self.at - 1].text == ")" {
            Err(self.child_position_error())
        } else {
            Err(self.error(format!("Expected {text}.")))
        }
    }

    fn name(&mut self) -> Result<String> {
        if (self.token().kind == Kind::Word && !reserved(&self.token().text))
            || (self.in_template && self.token().kind == Kind::Slot)
        {
            Ok(self.bump().text)
        } else {
            Err(self.error("Expected a name."))
        }
    }

    fn qualified_name(&mut self) -> Result<String> {
        let mut name = self.name()?;
        while self.is(".")
            && self
                .tokens
                .get(self.at + 1)
                .is_some_and(|token| token.kind == Kind::Word)
        {
            self.bump();
            name.push('.');
            name.push_str(&self.name()?);
        }
        Ok(name)
    }

    fn lines(&mut self) {
        while self.token().kind == Kind::Newline {
            self.bump();
        }
    }

    fn separators(&mut self) {
        while self.is(";") || self.token().kind == Kind::Newline {
            self.bump();
        }
    }

    fn finish(&mut self) -> Result<()> {
        if self.end() || self.is("}") || self.is(";") || self.token().kind == Kind::Newline {
            self.separators();
            Ok(())
        } else if self.is("{") && self.at > 0 && self.tokens[self.at - 1].text == ")" {
            Err(self.child_position_error())
        } else if self.at > 0 && self.tokens[self.at - 1].text == "}" {
            Ok(())
        } else {
            Err(self.error("Separate statements with a newline or semicolon."))
        }
    }

    fn span_from(&self, start: &Span) -> Span {
        Span {
            file: start.file.clone(),
            start: start.start,
            end: self.tokens[self.at.saturating_sub(1)].span.end,
        }
    }

    fn begin_item(&mut self) {
        self.layout.before.insert(self.token().span.start.offset);
    }

    fn end_item(&mut self) {
        self.layout
            .after
            .insert(self.tokens[self.at - 1].span.end.offset);
    }

    fn open(&mut self) -> Result<Span> {
        let token = self.expect("{")?;
        self.layout.opens.insert(token.span.start.offset);
        Ok(token.span)
    }

    fn close(&mut self) -> Result<()> {
        let token = self.expect("}")?;
        self.layout.closes.insert(token.span.start.offset);
        Ok(())
    }

    fn nested<T>(&mut self, parse: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth >= 32 {
            return Err(self.error("The syntax nesting limit is 32."));
        }
        self.depth += 1;
        let result = parse(self);
        self.depth -= 1;
        result
    }

    pub fn program(mut self) -> std::result::Result<(Program, Layout), Vec<Diagnostic>> {
        let result = (|| {
            let start = self.token().span.clone();
            self.separators();
            let module = if self.eat("module") {
                let name = self.qualified_name()?;
                self.end_item();
                self.finish()?;
                Some(name)
            } else {
                None
            };
            let mut statements = vec![];
            let mut macros = vec![];
            while !self.end() {
                let index = self.at + usize::from(self.is("export"));
                if matches!(self.tokens[index].text.as_str(), "macro" | "annotation")
                    && self.tokens[index + 1].kind == Kind::Word
                {
                    macros.push(self.macro_declaration()?);
                } else {
                    let annotations = self.annotations()?;
                    let statement = self.statement()?;
                    if !annotations.is_empty() {
                        let (kind, name) = match &statement.kind {
                            StmtKind::Function(f) => (AnnotationTarget::Function, &f.name),
                            StmtKind::View(view) => {
                                (AnnotationTarget::Function, &view.function.name)
                            }
                            StmtKind::Class(c) if !c.is_struct => {
                                (AnnotationTarget::Class, &c.name)
                            }
                            _ => return Err(self.error("Annotate a function or class.")),
                        };
                        self.attach(annotations, kind, None, name);
                    }
                    statements.push(statement);
                }
                self.finish()?;
            }
            self.annotations.sort_by_key(|site| site.span.start.offset);
            Ok(Program {
                module,
                has_views: self.has_views,
                statements,
                macros,
                annotations: std::mem::take(&mut self.annotations),
                span: Span {
                    end: self.token().span.end,
                    ..start
                },
            })
        })();
        result
            .map(|program| (program, self.layout))
            .map_err(|error| vec![error])
    }

    fn annotations(&mut self) -> Result<Vec<Annotation>> {
        let mut annotations = vec![];
        while self.is("@") {
            self.begin_item();
            let start = self.bump().span;
            let name = self.qualified_name()?;
            let arguments = if self.is("(") {
                self.arguments()?
            } else {
                vec![]
            };
            annotations.push(Annotation {
                name,
                arguments,
                kind: AnnotationTarget::Function,
                owner: None,
                target: String::new(),
                span: self.span_from(&start),
                expansion: None,
            });
            self.end_item();
            self.lines();
        }
        Ok(annotations)
    }

    fn attach(
        &mut self,
        annotations: Vec<Annotation>,
        kind: AnnotationTarget,
        owner: Option<&str>,
        name: &str,
    ) {
        self.annotations
            .extend(annotations.into_iter().map(|annotation| Annotation {
                kind,
                owner: owner.map(str::to_owned),
                target: name.into(),
                ..annotation
            }));
    }

    fn macro_declaration(&mut self) -> Result<MacroDecl> {
        self.begin_item();
        let start = self.token().span.clone();
        let exported = self.eat("export");
        let generates = self.bump().text == "macro";
        let name = self.qualified_name()?;
        let parameters = if self.is("(") {
            self.parameters()?
        } else {
            vec![]
        };
        self.expect("on")?;
        let target = match self.token().text.as_str() {
            "function" => AnnotationTarget::Function,
            "class" => AnnotationTarget::Class,
            "field" => AnnotationTarget::Field,
            "method" => AnnotationTarget::Method,
            _ => return Err(self.error("Specify function, class, field, or method after on.")),
        };
        self.bump();
        let mut template = vec![];
        if generates {
            self.lines();
            self.open()?;
            self.separators();
            let begin = self.at;
            self.in_template = true;
            while !self.is("}") {
                self.begin_item();
                let public = target == AnnotationTarget::Function && self.eat("export");
                self.expect("fn")?;
                if self.function(public, None)?.body.is_none() {
                    return Err(self.error("A generated function needs a body."));
                }
                self.end_item();
                self.finish()?;
            }
            self.in_template = false;
            if self.at == begin {
                return Err(self.error("Use annotation for metadata without a generated function."));
            }
            // Capture tokens, not substrings in comments or string literals.
            let body =
                crate::formatter::format(self.source, &self.tokens[begin..self.at], &self.layout);
            let tokens = crate::lexer::lex(&pear_core::SourceFile::new(&start.file, &body))
                .map_err(|_| self.error("Invalid macro template."))?;
            template = Parser::new(&tokens, &body)
                .template_parts(false)
                .map_err(|e| self.error(e.message))?;
            self.close()?;
        }
        self.end_item();
        Ok(MacroDecl {
            name,
            exported,
            parameters,
            target,
            template,
            span: self.span_from(&start),
        })
    }

    fn template_parts(&mut self, member: bool) -> Result<Vec<TemplatePart>> {
        let mut parts = vec![];
        let mut offset = self.token().span.start.offset;
        let mut depth = 0;
        while !self.end() {
            if self.is("}") && depth == 0 {
                break;
            }
            let token = self.bump();
            match token.text.as_str() {
                "{" => depth += 1,
                "}" => depth -= 1,
                _ => {}
            }
            if token.kind != Kind::Slot {
                continue;
            }
            parts.push(TemplatePart::Text(
                self.source[offset..token.span.start.offset].into(),
            ));
            if token.text == "$each" {
                if member {
                    return Err(self.error("Do not nest $each blocks."));
                }
                self.expect("(")?;
                let annotation = self.qualified_name()?;
                self.expect(")")?;
                self.expect("{")?;
                let body = self.template_parts(true)?;
                self.expect("}")?;
                parts.push(TemplatePart::Each { annotation, body });
            } else if token.text == "$value" && self.is("(") {
                self.expect("(")?;
                let parameter = self.name()?;
                self.expect(")")?;
                parts.push(TemplatePart::MemberValue(parameter));
            } else if matches!(token.text.as_str(), "$members" | "$values") {
                self.expect("(")?;
                let annotation = self.qualified_name()?;
                let parameter = if token.text == "$values" {
                    self.expect(",")?;
                    Some(self.name()?)
                } else {
                    None
                };
                self.expect(")")?;
                parts.push(TemplatePart::Members {
                    annotation,
                    parameter,
                });
            } else {
                parts.push(TemplatePart::Slot(token.text));
            }
            offset = self.tokens[self.at - 1].span.end.offset;
        }
        parts.push(TemplatePart::Text(
            self.source[offset..self.token().span.start.offset].into(),
        ));
        Ok(parts)
    }

    fn block(&mut self) -> Result<Block> {
        self.nested(|parser| {
            parser.lines();
            let start = parser.open()?;
            parser.separators();
            let mut statements = vec![];
            while !parser.is("}") && !parser.end() {
                if parser.in_template && parser.is("$each") {
                    parser.begin_item();
                    parser.bump();
                    parser.expect("(")?;
                    parser.qualified_name()?;
                    parser.expect(")")?;
                    parser.block()?;
                    parser.end_item();
                } else {
                    statements.push(parser.statement()?);
                }
                parser.finish()?;
            }
            parser.close()?;
            Ok(Block {
                statements,
                span: parser.span_from(&start),
            })
        })
    }

    fn in_region<T>(
        &mut self,
        region: Region,
        parse: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let saved = std::mem::replace(&mut self.region, region);
        let result = parse(self);
        self.region = saved;
        result
    }

    fn view_block(&mut self) -> Result<Block> {
        if matches!(self.region, Region::Action | Region::Condition) {
            return Err(self.child_position_error());
        }
        self.has_views |= !self.in_template;
        self.in_region(Region::View, Self::block)
    }

    fn child_position_error(&self) -> Diagnostic {
        Diagnostic::error(
            "P614",
            "Put the call and its child block in a separate statement inside a view, not in an action or condition.",
            self.token().span.clone(),
        )
    }

    fn call_statement(&mut self, value: Expr) -> Result<StmtKind> {
        if self.is("{") && matches!(value.kind, ExprKind::Call { .. }) {
            if self.region != Region::View {
                return Err(self.child_position_error());
            }
            Ok(StmtKind::Widget {
                call: value,
                children: self.block()?,
            })
        } else {
            Ok(StmtKind::Expression(value))
        }
    }

    fn begins_declaration(&self, keyword: &str) -> bool {
        let at = self.at + usize::from(self.is("cached"));
        self.tokens.get(at).is_some_and(|t| t.text == keyword)
            && self
                .tokens
                .get(at + 1)
                .is_some_and(|t| t.kind == Kind::Word && !reserved(&t.text))
            && self
                .tokens
                .get(at + 2)
                .is_some_and(|t| matches!(t.text.as_str(), "(" | "["))
    }

    fn view_keyword(&mut self, word: &str) -> bool {
        if !self.is(word) {
            return false;
        }
        let token = self.bump();
        self.layout.view_keywords.insert(token.span.start.offset);
        true
    }

    fn statement(&mut self) -> Result<Stmt> {
        self.begin_item();
        let start = self.token().span.clone();
        let exported = self.eat("export");
        let kind = match self.token().text.as_str() {
            "view" | "cached" if self.begins_declaration("view") => {
                let cached = self.view_keyword("cached");
                self.view_keyword("view");
                let name_start = self.token().span.clone();
                let name = self.name()?;
                let type_parameters = self.type_parameters()?;
                let parameters = self.parameters()?;
                if self.is("->") {
                    return Err(Diagnostic::error(
                        "P611",
                        "Views build UI. Remove the return type.",
                        self.token().span.clone(),
                    ));
                }
                let uses = self.uses_clause()?;
                let body = Some(self.view_block()?);
                StmtKind::View(ViewDecl {
                    function: FunctionDecl {
                        name,
                        parameters,
                        type_parameters,
                        uses,
                        body,
                        exported,
                        return_type: None,
                        fails: vec![],
                        span: self.span_from(&name_start),
                    },
                    cached,
                })
            }
            "fn" if exported
                || !self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|token| token.text == "(") =>
            {
                self.bump();
                StmtKind::Function(self.function(exported, None)?)
            }
            "type" => {
                self.bump();
                let name = self.name()?;
                let type_parameters = self.type_parameters()?;
                self.expect("=")?;
                self.lines();
                let target = self.type_expr(true)?;
                StmtKind::Type(TypeDecl {
                    name,
                    target,
                    exported,
                    type_parameters,
                })
            }
            "class" => {
                self.bump();
                StmtKind::Class(self.class(exported)?)
            }
            "struct" if self.begins_declaration("struct") => {
                self.bump();
                StmtKind::Class(self.struct_decl(exported)?)
            }
            "prototype" => {
                self.bump();
                let target = self.type_expr(false)?;
                if self.eat("=") {
                    if !target.arguments.is_empty() {
                        return Err(self.error("A value prototype needs a plain name."));
                    }
                    self.lines();
                    StmtKind::ValuePrototype {
                        name: target.name,
                        value: self.expr(0)?,
                        exported,
                    }
                } else {
                    self.lines();
                    self.open()?;
                    self.separators();
                    let mut methods = vec![];
                    while !self.is("}") && !self.end() {
                        self.begin_item();
                        self.expect("fn")?;
                        methods.push(self.function(false, None)?);
                        self.end_item();
                        self.finish()?;
                    }
                    self.close()?;
                    StmtKind::TypePrototype {
                        target,
                        methods,
                        exported,
                    }
                }
            }
            "effect" => {
                self.bump();
                let name = self.name()?;
                self.lines();
                self.open()?;
                self.separators();
                let mut operations = vec![];
                while !self.is("}") && !self.end() {
                    self.begin_item();
                    self.expect("fn")?;
                    let operation =
                        self.in_region(Region::Condition, |p| p.function(false, None))?;
                    if operation.body.is_some() {
                        return Err(self.error("An effect operation must not have a body."));
                    }
                    operations.push(operation);
                    self.end_item();
                    self.finish()?;
                }
                self.close()?;
                StmtKind::Effect(EffectDecl {
                    name,
                    operations,
                    exported,
                })
            }
            "state" => {
                self.bump();
                StmtKind::State(self.state(exported)?)
            }
            _ if exported => {
                return Err(self.error(
                    "Export a function, view, type, class, struct, prototype, effect, or state.",
                ));
            }
            "model" => {
                self.bump();
                StmtKind::Model(self.model()?)
            }
            "#" if self.depth == 0 => {
                self.bump();
                self.expect("runtime")?;
                self.expect(".")?;
                self.expect("bindings")?;
                self.expect(".")?;
                let module = format!("pear.runtime.{}", self.name()?);
                let alias = if self.eat("as") {
                    self.name()?
                } else {
                    "runtime".into()
                };
                StmtKind::Import(Import {
                    module,
                    alias: Some(alias),
                    names: vec![],
                    runtime_binding: true,
                })
            }
            "import" => {
                self.bump();
                let module = self.qualified_name()?;
                let mut names = vec![];
                let mut alias = None;
                if self.eat(".") {
                    self.expect("{")?;
                    names = self.name_list("}")?;
                    if names.is_empty() {
                        return Err(self.error("A named import must select at least one name."));
                    }
                } else if self.eat("as") {
                    alias = Some(self.name()?);
                }
                StmtKind::Import(Import {
                    module,
                    alias,
                    names,
                    runtime_binding: false,
                })
            }
            "let" | "var" => {
                let mutable = self.bump().text == "var";
                let pattern = self.pattern()?;
                let annotation = if self.eat(":") {
                    Some(self.type_expr(true)?)
                } else {
                    None
                };
                self.expect("=")?;
                self.lines();
                StmtKind::Binding {
                    pattern,
                    value: self.expr(0)?,
                    annotation,
                    mutable,
                }
            }
            "return" => {
                self.bump();
                let value = if self.end()
                    || self.is("}")
                    || self.is(";")
                    || self.token().kind == Kind::Newline
                {
                    None
                } else {
                    Some(self.expr(0)?)
                };
                StmtKind::Return(value)
            }
            "if" => {
                self.bump();
                let (condition, then_block, else_block) = self.if_parts()?;
                StmtKind::If {
                    condition,
                    then_block,
                    else_block,
                }
            }
            "repeat" | "while" => {
                let keyword = self.bump().text;
                let condition = self.before_block_expr()?;
                let body = self.block()?;
                if keyword == "repeat" {
                    StmtKind::Repeat {
                        count: condition,
                        body,
                    }
                } else {
                    StmtKind::While { condition, body }
                }
            }
            "for" => {
                self.bump();
                let item_at = self.at;
                let pattern = self.pattern()?;
                let item_is_name =
                    self.at == item_at + 1 && matches!(pattern.kind, PatternKind::Name(_));
                let index = self.view_keyword("at").then(|| self.name()).transpose()?;
                self.expect("in")?;
                let mutable = self.eat("mut");
                let iterable = self.before_block_expr()?;
                let key = if self.view_keyword("by") {
                    self.layout
                        .space_after
                        .insert(self.tokens[self.at - 1].span.end.offset);
                    Some(self.before_block_expr()?)
                } else {
                    None
                };
                if mutable || index.is_some() || key.is_some() {
                    if self.region != Region::View {
                        return Err(Diagnostic::error(
                            "P616",
                            "Use `at`, `mut`, or `by` in a view loop only.",
                            self.span_from(&start),
                        ));
                    }
                    if !item_is_name {
                        return Err(Diagnostic::error(
                            "P616",
                            "Use a single item name in a view loop.",
                            pattern.span,
                        ));
                    }
                    StmtKind::ViewFor {
                        item: self.tokens[item_at].text.clone(),
                        index,
                        mutable,
                        iterable,
                        key,
                        body: self.block()?,
                    }
                } else {
                    StmtKind::For {
                        pattern,
                        iterable,
                        body: self.block()?,
                    }
                }
            }
            "break" => {
                self.bump();
                StmtKind::Break
            }
            "continue" => {
                self.bump();
                StmtKind::Continue
            }
            "scope" => {
                self.bump();
                StmtKind::Scope(self.block()?)
            }
            "provide" => {
                self.bump();
                let effect = self.qualified_name()?;
                self.expect("=")?;
                self.lines();
                let provider = self.before_block_expr()?;
                StmtKind::Provide {
                    effect,
                    provider,
                    body: self.block()?,
                }
            }
            _ => {
                let target = self.expr(0)?;
                if ["=", "+=", "-=", "*=", "/=", "%="].contains(&self.token().text.as_str()) {
                    let operator = self.bump().text;
                    if !assignable(&target) {
                        return Err(Diagnostic::error(
                            "P003",
                            "Assign to a name, field, index, or tuple of targets.",
                            target.span,
                        ));
                    }
                    self.lines();
                    StmtKind::Assignment {
                        target,
                        value: self.expr(0)?,
                        operator,
                    }
                } else {
                    self.call_statement(target)?
                }
            }
        };
        let span = self.span_from(&start);
        self.end_item();
        Ok(Stmt::new(kind, span))
    }

    fn type_parameters(&mut self) -> Result<Vec<String>> {
        if self.eat("[") {
            self.name_list("]")
        } else {
            Ok(vec![])
        }
    }

    fn name_list(&mut self, close: &str) -> Result<Vec<String>> {
        let mut names = vec![];
        self.lines();
        while !self.is(close) {
            names.push(self.name()?);
            self.lines();
            if !self.eat(",") {
                break;
            }
            self.lines();
        }
        self.expect(close)?;
        Ok(names)
    }

    fn type_expr(&mut self, refinement: bool) -> Result<TypeExpr> {
        self.nested(|parser| {
            parser.lines();
            let start = parser.token().span.clone();
            if parser.eat("fn") {
                parser.expect("(")?;
                parser.lines();
                let mut parameters = vec![];
                while !parser.is(")") {
                    parameters.push((parser.mode(), parser.type_expr(false)?));
                    parser.lines();
                    if !parser.eat(",") {
                        break;
                    }
                    parser.lines();
                }
                parser.expect(")")?;
                parser.expect("->")?;
                let returns = parser.type_expr(false)?;
                let uses = parser
                    .eat("uses")
                    .then(|| parser.qualified_name())
                    .transpose()?;
                let fails = parser
                    .eat("fails")
                    .then(|| parser.type_expr(false))
                    .transpose()?;
                return Ok(TypeExpr {
                    function: Some(Box::new(FunctionTypeExpr {
                        parameters,
                        returns,
                        uses,
                        fails,
                    })),
                    span: parser.span_from(&start),
                    ..TypeExpr::named("fn")
                });
            }
            let mut arguments = vec![];
            let name = if parser.eat("(") {
                arguments = parser.type_list(")")?;
                "Tuple".into()
            } else {
                parser.qualified_name()?
            };
            if parser.eat("[") {
                arguments = parser.type_list("]")?;
            }
            let refinement = if refinement && parser.eat("{") {
                parser.lines();
                let predicate = parser.in_region(Region::Condition, |p| p.expr(0))?;
                parser.lines();
                parser.expect("}")?;
                Some(Box::new(predicate))
            } else {
                None
            };
            Ok(TypeExpr {
                name,
                arguments,
                function: None,
                refinement,
                span: parser.span_from(&start),
            })
        })
    }

    fn type_list(&mut self, close: &str) -> Result<Vec<TypeExpr>> {
        let mut types = vec![];
        self.lines();
        while !self.is(close) {
            types.push(self.type_expr(true)?);
            self.lines();
            if !self.eat(",") {
                break;
            }
            self.lines();
        }
        self.expect(close)?;
        Ok(types)
    }

    fn mode(&mut self) -> Ownership {
        if self.eat("mut") {
            Ownership::Mut
        } else if self.eat("take") {
            Ownership::Take
        } else {
            self.eat("ref");
            Ownership::Ref
        }
    }

    fn parameters(&mut self) -> Result<Vec<Parameter>> {
        self.parameter_list(false)
    }

    fn parameter_list(&mut self, struct_fields: bool) -> Result<Vec<Parameter>> {
        self.expect("(")?;
        self.lines();
        let mut parameters = vec![];
        while !self.is(")") {
            let start = self.token().span.clone();
            if struct_fields && matches!(self.token().text.as_str(), "ref" | "mut" | "take") {
                return Err(self.error("Declare a struct field without an ownership modifier."));
            }
            let mode = self.mode();
            let name = self.name()?;
            let annotation = if self.eat(":") {
                Some(self.type_expr(true)?)
            } else if struct_fields {
                return Err(self.error("Specify a type for each struct field."));
            } else {
                None
            };
            let default = if self.eat("=") {
                self.lines();
                Some(self.expr(0)?)
            } else {
                None
            };
            parameters.push(Parameter {
                name,
                mode,
                annotation,
                default,
                span: self.span_from(&start),
            });
            self.lines();
            if !self.eat(",") {
                break;
            }
            self.lines();
        }
        self.expect(")")?;
        Ok(parameters)
    }

    fn function(&mut self, exported: bool, special: Option<&str>) -> Result<FunctionDecl> {
        let start = self.tokens[self.at - 1].span.clone();
        let name = if let Some(name) = special {
            name.into()
        } else {
            self.name()?
        };
        let type_parameters = self.type_parameters()?;
        let parameters = self.parameters()?;
        let return_type = if self.eat("->") {
            Some(self.type_expr(false)?)
        } else {
            None
        };
        let uses = self.uses_clause()?;
        let mut fails = vec![];
        if self.eat("fails") {
            loop {
                fails.push(self.type_expr(false)?);
                if !self.eat(",") {
                    break;
                }
            }
        }
        let saved = self.at;
        self.lines();
        let body = if self.is("{") {
            Some(self.in_region(Region::Code, Self::block)?)
        } else {
            self.at = saved;
            None
        };
        Ok(FunctionDecl {
            name,
            parameters,
            body,
            return_type,
            uses,
            fails,
            exported,
            type_parameters,
            span: self.span_from(&start),
        })
    }

    fn uses_clause(&mut self) -> Result<Vec<String>> {
        let mut uses = vec![];
        if self.eat("uses") {
            loop {
                self.lines();
                uses.push(self.qualified_name()?);
                if !self.eat(",") {
                    break;
                }
            }
        }
        Ok(uses)
    }

    fn struct_decl(&mut self, exported: bool) -> Result<ClassDecl> {
        let start = self.token().span.clone();
        let name = self.name()?;
        let parameters = self.parameter_list(true)?;
        let end = self.at;
        self.lines();
        if self.is("{") {
            return Err(self.error("A struct declaration must not have a body."));
        }
        self.at = end;
        Ok(ClassDecl {
            name,
            is_struct: true,
            exported,
            type_parameters: vec![],
            fields: vec![],
            methods: vec![],
            constructor: Some(FunctionDecl {
                name: "construct".into(),
                parameters,
                body: None,
                return_type: None,
                uses: vec![],
                fails: vec![],
                exported: false,
                type_parameters: vec![],
                span: self.span_from(&start),
            }),
            destructor: None,
        })
    }

    fn class(&mut self, exported: bool) -> Result<ClassDecl> {
        let name = self.name()?;
        let type_parameters = self.type_parameters()?;
        self.lines();
        self.open()?;
        self.separators();
        let mut class = ClassDecl {
            name,
            is_struct: false,
            type_parameters,
            exported,
            fields: vec![],
            methods: vec![],
            constructor: None,
            destructor: None,
        };
        while !self.is("}") && !self.end() {
            let annotations = self.annotations()?;
            if !annotations.is_empty() && self.depth != 0 {
                return Err(self.error("Annotate members of a top-level class only."));
            }
            self.begin_item();
            let start = self.token().span.clone();
            if !annotations.is_empty()
                && !matches!(self.token().text.as_str(), "fn" | "let" | "var")
            {
                return Err(self.error("Annotate a field or method."));
            }
            match self.bump().text.as_str() {
                "construct" => {
                    if class.constructor.is_some() {
                        return Err(self.error("Declare only one constructor."));
                    }
                    class.constructor = Some(self.function(false, Some("construct"))?);
                }
                "destruct" => {
                    if class.destructor.is_some() {
                        return Err(self.error("Declare only one destructor."));
                    }
                    class.destructor = Some(self.function(false, Some("destruct"))?);
                }
                "fn" => {
                    let method = self.function(false, None)?;
                    self.attach(
                        annotations,
                        AnnotationTarget::Method,
                        Some(&class.name),
                        &method.name,
                    );
                    class.methods.push(method);
                }
                keyword @ ("let" | "var") => {
                    let name = self.name()?;
                    self.attach(
                        annotations,
                        AnnotationTarget::Field,
                        Some(&class.name),
                        &name,
                    );
                    self.expect(":")?;
                    let annotation = self.type_expr(true)?;
                    let default = if self.eat("=") {
                        self.lines();
                        Some(self.expr(0)?)
                    } else {
                        None
                    };
                    class.fields.push(FieldDecl {
                        name,
                        annotation,
                        default,
                        mutable: keyword == "var",
                        span: self.span_from(&start),
                    });
                }
                _ => {
                    return Err(Diagnostic::error(
                        "P002",
                        "Expected a field, method, constructor, or destructor.",
                        start,
                    ));
                }
            }
            self.end_item();
            self.finish()?;
        }
        self.close()?;
        Ok(class)
    }

    fn state_target(&mut self) -> Result<StateTarget> {
        let name = self.name()?;
        let arguments = if self.eat("(") {
            self.in_region(Region::Condition, |p| p.expressions(")"))?
        } else {
            vec![]
        };
        Ok(StateTarget { name, arguments })
    }

    fn state(&mut self, exported: bool) -> Result<StateDecl> {
        let name = self.name()?;
        self.lines();
        self.open()?;
        self.separators();
        self.begin_item();
        self.expect("start")?;
        let start = self.state_target()?;
        self.end_item();
        self.finish()?;
        let mut transitions = vec![];
        while !self.is("}") && !self.end() {
            self.begin_item();
            let span = self.token().span.clone();
            let source_name = self.name()?;
            let bindings = if self.eat("(") {
                self.name_list(")")?
            } else {
                vec![]
            };
            self.expect("on")?;
            let event = self.name()?;
            let parameters = if self.is("(") {
                self.in_region(Region::Condition, Self::parameters)?
            } else {
                vec![]
            };
            let guard = if self.eat("if") {
                Some(self.in_region(Region::Condition, |p| p.expr(0))?)
            } else {
                None
            };
            self.expect("->")?;
            let target = self.state_target()?;
            transitions.push(Transition {
                source: StatePattern {
                    name: source_name,
                    bindings,
                },
                event,
                parameters,
                target,
                guard,
                span: self.span_from(&span),
            });
            self.end_item();
            self.finish()?;
        }
        self.close()?;
        Ok(StateDecl {
            name,
            start,
            transitions,
            exported,
        })
    }

    fn model(&mut self) -> Result<ModelDecl> {
        let name = self.name()?;
        self.expect("for")?;
        let state = self.qualified_name()?;
        self.lines();
        self.open()?;
        self.separators();
        let mut properties = vec![];
        while !self.is("}") && !self.end() {
            self.begin_item();
            let start = self.token().span.clone();
            let kind = self.expect("always")?.text;
            let predicate = self.in_region(Region::Condition, |p| p.expr(0))?;
            properties.push(ModelProperty {
                predicate,
                kind,
                span: self.span_from(&start),
            });
            self.end_item();
            self.finish()?;
        }
        self.close()?;
        if properties.is_empty() {
            return Err(self.error("A model needs at least one always property."));
        }
        Ok(ModelDecl {
            name,
            state,
            properties,
            required: true,
        })
    }

    fn if_parts(&mut self) -> Result<(Expr, Block, Option<Block>)> {
        let condition = self.before_block_expr()?;
        let then_block = self.block()?;
        let saved = self.at;
        self.lines();
        let else_block = if self.eat("else") {
            self.lines();
            if self.eat("if") {
                let start = self.tokens[self.at - 1].span.clone();
                let (condition, then_block, else_block) = self.nested(Self::if_parts)?;
                let span = self.span_from(&start);
                Some(Block {
                    statements: vec![Stmt::new(
                        StmtKind::If {
                            condition,
                            then_block,
                            else_block,
                        },
                        span.clone(),
                    )],
                    span,
                })
            } else {
                Some(self.block()?)
            }
        } else {
            self.at = saved;
            None
        };
        Ok((condition, then_block, else_block))
    }

    fn pattern(&mut self) -> Result<Pattern> {
        self.nested(|parser| {
            let start = parser.token().span.clone();
            let kind = if parser.eat("_") {
                PatternKind::Wildcard
            } else if parser.eat("(") {
                let patterns = parser.patterns(")")?;
                if patterns.is_empty() {
                    PatternKind::Literal(Literal::Unit)
                } else {
                    PatternKind::Tuple(patterns)
                }
            } else if parser.is("-")
                || matches!(parser.token().kind, Kind::Number | Kind::String(_))
                || parser.is("true")
                || parser.is("false")
            {
                PatternKind::Literal(parser.literal()?)
            } else {
                let name = parser.qualified_name()?;
                if parser.eat("(") {
                    PatternKind::Variant {
                        name,
                        arguments: parser.patterns(")")?,
                    }
                } else {
                    PatternKind::Name(name)
                }
            };
            Ok(Pattern {
                kind,
                span: parser.span_from(&start),
            })
        })
    }

    fn patterns(&mut self, close: &str) -> Result<Vec<Pattern>> {
        let mut patterns = vec![];
        self.lines();
        while !self.is(close) {
            patterns.push(self.pattern()?);
            self.lines();
            if !self.eat(",") {
                break;
            }
            self.lines();
        }
        self.expect(close)?;
        Ok(patterns)
    }

    fn literal(&mut self) -> Result<Literal> {
        let negative = self.eat("-");
        let token = self.bump();
        let literal = match token.kind {
            Kind::String(value) if !negative => Literal::String(value),
            Kind::Word if !negative && token.text == "true" => Literal::Bool(true),
            Kind::Word if !negative && token.text == "false" => Literal::Bool(false),
            Kind::Number => {
                let text = decimal(&token.text);
                let text = if negative { format!("-{text}") } else { text };
                if text.contains(['.', 'e', 'E']) {
                    let number = text.parse::<f64>().ok().filter(|number| number.is_finite());
                    Literal::Float(number.ok_or_else(|| {
                        Diagnostic::error(
                            "P004",
                            "This Float literal is not finite or valid.",
                            token.span.clone(),
                        )
                    })?)
                } else if let Some(natural) = text.strip_suffix('n') {
                    Literal::Nat(natural.parse().map_err(|_| {
                        Diagnostic::error(
                            "P004",
                            "This Nat literal is outside 0 to 18446744073709551615.",
                            token.span.clone(),
                        )
                    })?)
                } else if let Ok(number) = text.parse::<i64>() {
                    Literal::Int(number)
                } else {
                    Literal::Nat(text.parse().map_err(|_| {
                        Diagnostic::error(
                            "P004",
                            "This integer literal is outside the Int and Nat ranges.",
                            token.span.clone(),
                        )
                    })?)
                }
            }
            _ => return Err(Diagnostic::error("P002", "Expected a literal.", token.span)),
        };
        Ok(literal)
    }

    fn expr(&mut self, minimum: u8) -> Result<Expr> {
        self.nested(|parser| parser.expression(minimum, false))
    }

    // `if view { ... }` uses the existing identifier as its condition. The
    // brace is a delimiter here but not inside an argument or parentheses.
    fn before_block_expr(&mut self) -> Result<Expr> {
        self.in_region(Region::Condition, |p| p.nested(|p| p.expression(0, true)))
    }

    fn expression(&mut self, minimum: u8, before_block: bool) -> Result<Expr> {
        let mut left = self.prefix(before_block)?;
        let mut comparison = false;
        let mut operations = 0;
        loop {
            if minimum <= 11 {
                if let Some(postfix) = self.postfix(&left)? {
                    left = postfix;
                    comparison = false;
                    operations += 1;
                    if operations > 128 {
                        return Err(self.error(
                            "An expression can contain at most 128 consecutive operations.",
                        ));
                    }
                    continue;
                }
            }
            let operator = self.token().text.clone();
            let Some((precedence, right_associative)) = precedence(&operator) else {
                break;
            };
            if precedence < minimum {
                break;
            }
            self.bump();
            operations += 1;
            if operations > 128 {
                return Err(
                    self.error("An expression can contain at most 128 consecutive operations.")
                );
            }
            self.lines();
            let minimum = if right_associative {
                precedence
            } else {
                precedence + 1
            };
            let right = self.nested(|p| p.expression(minimum, before_block))?;
            let span = Span {
                end: right.span.end,
                ..left.span.clone()
            };
            if precedence == 4 {
                let (mut operands, mut operators) = match left.kind {
                    ExprKind::CompareChain {
                        operands,
                        operators,
                    } if comparison => (operands, operators),
                    _ => (vec![left], vec![]),
                };
                operands.push(right);
                operators.push(operator);
                left = Expr::new(
                    ExprKind::CompareChain {
                        operands,
                        operators,
                    },
                    span,
                );
                comparison = true;
            } else {
                let operator = match operator.as_str() {
                    "&&" => "and".into(),
                    "||" => "or".into(),
                    _ => operator,
                };
                left = Expr::new(
                    ExprKind::Binary {
                        left: Box::new(left),
                        operator,
                        right: Box::new(right),
                    },
                    span,
                );
                comparison = false;
            }
        }
        Ok(left)
    }

    fn async_prefix(&self) -> bool {
        let Some(next) = self.tokens.get(self.at + 1) else {
            return false;
        };
        match next.kind {
            Kind::Word => {
                precedence(&next.text).is_none() && !matches!(next.text.as_str(), "as" | "with")
            }
            Kind::Number | Kind::String(_) | Kind::Slot => true,
            Kind::Symbol if matches!(next.text.as_str(), "(" | "[") => {
                next.span.start.offset > self.token().span.end.offset
                    && self.async_receiver_call(next)
            }
            _ => false,
        }
    }

    // `async (x)` and `async [T](x)` still call a function named async.
    // A separate call after a grouped callee or receiver starts a task.
    fn async_receiver_call(&self, open: &Token) -> bool {
        let mut tokens = self.tokens[self.at + 2..].iter();
        let mut depth = 1;
        let mut receiver = open.text == "(";
        while let Some(token) = tokens.next() {
            match token.text.as_str() {
                "(" if depth == 0 => return receiver,
                "." if depth == 0 => {
                    tokens.next();
                    receiver = true;
                }
                "[" if depth == 0 => {
                    depth = 1;
                    receiver = true;
                }
                _ if depth == 0 => break,
                "(" | "[" => depth += 1,
                ")" | "]" => depth -= 1,
                _ => {}
            }
        }
        false
    }

    fn prefix(&mut self, before_block: bool) -> Result<Expr> {
        let start = self.token().span.clone();
        let kind = match self.token().text.as_str() {
            "async" if self.async_prefix() => {
                self.bump();
                if self.is("fn") {
                    return Err(Diagnostic::error(
                        "P002",
                        "Put `async` before a call, not a function declaration. Use `async work()`.",
                        start,
                    ));
                }
                self.layout.async_keywords.insert(start.start.offset);
                self.layout.space_after.insert(start.end.offset);
                ExprKind::Async(Box::new(self.nested(|p| p.expression(9, before_block))?))
            }
            "try" | "spawn" | "await" => {
                let keyword = self.bump().text;
                self.lines();
                let operand = Box::new(self.nested(|p| p.expression(9, before_block))?);
                match keyword.as_str() {
                    "try" => ExprKind::Try(operand),
                    "spawn" => ExprKind::Spawn(operand),
                    _ => ExprKind::Await(operand),
                }
            }
            "-" if self.tokens.get(self.at + 1).is_some_and(|token| {
                token.kind == Kind::Number
                    && decimal(&token.text)
                        .parse::<u64>()
                        .is_ok_and(|number| number > i64::MAX as u64)
            }) =>
            {
                ExprKind::Literal(self.literal()?)
            }
            "-" | "+" | "not" | "!" => {
                let operator = self.bump();
                if operator.text != "not" {
                    self.layout.tight_after.insert(operator.span.end.offset);
                }
                self.lines();
                let minimum = if operator.text == "not" || operator.text == "!" {
                    4
                } else {
                    8
                };
                ExprKind::Unary {
                    operator: if operator.text == "!" {
                        "not".into()
                    } else {
                        operator.text
                    },
                    operand: Box::new(self.nested(|p| p.expression(minimum, before_block))?),
                }
            }
            "true" | "false" => ExprKind::Literal(self.literal()?),
            "view"
                if !before_block && self.tokens.get(self.at + 1).is_some_and(|t| t.text == "{") =>
            {
                self.view_keyword("view");
                ExprKind::ViewBlock(self.view_block()?)
            }
            "fn" => {
                self.bump();
                let parameters = self.parameters()?;
                let return_type = if self.eat("->") {
                    Some(self.type_expr(false)?)
                } else {
                    None
                };
                ExprKind::Lambda {
                    parameters,
                    return_type,
                    body: self.in_region(
                        if self.region == Region::Code {
                            Region::Code
                        } else {
                            Region::Action
                        },
                        Self::block,
                    )?,
                }
            }
            "if" => {
                self.bump();
                let (condition, then_block, else_block) = self.if_parts()?;
                ExprKind::If {
                    condition: Box::new(condition),
                    then_block,
                    else_block,
                }
            }
            "match" => {
                self.bump();
                let value = self.before_block_expr()?;
                self.lines();
                self.open()?;
                self.separators();
                let mut arms = vec![];
                while !self.is("}") && !self.end() {
                    self.begin_item();
                    let start = self.token().span.clone();
                    let pattern = self.pattern()?;
                    let guard = if self.eat("if") {
                        Some(self.in_region(Region::Condition, |p| p.expr(0))?)
                    } else {
                        None
                    };
                    self.expect("=>")?;
                    self.lines();
                    let body = if self.is("{") {
                        self.block()?
                    } else {
                        let value = self.expr(0)?;
                        let start = value.span.clone();
                        let kind = self.call_statement(value)?;
                        let span = self.span_from(&start);
                        Block {
                            statements: vec![Stmt::new(kind, span.clone())],
                            span,
                        }
                    };
                    arms.push(MatchArm {
                        pattern,
                        body,
                        guard,
                        span: self.span_from(&start),
                    });
                    self.end_item();
                    if self.eat(",") {
                        self.separators();
                    } else {
                        self.finish()?;
                    }
                }
                self.close()?;
                if arms.is_empty() {
                    return Err(self.error("A match needs at least one arm."));
                }
                ExprKind::Match {
                    value: Box::new(value),
                    arms,
                }
            }
            "(" => {
                self.bump();
                self.lines();
                if self.eat(")") {
                    ExprKind::Literal(Literal::Unit)
                } else {
                    let value = self.expr(0)?;
                    self.lines();
                    if self.eat(",") {
                        let mut values = vec![value];
                        values.extend(self.expressions(")")?);
                        ExprKind::Tuple(values)
                    } else {
                        self.expect(")")?;
                        return Ok(Expr {
                            span: self.span_from(&start),
                            ..value
                        });
                    }
                }
            }
            "[" => {
                self.bump();
                ExprKind::List(self.expressions("]")?)
            }
            "set"
                if self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|token| token.text == "{") =>
            {
                self.bump();
                self.expect("{")?;
                ExprKind::Set(self.expressions("}")?)
            }
            "{" => {
                let detached_call = self.at > 0
                    && self.tokens[..self.at]
                        .iter()
                        .rev()
                        .find(|t| t.kind != Kind::Newline)
                        .is_some_and(|t| t.text == ")" || t.text == "}");
                self.bump();
                self.lines();
                let mut entries = vec![];
                while !self.is("}") {
                    let key = self.expr(0)?;
                    if detached_call && !self.is(":") && matches!(key.kind, ExprKind::Call { .. }) {
                        return Err(self.error("Put the opening brace of a child block on the same line as its call, inside a view. For a map, use key: value."));
                    }
                    self.expect(":")?;
                    self.lines();
                    entries.push((key, self.expr(0)?));
                    self.lines();
                    if !self.eat(",") {
                        break;
                    }
                    self.lines();
                }
                self.expect("}")?;
                ExprKind::Map(entries)
            }
            _ => match self.token().kind {
                Kind::Number | Kind::String(_) => ExprKind::Literal(self.literal()?),
                _ => ExprKind::Name(self.name()?),
            },
        };
        Ok(Expr::new(kind, self.span_from(&start)))
    }

    fn expressions(&mut self, close: &str) -> Result<Vec<Expr>> {
        let mut values = vec![];
        self.lines();
        while !self.is(close) {
            values.push(self.expr(0)?);
            self.lines();
            if !self.eat(",") {
                break;
            }
            self.lines();
        }
        self.expect(close)?;
        Ok(values)
    }

    fn arguments(&mut self) -> Result<Vec<Argument>> {
        self.expect("(")?;
        self.lines();
        let mut arguments = vec![];
        while !self.is(")") {
            let label = if self.token().kind == Kind::Word
                && self
                    .tokens
                    .get(self.at + 1)
                    .is_some_and(|token| token.text == ":")
            {
                let name = self.name()?;
                self.bump();
                Some(name)
            } else {
                None
            };
            let mode = self.mode();
            self.lines();
            arguments.push(Argument {
                label,
                mode,
                value: self.expr(0)?,
            });
            self.lines();
            if !self.eat(",") {
                break;
            }
            self.lines();
        }
        self.expect(")")?;
        Ok(arguments)
    }

    fn postfix(&mut self, value: &Expr) -> Result<Option<Expr>> {
        let kind = match self.token().text.as_str() {
            "(" => ExprKind::Call {
                callee: Box::new(value.clone()),
                arguments: self.arguments()?,
                type_arguments: vec![],
            },
            "." => {
                self.bump();
                ExprKind::Member {
                    value: Box::new(value.clone()),
                    name: self.name()?,
                }
            }
            "[" => {
                // `callee[Type](...)` is a generic call; other brackets are indexing.
                let saved = self.at;
                self.bump();
                let types = self.type_list("]");
                match types {
                    Ok(type_arguments) if self.is("(") => ExprKind::Call {
                        callee: Box::new(value.clone()),
                        arguments: self.arguments()?,
                        type_arguments,
                    },
                    _ => {
                        self.at = saved + 1;
                        self.lines();
                        let index = self.expr(0)?;
                        self.lines();
                        self.expect("]")?;
                        ExprKind::Index {
                            value: Box::new(value.clone()),
                            index: Box::new(index),
                        }
                    }
                }
            }
            "with" => {
                self.bump();
                self.lines();
                self.expect("{")?;
                self.lines();
                let mut fields = vec![];
                while !self.is("}") {
                    let name = self.name()?;
                    self.expect(":")?;
                    self.lines();
                    fields.push((name, self.expr(0)?));
                    self.lines();
                    if !self.eat(",") {
                        break;
                    }
                    self.lines();
                }
                self.expect("}")?;
                ExprKind::With {
                    value: Box::new(value.clone()),
                    fields,
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(Expr::new(kind, self.span_from(&value.span))))
    }
}

fn precedence(operator: &str) -> Option<(u8, bool)> {
    Some(match operator {
        "implies" => (1, true),
        "or" | "||" => (2, false),
        "and" | "&&" => (3, false),
        "==" | "!=" | "<" | "<=" | ">" | ">=" | "in" => (4, false),
        "+" | "-" => (6, false),
        "*" | "/" | "%" => (7, false),
        "**" => (8, true),
        _ => return None,
    })
}

fn assignable(value: &Expr) -> bool {
    match &value.kind {
        ExprKind::Name(_) | ExprKind::Member { .. } | ExprKind::Index { .. } => true,
        ExprKind::Tuple(values) => !values.is_empty() && values.iter().all(assignable),
        _ => false,
    }
}

fn reserved(name: &str) -> bool {
    [
        "module",
        "import",
        "as",
        "export",
        "fn",
        "class",
        "construct",
        "destruct",
        "type",
        "prototype",
        "let",
        "var",
        "return",
        "if",
        "else",
        "while",
        "repeat",
        "for",
        "in",
        "break",
        "continue",
        "effect",
        "uses",
        "fails",
        "provide",
        "scope",
        "spawn",
        "await",
        "try",
        "ref",
        "mut",
        "take",
        "match",
        "state",
        "start",
        "on",
        "model",
        "always",
        "implies",
        "and",
        "or",
        "not",
        "true",
        "false",
    ]
    .contains(&name)
}

/// Remove separators and rewrite a hexadecimal token in base 10.
fn decimal(text: &str) -> String {
    let text = text.replace('_', "");
    let Some(digits) = text.strip_prefix("0x") else {
        return text;
    };
    let (digits, suffix) = digits
        .strip_suffix('n')
        .map_or((digits, ""), |digits| (digits, "n"));
    // Saturation stays outside the Nat range, so the caller still reports it.
    let value = u128::from_str_radix(digits, 16).unwrap_or(u128::MAX);
    format!("{value}{suffix}")
}
