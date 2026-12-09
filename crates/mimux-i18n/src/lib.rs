//! Client translations and Leptos localization adapters for Mimux.

include!(concat!(env!("OUT_DIR"), "/i18n/mod.rs"));

mod client_event_text;
mod endpoint_errors;
mod host_state;
mod language;
#[cfg(test)]
mod test_support;

pub use client_event_text::*;
pub use endpoint_errors::*;
pub use host_state::*;
pub use i18n::*;
pub use language::*;
