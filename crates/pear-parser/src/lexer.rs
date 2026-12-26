use pear_core::{Diagnostic, Position, SourceFile, Span};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Kind {
    Word,
    Slot,
    Number,
    String(String),
    Symbol,
    Newline,
    Comment,
    End,
}

#[derive(Clone, Debug)]
pub(crate) struct Token {
    pub kind: Kind,
    pub text: String,
    pub span: Span,
}

pub(crate) fn lex(source: &SourceFile) -> Result<Vec<Token>, Vec<Diagnostic>> {
    Lexer {
        source,
        position: Position::default(),
        tokens: vec![],
        errors: vec![],
    }
    .run()
}

struct Lexer<'a> {
    source: &'a SourceFile,
    position: Position,
    tokens: Vec<Token>,
    errors: Vec<Diagnostic>,
}

impl Lexer<'_> {
    fn rest(&self) -> &str {
        &self.source.text[self.position.offset..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.position.offset += ch.len_utf8();
        if ch == '\n' {
            self.position.line += 1;
            self.position.column = 1;
        } else {
            self.position.column += 1;
        }
        Some(ch)
    }

    fn span(&self, start: Position) -> Span {
        Span {
            file: self.source.path.clone(),
            start,
            end: self.position,
        }
    }

    fn error(&mut self, start: Position, message: &str) {
        self.errors
            .push(Diagnostic::error("P001", message, self.span(start)));
    }

    fn token(&mut self, start: Position, kind: Kind) {
        self.tokens.push(Token {
            kind,
            text: self.source.text[start.offset..self.position.offset].into(),
            span: self.span(start),
        });
    }

    fn run(mut self) -> Result<Vec<Token>, Vec<Diagnostic>> {
        while let Some(ch) = self.peek() {
            let start = self.position;
            match ch {
                '\n' => {
                    self.bump();
                    self.token(start, Kind::Newline);
                }
                ch if ch.is_whitespace() => {
                    self.bump();
                }
                '/' if self.rest().starts_with("//") => {
                    while self.peek().is_some_and(|ch| ch != '\n') {
                        self.bump();
                    }
                    self.token(start, Kind::Comment);
                }
                '/' if self.rest().starts_with("/*") => {
                    self.bump();
                    self.bump();
                    let mut depth = 1;
                    while depth > 0 && self.peek().is_some() {
                        if self.rest().starts_with("/*") {
                            depth += 1;
                            self.bump();
                            self.bump();
                        } else if self.rest().starts_with("*/") {
                            depth -= 1;
                            self.bump();
                            self.bump();
                        } else {
                            self.bump();
                        }
                    }
                    if depth != 0 {
                        self.error(start, "Close the block comment with */.");
                    }
                    self.token(start, Kind::Comment);
                }
                '"' => self.string(start),
                ch if ch.is_alphabetic() || ch == '_' || ch == '$' => {
                    while self
                        .peek()
                        .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
                    {
                        self.bump();
                    }
                    if self.peek() == Some('$') {
                        self.bump();
                        while self
                            .peek()
                            .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
                        {
                            self.bump();
                        }
                        self.token(start, Kind::Slot);
                    } else {
                        self.token(start, Kind::Word);
                    }
                }
                ch if ch.is_ascii_digit() => self.number(start),
                _ => {
                    let pair = [
                        "->", "=>", "==", "!=", "<=", ">=", "+=", "-=", "*=", "/=", "%=", "**",
                        "&&", "||",
                    ]
                    .into_iter()
                    .find(|pair| self.rest().starts_with(pair));
                    if pair.is_some() {
                        self.bump();
                        self.bump();
                    } else {
                        self.bump();
                    }
                    if pair.is_some() || "(){}[],:;.+-*/%<>=!#@".contains(ch) {
                        self.token(start, Kind::Symbol);
                    } else {
                        self.error(start, "This character is not a Pear token.");
                    }
                }
            }
        }
        self.token(self.position, Kind::End);
        if self.errors.is_empty() {
            Ok(self.tokens)
        } else {
            Err(self.errors)
        }
    }

    fn number(&mut self, start: Position) {
        if self.rest().starts_with("0x") {
            return self.hexadecimal(start);
        }
        while self
            .peek()
            .is_some_and(|ch| ch.is_ascii_digit() || ch == '_')
        {
            self.bump();
        }
        if self.rest().starts_with('.')
            && self.rest()[1..]
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_digit())
        {
            self.bump();
            while self
                .peek()
                .is_some_and(|ch| ch.is_ascii_digit() || ch == '_')
            {
                self.bump();
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.bump();
            if matches!(self.peek(), Some('+' | '-')) {
                self.bump();
            }
            while self
                .peek()
                .is_some_and(|ch| ch.is_ascii_digit() || ch == '_')
            {
                self.bump();
            }
        }
        if self.peek() == Some('n') {
            self.bump();
        }
        let text = &self.source.text[start.offset..self.position.offset];
        let bytes = text.as_bytes();
        if bytes.iter().enumerate().any(|(i, b)| {
            *b == b'_'
                && (i == 0
                    || i + 1 == bytes.len()
                    || !bytes[i - 1].is_ascii_digit()
                    || !bytes[i + 1].is_ascii_digit())
        }) {
            self.error(start, "Put a numeric separator between two digits.");
        }
        self.token(start, Kind::Number);
    }

    fn hexadecimal(&mut self, start: Position) {
        self.bump();
        self.bump();
        let digits = self.position.offset;
        while self
            .peek()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        {
            self.bump();
        }
        let text = &self.source.text[digits..self.position.offset];
        if !text
            .strip_suffix('n')
            .unwrap_or(text)
            .split('_')
            .all(|group| !group.is_empty() && group.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            self.error(
                start,
                "Write a hexadecimal number as 0x followed by hex digits.",
            );
        }
        self.token(start, Kind::Number);
    }

    fn string(&mut self, start: Position) {
        self.bump();
        let mut value = String::new();
        while let Some(ch) = self.bump() {
            match ch {
                '"' => {
                    self.token(start, Kind::String(value));
                    return;
                }
                '\\' => match self.bump() {
                    Some('n') => value.push('\n'),
                    Some('r') => value.push('\r'),
                    Some('t') => value.push('\t'),
                    Some('0') => value.push('\0'),
                    Some('"') => value.push('"'),
                    Some('\\') => value.push('\\'),
                    Some('u') => {
                        if self.peek() != Some('{') {
                            self.error(start, "Use \\u{hex} for a Unicode escape.");
                            continue;
                        }
                        self.bump();
                        let digits = self.position.offset;
                        while self.peek().is_some_and(|ch| ch.is_ascii_hexdigit()) {
                            self.bump();
                        }
                        let text = &self.source.text[digits..self.position.offset];
                        let decoded = if text.len() <= 6 {
                            u32::from_str_radix(text, 16).ok().and_then(char::from_u32)
                        } else {
                            None
                        };
                        if self.peek() == Some('}') && decoded.is_some() {
                            self.bump();
                            value.push(decoded.unwrap());
                        } else {
                            self.error(start, "Use a valid Unicode scalar in \\u{hex}.");
                        }
                    }
                    _ => self.error(start, "Use a valid string escape."),
                },
                _ => value.push(ch),
            }
        }
        self.error(start, "Close the string with a double quote.");
    }
}
