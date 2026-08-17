/// Formats a compact byte count for file metadata.
pub(in crate::views::files) fn format_file_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;

    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        format_decimal(bytes, KB, "KB")
    } else {
        format_decimal(bytes, MB, "MB")
    }
}

fn format_decimal(bytes: u64, unit: u64, suffix: &str) -> String {
    let tenths = (u128::from(bytes) * 10) / u128::from(unit);
    format!("{}.{:01} {suffix}", tenths / 10, tenths % 10)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_size_scales_units() {
        assert_eq!(format_file_size(532), "532 B");
        assert_eq!(format_file_size(1434), "1.4 KB");
        assert_eq!(format_file_size(2 * 1024 * 1024), "2.0 MB");
    }
}
