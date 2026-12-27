//! Accessibility: the platform tree, requests from assistive technology, the
//! audit and a text form of the tree. All of them read the committed
//! `Accessible` list the same way (see `view`).
use crate::model::{Accessible, Id, Input};

mod audit;
mod platform;
mod runs;
mod text;
mod view;

#[cfg(test)]
mod tests;

pub use text::role_name;

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub id: Id,
    /// A stable name, for example `missing-name`.
    pub code: &'static str,
    pub message: String,
    pub name: String,
}

/// Problems in the committed tree, each with a message that states the fix.
pub fn audit(items: &[Accessible]) -> Vec<Issue> {
    audit::audit(items)
}

/// The complete platform tree for one committed frame. The window is node 0;
/// `scale` maps logical bounds to physical pixels. Always `Some`.
pub fn update(items: &[Accessible], title: &str, scale: f32) -> Option<accesskit::TreeUpdate> {
    Some(platform::update(items, title, scale))
}

/// The tree input for a request, or `None` if the target does not support it.
pub fn request(request: &accesskit::ActionRequest, items: &[Accessible]) -> Option<Input> {
    platform::request(request, items)
}

/// The tree as assistive technology gets it, one node per line, for tests and tools.
pub fn text(items: &[Accessible]) -> String {
    text::text(items)
}
