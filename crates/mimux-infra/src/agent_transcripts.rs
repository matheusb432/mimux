//! The transcript index's adapters: the account homes' transcript files on this machine, and the
//! SQLite cache database the index keeps beside the server's logs.

mod files;
mod store;

pub use files::LocalTranscriptFiles;
pub use store::SqliteTranscriptIndex;
