//! The native UI host. `runtime/ui/pear_ui.h` is its only interface to Pear programs.
#![deny(unsafe_op_in_unsafe_fn)]

#[forbid(unsafe_code)]
pub mod a11y;
mod abi;
#[forbid(unsafe_code)]
pub mod model;
#[forbid(unsafe_code)]
pub mod render;
#[forbid(unsafe_code)]
pub mod scene;
pub mod session;
#[forbid(unsafe_code)]
pub mod tree;
mod window;

#[doc(hidden)]
pub use abi::process_cpu_time;
#[cfg(feature = "native-check")]
#[doc(hidden)]
pub use window::native_check;
