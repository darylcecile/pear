use crate::{SourceFile, Span};
use serde::{Deserialize, Serialize};
use std::fmt;

pub type Diagnostics = Vec<Diagnostic>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Note,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: String,
    pub message: String,
    pub span: Span,
    pub severity: Severity,
    pub edit: Option<String>,
    pub review: bool,
    pub notes: Vec<String>,
}

impl Diagnostic {
    pub fn error(code: impl Into<String>, message: impl Into<String>, span: Span) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            span,
            severity: Severity::Error,
            edit: None,
            review: false,
            notes: vec![],
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        let mut value = serde_json::json!({
            "code": self.code, "message": self.message, "severity": self.severity,
            "file": self.span.file, "range": self.span.range()
        });
        if let Some(edit) = &self.edit {
            value["edit"] = edit.clone().into();
            value["review"] = self.review.into();
        }
        if !self.notes.is_empty() {
            value["notes"] = serde_json::json!(self.notes);
        }
        value
    }

    pub fn render(&self, source: Option<&SourceFile>) -> String {
        let mut lines = vec![format!(
            "{}  {}:{}:{}",
            self.code, self.span.file, self.span.start.line, self.span.start.column
        )];
        if let Some(text) = source
            .filter(|source| source.path == self.span.file)
            .and_then(|source| source.line(self.span.start.line))
        {
            let end = if self.span.end.line == self.span.start.line {
                self.span.end.column
            } else {
                text.chars().count() + 1
            };
            let width = end.saturating_sub(self.span.start.column).max(1);
            lines.push(text.into());
            lines.push(format!(
                "{}{}",
                " ".repeat(self.span.start.column.saturating_sub(1)),
                "^".repeat(width)
            ));
        }
        lines.push(self.message.clone());
        lines.extend(self.notes.iter().cloned());
        if let Some(edit) = &self.edit {
            lines.push("Replace with:".into());
            lines.push(edit.clone());
        }
        lines.join("\n")
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.render(None))
    }
}

pub fn has_errors(diagnostics: &[Diagnostic]) -> bool {
    diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
}
