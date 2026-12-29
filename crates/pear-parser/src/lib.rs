//! Pear syntax and comment-preserving, two-space formatting.

mod formatter;
mod lexer;
mod parser;

use pear_core::{
    Diagnostic, SourceFile, Span,
    ast::{Program, Stmt, StmtKind},
};

/// Parse a complete UTF-8 source file. An error never returns a partial program.
pub fn parse(source: &SourceFile) -> Result<Program, Vec<Diagnostic>> {
    parse_with_view_keywords(source).map(|(program, _)| program)
}

/// Also return the offsets where contextual words act as UI keywords.
pub fn parse_with_view_keywords(
    source: &SourceFile,
) -> Result<(Program, std::collections::BTreeSet<usize>), Vec<Diagnostic>> {
    parse_with_keywords(source).map(|(program, keywords)| (program, keywords.view))
}

/// Byte offsets where an identifier acts as a contextual keyword.
#[derive(Default)]
pub struct ContextualKeywords {
    pub view: std::collections::BTreeSet<usize>,
    pub async_calls: std::collections::BTreeSet<usize>,
}

pub fn parse_with_keywords(
    source: &SourceFile,
) -> Result<(Program, ContextualKeywords), Vec<Diagnostic>> {
    let tokens = lexer::lex(source)?;
    parser::Parser::new(&tokens, &source.text)
        .program()
        .map(|(program, layout)| {
            (
                program,
                ContextualKeywords {
                    view: layout.view_keywords,
                    async_calls: layout.async_keywords,
                },
            )
        })
}

/// Generated code has fresh node IDs. Its diagnostics point at the annotation,
/// never at synthetic byte offsets in the user's source file.
pub fn parse_expansion(text: &str, site: &Span) -> Result<Vec<Stmt>, Vec<Diagnostic>> {
    parse_expansion_program(text, site).map(|program| program.statements)
}

pub fn parse_expansion_program(text: &str, site: &Span) -> Result<Program, Vec<Diagnostic>> {
    let source = SourceFile::new(&site.file, text);
    let mut tokens = lexer::lex(&source).map_err(|mut errors| {
        for error in &mut errors {
            error.span = site.clone();
        }
        errors
    })?;
    for token in &mut tokens {
        token.span = site.clone();
    }
    let (program, _) = parser::Parser::new(&tokens, text).program()?;
    if program.module.is_some()
        || !program.macros.is_empty()
        || !program.annotations.is_empty()
        || program.statements.is_empty()
        || program
            .statements
            .iter()
            .any(|s| !matches!(&s.kind, StmtKind::Function(f) if f.body.is_some()))
    {
        return Err(vec![Diagnostic::error(
            "P070",
            "A macro can only add functions with bodies.",
            site.clone(),
        )]);
    }
    Ok(program)
}

/// Format valid source without changing comments, literal spelling, or syntax.
pub fn format(source: &SourceFile) -> Result<String, Vec<Diagnostic>> {
    let tokens = lexer::lex(source)?;
    let (_, layout) = parser::Parser::new(&tokens, &source.text).program()?;
    Ok(formatter::format(&source.text, &tokens, &layout))
}
