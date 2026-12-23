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
}

pub(crate) struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
    layout: Layout,
}

impl Parser {
    pub fn new(tokens: &[Token]) -> Self {
        Self {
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
        } else {
            Err(self.error(format!("Expected {text}.")))
        }
    }

    fn name(&mut self) -> Result<String> {
        if self.token().kind == Kind::Word && !reserved(&self.token().text) {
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
            while !self.end() {
                statements.push(self.statement()?);
                self.finish()?;
            }
            Ok(Program {
                module,
                statements,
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

    fn block(&mut self) -> Result<Block> {
        self.nested(|parser| {
            parser.lines();
            let start = parser.open()?;
            parser.separators();
            let mut statements = vec![];
            while !parser.is("}") && !parser.end() {
                statements.push(parser.statement()?);
                parser.finish()?;
            }
            parser.close()?;
            Ok(Block {
                statements,
                span: parser.span_from(&start),
            })
        })
    }

    fn statement(&mut self) -> Result<Stmt> {
        self.begin_item();
        let start = self.token().span.clone();
        let exported = self.eat("export");
        let kind = match self.token().text.as_str() {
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
                    let operation = self.function(false, None)?;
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
                return Err(
                    self.error("Export a function, type, class, prototype, effect, or state.")
                );
            }
            "model" => {
                self.bump();
                StmtKind::Model(self.model()?)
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
                let condition = self.expr(0)?;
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
                let pattern = self.pattern()?;
                self.expect("in")?;
                let iterable = self.expr(0)?;
                StmtKind::For {
                    pattern,
                    iterable,
                    body: self.block()?,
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
                let provider = self.expr(0)?;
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
                    StmtKind::Expression(target)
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
                let predicate = parser.expr(0)?;
                parser.lines();
                parser.expect("}")?;
                Some(Box::new(predicate))
            } else {
                None
            };
            Ok(TypeExpr {
                name,
                arguments,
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
        self.expect("(")?;
        self.lines();
        let mut parameters = vec![];
        while !self.is(")") {
            let start = self.token().span.clone();
            let mode = self.mode();
            let name = self.name()?;
            let annotation = if self.eat(":") {
                Some(self.type_expr(true)?)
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
        let mut uses = vec![];
        let mut fails = vec![];
        if self.eat("uses") {
            loop {
                self.lines();
                uses.push(self.qualified_name()?);
                if !self.eat(",") {
                    break;
                }
            }
        }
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
            Some(self.block()?)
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

    fn class(&mut self, exported: bool) -> Result<ClassDecl> {
        let name = self.name()?;
        let type_parameters = self.type_parameters()?;
        self.lines();
        self.open()?;
        self.separators();
        let mut class = ClassDecl {
            name,
            type_parameters,
            exported,
            fields: vec![],
            methods: vec![],
            constructor: None,
            destructor: None,
        };
        while !self.is("}") && !self.end() {
            self.begin_item();
            let start = self.token().span.clone();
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
                "fn" => class.methods.push(self.function(false, None)?),
                keyword @ ("let" | "var") => {
                    let name = self.name()?;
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
            self.expressions(")")?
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
                self.parameters()?
            } else {
                vec![]
            };
            let guard = if self.eat("if") {
                Some(self.expr(0)?)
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
            let predicate = self.expr(0)?;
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
        let condition = self.expr(0)?;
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
                let text = token.text.replace('_', "");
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
        self.nested(|parser| parser.expression(minimum))
    }

    fn expression(&mut self, minimum: u8) -> Result<Expr> {
        let mut left = self.prefix()?;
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
            let right = self.expr(if right_associative {
                precedence
            } else {
                precedence + 1
            })?;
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

    fn prefix(&mut self) -> Result<Expr> {
        let start = self.token().span.clone();
        let kind = match self.token().text.as_str() {
            "try" | "spawn" | "await" => {
                let keyword = self.bump().text;
                self.lines();
                let operand = Box::new(self.expr(9)?);
                match keyword.as_str() {
                    "try" => ExprKind::Try(operand),
                    "spawn" => ExprKind::Spawn(operand),
                    _ => ExprKind::Await(operand),
                }
            }
            "-" if self.tokens.get(self.at + 1).is_some_and(|token| {
                token.kind == Kind::Number
                    && token
                        .text
                        .replace('_', "")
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
                    operand: Box::new(self.expr(minimum)?),
                }
            }
            "true" | "false" => ExprKind::Literal(self.literal()?),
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
                    body: self.block()?,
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
                let value = self.expr(0)?;
                self.lines();
                self.open()?;
                self.separators();
                let mut arms = vec![];
                while !self.is("}") && !self.end() {
                    self.begin_item();
                    let start = self.token().span.clone();
                    let pattern = self.pattern()?;
                    let guard = if self.eat("if") {
                        Some(self.expr(0)?)
                    } else {
                        None
                    };
                    self.expect("=>")?;
                    self.lines();
                    let body = if self.is("{") {
                        self.block()?
                    } else {
                        let value = self.expr(0)?;
                        let span = value.span.clone();
                        Block {
                            statements: vec![Stmt::new(StmtKind::Expression(value), span.clone())],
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
                self.bump();
                self.lines();
                let mut entries = vec![];
                while !self.is("}") {
                    let key = self.expr(0)?;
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
