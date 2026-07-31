use std::path::Path;

use anyhow::{Result, bail};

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

pub fn dotenv_require(path: &Path, keys: &[&str]) -> Result<()> {
    for &key in keys {
        let val = dotenv_get(path, key)?;
        if val.is_none_or(|v| v.is_empty()) {
            bail!("missing required .env value: {key}");
        }
    }
    Ok(())
}

fn parse_value(raw: &str) -> String {
    if let Some(q) = raw.chars().next()
        && (q == '"' || q == '\'')
    {
        let inner = &raw[q.len_utf8()..];
        return match inner.find(q) {
            Some(end) => inner[..end].to_owned(),
            None => inner.to_owned(),
        };
    }
    strip_inline_comment(raw).trim().to_owned()
}

fn strip_inline_comment(s: &str) -> &str {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'#' && i > 0 && bytes[i - 1].is_ascii_whitespace() {
            return &s[..i - 1];
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use tempfile::NamedTempFile;

    use super::*;

    fn sample_env() -> NamedTempFile {
        let mut f = NamedTempFile::new().expect("tempfile");
        write!(
            f,
            "# a comment\n\
             \n\
             MIMUX_PORT=7681\n\
             MIMUX_SESSION = self\n\
             QUOTED=\"with spaces\"\n\
             HTTPS_PORT=8443          # the bridge port\n\
             HASHY=ab#cd              # comments need a leading space\n\
             QC=\"with spaces\"   # trailing comment after a quoted value\n"
        )
        .expect("write");
        f
    }

    #[test]
    fn quoted_double_value_strips_quotes() {
        let f = sample_env();
        let val = dotenv_get(f.path(), "QUOTED").unwrap();
        assert_eq!(val.as_deref(), Some("with spaces"));
    }

    #[test]
    fn hash_without_leading_space_is_part_of_value() {
        let f = sample_env();
        let val = dotenv_get(f.path(), "HASHY").unwrap();
        assert_eq!(val.as_deref(), Some("ab#cd"));
    }

    #[test]
    fn missing_file_returns_none() {
        let dir = tempfile::tempdir().unwrap();
        let absent = dir.path().join("never-written.env");
        let val = dotenv_get(&absent, "MIMUX_PORT").unwrap();
        assert_eq!(val, None);
    }

    #[test]
    fn require_missing_key_errors_with_key_name() {
        let f = sample_env();
        let err = dotenv_require(f.path(), &["MISSING_KEY"]).unwrap_err();
        assert!(
            err.to_string().contains("MISSING_KEY"),
            "expected MISSING_KEY in error, got: {err}"
        );
        assert!(
            err.to_string().contains("missing required .env value"),
            "expected message prefix in error, got: {err}"
        );
    }

    #[test]
    fn plain_integer_value() {
        let f = sample_env();
        assert_eq!(
            dotenv_get(f.path(), "MIMUX_PORT").unwrap().as_deref(),
            Some("7681")
        );
    }

    #[test]
    fn key_with_surrounding_spaces_trimmed() {
        let f = sample_env();
        assert_eq!(
            dotenv_get(f.path(), "MIMUX_SESSION").unwrap().as_deref(),
            Some("self")
        );
    }

    #[test]
    fn inline_comment_stripped_from_unquoted_value() {
        let f = sample_env();
        assert_eq!(
            dotenv_get(f.path(), "HTTPS_PORT").unwrap().as_deref(),
            Some("8443")
        );
    }

    #[test]
    fn inline_comment_not_stripped_from_quoted_value() {
        let f = sample_env();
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
        assert_eq!(dotenv_get(f.path(), "# a comment").unwrap(), None);
    }

    #[test]
    fn require_present_key_succeeds() {
        let f = sample_env();
        dotenv_require(f.path(), &["MIMUX_PORT"]).expect("should succeed for present key");
    }

    #[test]
    fn require_multiple_keys_all_present_succeeds() {
        let f = sample_env();
        dotenv_require(f.path(), &["MIMUX_PORT", "QUOTED", "HTTPS_PORT"])
            .expect("all present keys should pass require");
    }
}
