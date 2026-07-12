//! A managed repo and the rule deriving its multiplexer session name.

use crate::terminal::SessionName;

/// One managed repo from the repo manifest. `code` is absent for repos with
/// no pwf project code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub path: String,
    pub code: Option<String>,
    pub slug: String,
}

/// Returns the multiplexer session name for a repo.
///
/// Uses lowercased pwf code when present, else the slug. The result is
/// sanitized and validated by [`SessionName`] (whitespace/path
/// chars → `_`). Both inputs are non-empty by construction, so `try_new` succeeds.
///
/// # Panics
///
/// Panics if the repo code or slug sanitize to an empty [`SessionName`].
pub fn session_name_for(repo: &Repo) -> SessionName {
    let base = repo
        .code
        .as_deref()
        .map_or_else(|| repo.slug.clone(), str::to_ascii_lowercase);
    SessionName::try_new(base).expect("non-empty base sanitizes to a valid SessionName")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_name_is_lowercased_code_else_slug() {
        let coded = Repo {
            path: "/x".into(),
            code: Some("CFG".into()),
            slug: "loom".into(),
        };
        assert_eq!(session_name_for(&coded).as_ref(), "cfg");

        let uncoded = Repo {
            path: "/x".into(),
            code: None,
            slug: "study-notes".into(),
        };
        assert_eq!(session_name_for(&uncoded).as_ref(), "study-notes");
    }

    #[test]
    fn session_name_sanitizes_odd_slug() {
        let weird = Repo {
            path: "/x".into(),
            code: None,
            slug: "a b.c".into(),
        };
        assert_eq!(session_name_for(&weird).as_ref(), "a_b_c");
    }
}
