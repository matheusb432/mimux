//! The multiplexer session name value object: sanitize once at the edge, then
//! the rest of the system trusts it.

use nutype::nutype;

/// A multiplexer session name. The multiplexer forbids whitespace and path
/// separators, so we map anything outside `[A-Za-z0-9_-]` to `_` and reject an
/// empty result.
#[nutype(
    sanitize(with = sanitize_name),
    validate(predicate = |s: &str| !s.is_empty()),
    derive(Debug, Clone, PartialEq, Eq, Hash, AsRef, Display)
)]
pub struct SessionName(String);

#[expect(
    clippy::needless_pass_by_value,
    reason = "nutype sanitize callbacks receive the owned inner value"
)]
fn sanitize_name(raw: String) -> String {
    raw.trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_unsafe_chars() {
        let n = SessionName::try_new("my session.x:y".to_string()).unwrap();
        assert_eq!(n.as_ref(), "my_session_x_y");
    }

    #[test]
    fn rejects_empty_after_sanitize() {
        assert!(SessionName::try_new(String::new()).is_err());
    }
}
