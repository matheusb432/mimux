use std::{cmp::Ordering, convert::Infallible, fmt, str::FromStr};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum FileGrouping {
    #[default]
    FoldersFirst,
    FilesFirst,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum FileNameOrder {
    #[default]
    Server,
    Natural,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct FileSortOrder {
    pub(crate) grouping: FileGrouping,
    pub(crate) names: FileNameOrder,
}

impl FileSortOrder {
    pub(crate) fn from_storage(value: &str) -> Self {
        match value {
            "folders:natural" => Self {
                grouping: FileGrouping::FoldersFirst,
                names: FileNameOrder::Natural,
            },
            "files:server" => Self {
                grouping: FileGrouping::FilesFirst,
                names: FileNameOrder::Server,
            },
            "files:natural" => Self {
                grouping: FileGrouping::FilesFirst,
                names: FileNameOrder::Natural,
            },
            _ => Self::default(),
        }
    }

    pub(crate) const fn storage_value(self) -> &'static str {
        match (self.grouping, self.names) {
            (FileGrouping::FoldersFirst, FileNameOrder::Server) => "folders:server",
            (FileGrouping::FoldersFirst, FileNameOrder::Natural) => "folders:natural",
            (FileGrouping::FilesFirst, FileNameOrder::Server) => "files:server",
            (FileGrouping::FilesFirst, FileNameOrder::Natural) => "files:natural",
        }
    }

    pub(crate) fn sort<T>(self, entries: &mut [T], describe: impl Fn(&T) -> (&str, bool)) {
        entries.sort_by_cached_key(|entry| {
            let (name, directory) = describe(entry);
            let group = match self.grouping {
                FileGrouping::FoldersFirst => !directory,
                FileGrouping::FilesFirst => directory,
            };
            let name =
                (self.names == FileNameOrder::Natural).then(|| NaturalName(name.to_lowercase()));
            (group, name)
        });
    }
}

impl fmt::Display for FileSortOrder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.storage_value())
    }
}

impl FromStr for FileSortOrder {
    type Err = Infallible;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self::from_storage(value))
    }
}

#[derive(Eq, PartialEq)]
struct NaturalName(String);

impl Ord for NaturalName {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_natural(self.0.as_bytes(), other.0.as_bytes()).then_with(|| self.0.cmp(&other.0))
    }
}

fn compare_natural(mut left: &[u8], mut right: &[u8]) -> Ordering {
    while let (Some(first_left), Some(first_right)) = (left.first(), right.first()) {
        let order = if first_left.is_ascii_digit() && first_right.is_ascii_digit() {
            let (digits_left, remaining_left) = split_digits(left);
            let (digits_right, remaining_right) = split_digits(right);
            left = remaining_left;
            right = remaining_right;
            digits_left
                .len()
                .cmp(&digits_right.len())
                .then_with(|| digits_left.cmp(digits_right))
        } else {
            left = &left[1..];
            right = &right[1..];
            first_left.cmp(first_right)
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len())
}

fn split_digits(value: &[u8]) -> (&[u8], &[u8]) {
    let end = value
        .iter()
        .position(|byte| !byte.is_ascii_digit())
        .unwrap_or(value.len());
    let (digits, remaining) = value.split_at(end);
    let significant = digits
        .iter()
        .position(|byte| *byte != b'0')
        .unwrap_or(digits.len());
    (&digits[significant..], remaining)
}

impl PartialOrd for NaturalName {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_order_preserves_received_order_inside_each_group() {
        let received = [("z", false), ("b", true), ("a", false), ("c", true)];
        for (stored, expected) in [
            ("folders:server", ["b", "c", "z", "a"]),
            ("files:server", ["z", "a", "b", "c"]),
            ("folders:natural", ["b", "c", "a", "z"]),
            ("files:natural", ["a", "z", "b", "c"]),
        ] {
            let mut entries = received;
            FileSortOrder::from_storage(stored).sort(&mut entries, |entry| *entry);
            assert_eq!(entries.map(|entry| entry.0), expected);
        }
    }

    #[test]
    fn unknown_or_absent_preferences_preserve_default_directory_order() {
        for stored in ["", "future", "files:unknown", "folders:server"] {
            assert_eq!(
                FileSortOrder::from_storage(stored),
                FileSortOrder::default()
            );
        }
    }

    #[test]
    fn natural_order_handles_long_numbers_leading_zeroes_and_unicode_case() {
        let mut entries = [
            "file100000000000000000000000000000000000000.txt",
            "file99999999999999999999999999999999999999.txt",
            "file10.txt",
            "file02.txt",
            "file2.txt",
            "file0.txt",
            "file",
            "Árvore10",
            "árvore2",
        ];
        FileSortOrder::from_storage("folders:natural").sort(&mut entries, |name| (*name, false));
        assert_eq!(
            entries,
            [
                "file",
                "file0.txt",
                "file02.txt",
                "file2.txt",
                "file10.txt",
                "file99999999999999999999999999999999999999.txt",
                "file100000000000000000000000000000000000000.txt",
                "árvore2",
                "Árvore10",
            ]
        );
    }

    #[test]
    fn natural_order_groups_entries_and_compares_numbers_without_case() {
        let mut entries = [
            ("file10.txt", false),
            ("folder10", true),
            ("File2.txt", false),
            ("folder2", true),
            ("file1.txt", false),
            ("Folder1", true),
        ];
        FileSortOrder::from_storage("folders:natural").sort(&mut entries, |entry| *entry);
        assert_eq!(
            entries.map(|entry| entry.0),
            [
                "Folder1",
                "folder2",
                "folder10",
                "file1.txt",
                "File2.txt",
                "file10.txt",
            ]
        );
    }
}
