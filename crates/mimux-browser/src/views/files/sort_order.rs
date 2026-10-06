use std::{
    cmp::{Ordering, Reverse},
    convert::Infallible,
    fmt,
    str::FromStr,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum FileGrouping {
    #[default]
    FoldersFirst,
    FilesFirst,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum FileOrderBy {
    #[default]
    Server,
    Natural,
    NameAscending,
    NameDescending,
    ModifiedNewest,
    ModifiedOldest,
}

impl FileOrderBy {
    pub(crate) const ALL: [Self; 6] = [
        Self::Server,
        Self::Natural,
        Self::NameAscending,
        Self::NameDescending,
        Self::ModifiedNewest,
        Self::ModifiedOldest,
    ];

    pub(crate) fn from_storage(value: &str) -> Option<Self> {
        match value {
            "server" => Some(Self::Server),
            "natural" => Some(Self::Natural),
            "name-ascending" => Some(Self::NameAscending),
            "name-descending" => Some(Self::NameDescending),
            "modified-newest" => Some(Self::ModifiedNewest),
            "modified-oldest" => Some(Self::ModifiedOldest),
            _ => None,
        }
    }

    pub(crate) const fn storage_value(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Natural => "natural",
            Self::NameAscending => "name-ascending",
            Self::NameDescending => "name-descending",
            Self::ModifiedNewest => "modified-newest",
            Self::ModifiedOldest => "modified-oldest",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct FileSortOrder {
    pub(crate) grouping: FileGrouping,
    pub(crate) by: FileOrderBy,
}

impl FileSortOrder {
    pub(crate) fn from_storage(value: &str) -> Self {
        let Some((grouping, by)) = value.split_once(':') else {
            return Self::default();
        };
        let grouping = match grouping {
            "folders" => FileGrouping::FoldersFirst,
            "files" => FileGrouping::FilesFirst,
            _ => return Self::default(),
        };
        let Some(by) = FileOrderBy::from_storage(by) else {
            return Self::default();
        };
        Self { grouping, by }
    }

    pub(crate) fn sort<T>(
        self,
        entries: &mut [T],
        describe: impl Fn(&T) -> (&str, bool, Option<u64>),
    ) {
        entries.sort_by_cached_key(|entry| {
            let (name, directory, modified) = describe(entry);
            let group = match self.grouping {
                FileGrouping::FoldersFirst => !directory,
                FileGrouping::FilesFirst => directory,
            };
            let key = match self.by {
                FileOrderBy::Server => None,
                FileOrderBy::Natural => Some(FileEntrySortKey::Natural(
                    NaturalName(name.to_lowercase()),
                    name.to_owned(),
                )),
                FileOrderBy::NameAscending => Some(FileEntrySortKey::Name((
                    name.to_lowercase(),
                    name.to_owned(),
                ))),
                FileOrderBy::NameDescending => Some(FileEntrySortKey::NameDescending(Reverse((
                    name.to_lowercase(),
                    name.to_owned(),
                )))),
                FileOrderBy::ModifiedNewest | FileOrderBy::ModifiedOldest => {
                    Some(FileEntrySortKey::Modified(
                        modified.is_none(),
                        modified.map(|modified| match self.by {
                            FileOrderBy::ModifiedNewest => u64::MAX - modified,
                            _ => modified,
                        }),
                        name.to_lowercase(),
                        name.to_owned(),
                    ))
                }
            };
            (group, key)
        });
    }
}

impl fmt::Display for FileSortOrder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let grouping = match self.grouping {
            FileGrouping::FoldersFirst => "folders",
            FileGrouping::FilesFirst => "files",
        };
        write!(formatter, "{grouping}:{}", self.by.storage_value())
    }
}

impl FromStr for FileSortOrder {
    type Err = Infallible;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(Self::from_storage(value))
    }
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum FileEntrySortKey {
    Name((String, String)),
    NameDescending(Reverse<(String, String)>),
    Natural(NaturalName, String),
    Modified(bool, Option<u64>, String, String),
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
            FileSortOrder::from_storage(stored)
                .sort(&mut entries, |(name, directory)| (*name, *directory, None));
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
        FileSortOrder::from_storage("folders:natural")
            .sort(&mut entries, |name| (*name, false, None));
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
        FileSortOrder::from_storage("folders:natural")
            .sort(&mut entries, |(name, directory)| (*name, *directory, None));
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

    #[test]
    fn name_order_is_case_insensitive_with_deterministic_ties_in_both_directions() {
        let received = [
            ("z.txt", false),
            ("b", true),
            ("A.txt", false),
            ("a.txt", false),
            ("C", true),
        ];
        for (stored, expected) in [
            (
                "folders:name-ascending",
                ["b", "C", "A.txt", "a.txt", "z.txt"],
            ),
            (
                "folders:name-descending",
                ["C", "b", "z.txt", "a.txt", "A.txt"],
            ),
            (
                "files:name-descending",
                ["z.txt", "a.txt", "A.txt", "C", "b"],
            ),
        ] {
            let mut entries = received;
            FileSortOrder::from_storage(stored)
                .sort(&mut entries, |(name, directory)| (*name, *directory, None));
            assert_eq!(entries.map(|entry| entry.0), expected);
        }
    }

    #[test]
    fn modified_order_keeps_groups_and_places_unknown_dates_last_with_name_ties() {
        let received = [
            ("missing", false, None),
            ("newest", false, Some(u64::MAX)),
            ("Beta", false, Some(100)),
            ("oldest", false, Some(0)),
            ("alpha", false, Some(100)),
            ("folder missing", true, None),
            ("folder old", true, Some(30)),
            ("folder new", true, Some(200)),
        ];
        for (stored, expected) in [
            (
                "folders:modified-newest",
                [
                    "folder new",
                    "folder old",
                    "folder missing",
                    "newest",
                    "alpha",
                    "Beta",
                    "oldest",
                    "missing",
                ],
            ),
            (
                "files:modified-oldest",
                [
                    "oldest",
                    "alpha",
                    "Beta",
                    "newest",
                    "missing",
                    "folder old",
                    "folder new",
                    "folder missing",
                ],
            ),
        ] {
            let mut entries = received;
            FileSortOrder::from_storage(stored).sort(&mut entries, |entry| *entry);
            assert_eq!(entries.map(|entry| entry.0), expected);
        }
    }

    #[test]
    fn every_sort_preference_round_trips_without_changing_legacy_values() {
        for grouping in [FileGrouping::FoldersFirst, FileGrouping::FilesFirst] {
            for by in FileOrderBy::ALL {
                let order = FileSortOrder { grouping, by };
                assert_eq!(FileSortOrder::from_storage(&order.to_string()), order);
            }
        }
        assert_eq!(FileSortOrder::default().to_string(), "folders:server");
    }
}
