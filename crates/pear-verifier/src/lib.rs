//! Finite, pure model analysis and compiler query persistence.

mod cache;
mod lint;
mod model;
mod syntax;

pub use cache::{CachedVerification, IncrementalCache};
pub use lint::lint;
pub use model::verify;
