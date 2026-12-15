//! The platform-independent core of Pixie: what a query means, how results
//! are ranked and how calculator input is evaluated. The UI crate owns the
//! window and launching; nothing here calls OS APIs.

pub mod calc;
pub mod item;
pub mod query;
pub mod rank;
pub mod typo;

pub use item::{Item, ItemKind};
pub use query::Query;
pub use rank::{Hit, Index};
