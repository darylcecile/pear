//! Pear syntax and comment-preserving, two-space formatting.

mod formatter;
mod lexer;
mod parser;

use pear_core::{Diagnostic, SourceFile, ast::Program};

/// Parse a complete UTF-8 source file. An error never returns a partial program.
pub fn parse(source: &SourceFile) -> Result<Program, Vec<Diagnostic>> {
    let tokens = lexer::lex(source)?;
    parser::Parser::new(&tokens)
        .program()
        .map(|(program, _)| program)
}

/// Format valid source without changing comments, literal spelling, or syntax.
pub fn format(source: &SourceFile) -> Result<String, Vec<Diagnostic>> {
    let tokens = lexer::lex(source)?;
    let (_, layout) = parser::Parser::new(&tokens).program()?;
    Ok(formatter::format(source, &tokens, &layout))
}
