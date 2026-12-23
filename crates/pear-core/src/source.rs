use serde::{Deserialize, Serialize};

/// A one-based Unicode code-point position and a zero-based UTF-8 byte offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub line: usize,
    pub column: usize,
    pub offset: usize,
}

impl Default for Position {
    fn default() -> Self {
        Self {
            line: 1,
            column: 1,
            offset: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub file: String,
    pub start: Position,
    pub end: Position,
}

impl Default for Span {
    fn default() -> Self {
        Self {
            file: "<unknown>".into(),
            start: Position::default(),
            end: Position::default(),
        }
    }
}

impl Span {
    pub fn range(&self) -> [usize; 4] {
        [
            self.start.line,
            self.start.column,
            self.end.line,
            self.end.column,
        ]
    }

    pub fn merge(&self, other: &Self) -> Result<Self, &'static str> {
        if self.file != other.file {
            return Err("cannot combine spans from different files");
        }
        Ok(Self {
            file: self.file.clone(),
            start: if self.start.offset <= other.start.offset {
                self.start
            } else {
                other.start
            },
            end: if self.end.offset >= other.end.offset {
                self.end
            } else {
                other.end
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SourceFile {
    pub path: String,
    pub text: String,
    #[serde(skip)]
    line_starts: Vec<usize>,
}

impl SourceFile {
    pub fn new(path: impl Into<String>, text: impl Into<String>) -> Self {
        let text = text.into();
        let mut line_starts = vec![0];
        line_starts.extend(
            text.bytes()
                .enumerate()
                .filter_map(|(index, byte)| (byte == b'\n').then_some(index + 1)),
        );
        Self {
            path: path.into(),
            text,
            line_starts,
        }
    }

    pub fn position(&self, offset: usize) -> Result<Position, &'static str> {
        if offset > self.text.len() || !self.text.is_char_boundary(offset) {
            return Err("source offset is not a valid UTF-8 boundary");
        }
        let line = self.line_starts.partition_point(|start| *start <= offset);
        let column = self.text[self.line_starts[line - 1]..offset]
            .chars()
            .count()
            + 1;
        Ok(Position {
            line,
            column,
            offset,
        })
    }

    pub fn span(&self, start: usize, end: usize) -> Result<Span, &'static str> {
        if end < start {
            return Err("source span end precedes its start");
        }
        Ok(Span {
            file: self.path.clone(),
            start: self.position(start)?,
            end: self.position(end)?,
        })
    }

    pub fn line(&self, number: usize) -> Option<&str> {
        let index = number.checked_sub(1)?;
        let start = *self.line_starts.get(index)?;
        let end = self
            .line_starts
            .get(index + 1)
            .copied()
            .unwrap_or(self.text.len());
        Some(self.text[start..end].trim_end_matches(['\r', '\n']))
    }
}

impl<'de> Deserialize<'de> for SourceFile {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Data {
            path: String,
            text: String,
        }
        let data = Data::deserialize(deserializer)?;
        Ok(Self::new(data.path, data.text))
    }
}
