//! Application-owned manual update checking and verified DMG download.

mod coordinator;
mod model;
mod runtime;

pub use coordinator::*;
pub use model::*;
pub use runtime::install;
