//! `LineBuffer` — accumulates byte chunks from a growing file and yields only
//! complete lines, carrying any trailing partial line until its newline
//! arrives. Trims trailing `\r` (Windows ndjson) and drops blank lines.

#[derive(Default)]
pub struct LineBuffer {
    partial: String,
}

impl LineBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed raw bytes; return any complete lines they completed.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        self.partial.push_str(&String::from_utf8_lossy(bytes));
        let mut out = Vec::new();
        while let Some(nl) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=nl).collect();
            let trimmed = line.trim_end_matches(['\n', '\r']);
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yields_complete_lines_and_carries_partial() {
        let mut b = LineBuffer::new();
        assert_eq!(b.push(b"abc"), Vec::<String>::new()); // no newline yet
        assert_eq!(b.push(b"def\nghi"), vec!["abcdef".to_string()]);
        assert_eq!(b.push(b"\n"), vec!["ghi".to_string()]);
    }

    #[test]
    fn handles_multiple_lines_in_one_chunk_and_crlf() {
        let mut b = LineBuffer::new();
        assert_eq!(
            b.push(b"one\r\ntwo\r\n"),
            vec!["one".to_string(), "two".to_string()]
        );
    }

    #[test]
    fn skips_blank_lines() {
        let mut b = LineBuffer::new();
        assert_eq!(b.push(b"\n\nx\n"), vec!["x".to_string()]);
    }
}
