//! Per-agent transcript adapters and shared helpers.

use wire::Event;

pub mod claude;
pub mod probe;

pub trait Adapter {
    /// Map a single raw transcript line (one JSON object) to events.
    /// Unparseable or irrelevant lines return an empty `Vec`.
    fn map(&mut self, line: &str) -> Vec<Event>;
}

/// Last path segment, splitting on both `/` and `\\` (Windows transcripts use `\\`).
pub fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Truncate to at most `n` chars, appending an ellipsis when shortened.
pub fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basename_handles_windows_and_unix_paths() {
        assert_eq!(basename(r"C:\Users\m\calc.js"), "calc.js");
        assert_eq!(basename("/home/m/calc.js"), "calc.js");
        assert_eq!(basename("calc.js"), "calc.js");
    }

    #[test]
    fn truncate_appends_ellipsis_only_when_long() {
        assert_eq!(truncate("short", 60), "short");
        assert_eq!(truncate("abcdef", 3), "abc…");
    }
}
