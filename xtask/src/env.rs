// migrates scripts/_env.sh  (dotenv_get / dotenv_require)
// Functions here are consumed by later xtask verbs; suppress until wired up.
#![allow(dead_code)]

use std::path::Path;

use anyhow::{Result, bail};

/// Read `key` from a dotenv-style `path`, returning `None` if the file is missing or the key is
/// absent.
///
/// Parsing semantics match `scripts/_env.sh` exactly:
/// - Lines are trimmed; blank lines and `#`-comment lines are skipped.
/// - `=` must appear at position ≥ 2 (key is at least one character).
/// - Keys and values are trimmed of surrounding whitespace.
/// - Quoted values (single or double): strip the enclosing quote pair; content is literal.
/// - Unquoted values: strip a trailing ` #…` inline comment (whitespace + `#`), then trim.
pub fn dotenv_get(path: &Path, key: &str) -> Result<Option<String>> {
    if !path.exists() {
        return Ok(None);
    }

    let content = std::fs::read_to_string(path)?;
    for raw_line in content.lines() {
        let line = raw_line.trim();

        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let eq_pos = match line.find('=') {
            Some(p) if p >= 1 => p,
            _ => continue,
        };

        let k = line[..eq_pos].trim();
        if k != key {
            continue;
        }

        let raw_val = line[eq_pos + 1..].trim();
        let value = parse_value(raw_val);
        return Ok(Some(value));
    }

    Ok(None)
}

/// Require that every key in `keys` has a non-empty value in `path`.
///
/// Errors with `"missing required .env value: <key>"` on the first missing key.
pub fn dotenv_require(path: &Path, keys: &[&str]) -> Result<()> {
    for &key in keys {
        let val = dotenv_get(path, key)?;
        if val.map(|v| v.is_empty()).unwrap_or(true) {
            bail!("missing required .env value: {key}");
        }
    }
    Ok(())
}

/// Parse a dotenv value string as `_env.sh`'s awk block does.
fn parse_value(raw: &str) -> String {
    if let Some(q) = raw.chars().next()
        && (q == '"' || q == '\'')
    {
        // Quoted: find the closing quote and take everything between them.
        let inner = &raw[q.len_utf8()..];
        return match inner.find(q) {
            Some(end) => inner[..end].to_owned(),
            None => inner.to_owned(), // no closing quote — take the rest (awk does the same)
        };
    }
    // Unquoted: strip trailing whitespace+# inline comment, then trim.
    strip_inline_comment(raw).trim().to_owned()
}

/// Strip a trailing ` #…` inline comment from an unquoted value.
///
/// The awk pattern is `sub(/[[:space:]]#.*/, "", v)` — the hash must be preceded by at least one
/// whitespace character for it to be treated as a comment. A `#` with no leading space is part of
/// the value (e.g. `HASHY=ab#cd` → `ab#cd`).
fn strip_inline_comment(s: &str) -> &str {
    // Walk character by character looking for the first whitespace+# boundary.
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'#' && i > 0 && bytes[i - 1].is_ascii_whitespace() {
            return &s[..i - 1]; // exclude the space before the `#`
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use tempfile::NamedTempFile;

    use super::*;

    /// Write the canonical sample .env used in env_spec.sh to a temp file.
    fn sample_env() -> NamedTempFile {
        let mut f = NamedTempFile::new().expect("tempfile");
        write!(
            f,
            "# a comment\n\
             \n\
             SAPP_PORT=7681\n\
             SAPP_SESSION = self\n\
             QUOTED=\"with spaces\"\n\
             CADDY_PORT=8443          # the bridge port\n\
             ACME_PROD=1   # production\n\
             HASHY=ab#cd              # comments need a leading space\n\
             QC=\"with spaces\"   # trailing comment after a quoted value\n"
        )
        .expect("write");
        f
    }

    // --- env_spec.sh case 1: parses key/value pairs, trims spaces, strips quotes ---

    #[test]
    fn quoted_double_value_strips_quotes() {
        let f = sample_env();
        let val = dotenv_get(f.path(), "QUOTED").unwrap();
        assert_eq!(val.as_deref(), Some("with spaces"));
    }

    // --- env_spec.sh case 2: strips inline comments only when hash is preceded by whitespace ---

    #[test]
    fn hash_without_leading_space_is_part_of_value() {
        let f = sample_env();
        let val = dotenv_get(f.path(), "HASHY").unwrap();
        assert_eq!(val.as_deref(), Some("ab#cd"));
    }

    // --- env_spec.sh case 3: returns empty / None when file is missing ---

    #[test]
    fn missing_file_returns_none() {
        // A TempDir-rooted path we never write — guaranteed absent, OS-agnostic, self-cleaning.
        let dir = tempfile::tempdir().unwrap();
        let absent = dir.path().join("never-written.env");
        let val = dotenv_get(&absent, "SAPP_PORT").unwrap();
        assert_eq!(val, None);
    }

    // --- env_spec.sh case 4: fails loudly when required key is missing ---

    #[test]
    fn require_missing_key_errors_with_key_name() {
        let f = sample_env();
        let err = dotenv_require(f.path(), &["DDNS_DOMAIN"]).unwrap_err();
        assert!(
            err.to_string().contains("DDNS_DOMAIN"),
            "expected DDNS_DOMAIN in error, got: {err}"
        );
        assert!(
            err.to_string().contains("missing required .env value"),
            "expected message prefix in error, got: {err}"
        );
    }

    // --- Additional unit coverage for the parser helpers ---

    #[test]
    fn plain_integer_value() {
        let f = sample_env();
        assert_eq!(
            dotenv_get(f.path(), "SAPP_PORT").unwrap().as_deref(),
            Some("7681")
        );
    }

    #[test]
    fn key_with_surrounding_spaces_trimmed() {
        let f = sample_env();
        // SAPP_SESSION = self  (spaces around `=`)
        assert_eq!(
            dotenv_get(f.path(), "SAPP_SESSION").unwrap().as_deref(),
            Some("self")
        );
    }

    #[test]
    fn inline_comment_stripped_from_unquoted_value() {
        let f = sample_env();
        // CADDY_PORT=8443          # the bridge port  →  8443
        assert_eq!(
            dotenv_get(f.path(), "CADDY_PORT").unwrap().as_deref(),
            Some("8443")
        );
    }

    #[test]
    fn inline_comment_not_stripped_from_quoted_value() {
        let f = sample_env();
        // QC="with spaces"   # trailing comment after a quoted value  →  with spaces
        assert_eq!(
            dotenv_get(f.path(), "QC").unwrap().as_deref(),
            Some("with spaces")
        );
    }

    #[test]
    fn absent_key_returns_none() {
        let f = sample_env();
        assert_eq!(dotenv_get(f.path(), "NO_SUCH_KEY").unwrap(), None);
    }

    #[test]
    fn comment_lines_skipped() {
        let f = sample_env();
        // "# a comment" should not be parsed as a key
        assert_eq!(dotenv_get(f.path(), "# a comment").unwrap(), None);
    }

    #[test]
    fn require_present_key_succeeds() {
        let f = sample_env();
        dotenv_require(f.path(), &["SAPP_PORT"]).expect("should succeed for present key");
    }

    #[test]
    fn require_multiple_keys_all_present_succeeds() {
        let f = sample_env();
        dotenv_require(f.path(), &["SAPP_PORT", "QUOTED", "CADDY_PORT"])
            .expect("all present keys should pass require");
    }
}
