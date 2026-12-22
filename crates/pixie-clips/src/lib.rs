//! Pixie's clipboard history: storing clips, searching them, clip sets,
//! images and where the clips popup goes on screen.
//!
//! Nothing in this crate touches Windows APIs, so it builds and tests on any
//! OS. Reading and writing the clipboard lives in the app crate.

pub mod backup;
pub mod clip;
pub mod compare;
pub mod images;
pub mod legacy;
pub mod placement;
pub mod search;
pub mod sets;
pub mod store;

pub use clip::{Captured, Clip, ClipContent, Kind};
pub use placement::{popup_rect, Point, PopupStyle, Rect};
pub use search::Filter;
pub use store::Store;
