//! Accessibility: the platform tree, requests from assistive technology, and the audit.
use crate::model::{Accessible, Id, Input};

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub id: Id,
    /// A stable name, for example `missing-name`.
    pub code: &'static str,
    pub message: String,
    pub name: String,
}

pub fn audit(_items: &[Accessible]) -> Vec<Issue> {
    Vec::new()
}

/// The platform tree for one committed frame.
pub fn update(_items: &[Accessible], _title: &str, _scale: f32) -> Option<accesskit::TreeUpdate> {
    None
}

/// The tree input for a request, or `None` if it is not supported.
pub fn request(_request: &accesskit::ActionRequest) -> Option<Input> {
    None
}
