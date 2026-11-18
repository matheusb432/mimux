use super::{document::printable, wrap::wrap_continuation_starts};

const STATUS_HEIGHT_MAX: u16 = 6;

/// A status message split at its line breaks and wrapped to `width` columns after a one-column
/// indent.
pub(super) fn rows(message: &str, width: u16) -> Vec<String> {
    let text_width = usize::from(width.saturating_sub(1)).max(1);
    message
        .lines()
        .flat_map(|line| {
            let line = printable(line);
            let mut pieces = Vec::new();
            let mut start = 0;
            for end in wrap_continuation_starts(&line, text_width)
                .into_iter()
                .chain([line.len()])
            {
                let piece = line[start..end].trim_end();
                pieces.push(
                    if start == 0 {
                        piece
                    } else {
                        piece.trim_start()
                    }
                    .to_owned(),
                );
                start = end;
            }
            pieces
        })
        .collect()
}

pub(super) fn height(message: &str, width: u16, area_height: u16) -> u16 {
    let rows = u16::try_from(rows(message, width).len()).unwrap_or(u16::MAX);
    rows.clamp(1, STATUS_HEIGHT_MAX.min((area_height / 4).max(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_keep_line_breaks_and_wrap_between_words() {
        let message = "Settings are invalid. Repair the file.\n  `table.key` is invalid";
        assert_eq!(
            rows(message, 21),
            [
                "Settings are",
                "invalid. Repair the",
                "file.",
                "  `table.key` is",
                "invalid",
            ]
        );
        assert_eq!(height(message, 21, 30), 5);
        assert_eq!(height(message, 21, 12), 3);
        assert_eq!(height("", 21, 30), 1);
    }
}
