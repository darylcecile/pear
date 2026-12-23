//! Shared syntax, source locations, diagnostics and compiler contracts.

pub mod ast;
pub mod contracts;
pub mod diagnostic;
pub mod source;
pub mod types;

pub use diagnostic::{Diagnostic, Diagnostics, Severity};
pub use source::{Position, SourceFile, Span};
