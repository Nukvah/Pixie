//! The whole-drive name index: every file and folder name kept in memory
//! in a compact struct-of-arrays layout, patched in place as files change,
//! and searched on every keystroke.
//!
//! Nothing here calls OS APIs beyond the standard library. The indexer service fills the index (from
//! the NTFS file table, the change journal or a folder walk) and serves
//! searches over local IPC with the messages in [`proto`].

pub mod client;
pub mod fold;
pub mod index;
pub mod proto;
pub mod search;

pub use index::{EntryId, Index, NONE};
pub use search::{FileHit, Searcher, Timing};
