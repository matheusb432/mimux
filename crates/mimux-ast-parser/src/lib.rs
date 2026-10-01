//! Tree-sitter syntax highlighting for whole source files.
//!
//! The crate resolves a grammar from a file path and classifies source bytes
//! into semantic token ranges. It performs no file system, network, or
//! rendering work.

mod highlight;
mod language;
mod token;

pub use highlight::{HighlightError, highlight};
pub use language::SyntaxLanguage;
pub use token::{SyntaxToken, SyntaxTokenClass};
