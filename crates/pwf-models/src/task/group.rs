use std::{fmt, str::FromStr};

use nutype::nutype;
use thiserror::Error;

/// Longest accepted group name, in ASCII characters.
/// Leaves a group's replicated key, `<project ID>/<name>`, within the replica layer's key bound.
pub const TASK_GROUP_NAME_LEN_MAX: usize = 59;

/// Names one task group, unique within its project, with the snake-case rules of tags.
///
/// Construction trims the input, lowercases it, and turns hyphens into underscores, so
/// `Release-Prep` and `release_prep` name the same group.
#[nutype(
    sanitize(with = normalize_task_group_name),
    validate(with = validate_task_group_name, error = TaskGroupNameError),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, FromStr)
)]
pub struct TaskGroupName(String);

fn normalize_task_group_name(name: String) -> String {
    let trimmed = name.trim();
    if trimmed.len() == name.len()
        && !name
            .chars()
            .any(|character| character.is_ascii_uppercase() || character == '-')
    {
        return name;
    }
    trimmed.to_ascii_lowercase().replace('-', "_")
}

fn validate_task_group_name(name: &str) -> Result<(), TaskGroupNameError> {
    if name.len() > TASK_GROUP_NAME_LEN_MAX {
        return Err(TaskGroupNameError::TooLong);
    }
    let valid_characters = name.chars().all(|character| {
        character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
    });
    let valid_separators = !name.starts_with('_') && !name.ends_with('_') && !name.contains("__");
    if name.is_empty() || !valid_characters || !valid_separators {
        return Err(TaskGroupNameError::Invalid);
    }
    Ok(())
}

/// Reports a group name that breaks the snake-case or length rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TaskGroupNameError {
    #[error(
        "use ASCII letters, digits, and single '_' between words, without spaces or dots; '-' is stored as '_', letters as lowercase, and '/' separates nesting levels"
    )]
    Invalid,
    #[error("group names have at most {TASK_GROUP_NAME_LEN_MAX} characters")]
    TooLong,
}

/// Locates a group by its ancestry, root first, such as `docs/api`.
///
/// Names are unique per project, so the leaf alone identifies a group; the ancestors assert, or
/// when assigning create, the parent chain. A path never repeats a name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TaskGroupPath {
    ancestors: Vec<TaskGroupName>,
    leaf: TaskGroupName,
}

impl TaskGroupPath {
    /// Deepest accepted nesting, counting the root group.
    pub const DEPTH_MAX: usize = 8;
    const SEPARATOR: char = '/';

    /// Builds a path from its names, root first.
    pub fn try_new(mut names: Vec<TaskGroupName>) -> Result<Self, TaskGroupPathError> {
        if names.len() > Self::DEPTH_MAX {
            return Err(TaskGroupPathError::TooDeep);
        }
        for (index, name) in names.iter().enumerate() {
            if names[..index].contains(name) {
                return Err(TaskGroupPathError::RepeatedName { name: name.clone() });
            }
        }
        let leaf = names.pop().ok_or(TaskGroupPathError::Empty)?;
        Ok(Self {
            ancestors: names,
            leaf,
        })
    }

    /// A path naming one group without asserting its ancestry.
    #[must_use]
    pub fn from_name(name: TaskGroupName) -> Self {
        Self {
            ancestors: Vec::new(),
            leaf: name,
        }
    }

    /// The group this path names.
    #[must_use]
    pub fn leaf(&self) -> &TaskGroupName {
        &self.leaf
    }

    /// The leaf's parent, when the path asserts one.
    #[must_use]
    pub fn parent(&self) -> Option<&TaskGroupName> {
        self.ancestors.last()
    }

    /// Names from the root group to the leaf.
    pub fn names(&self) -> impl Iterator<Item = &TaskGroupName> {
        self.ancestors.iter().chain(std::iter::once(&self.leaf))
    }

    #[must_use]
    pub fn depth(&self) -> usize {
        self.ancestors.len() + 1
    }
}

impl fmt::Display for TaskGroupPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for ancestor in &self.ancestors {
            write!(formatter, "{ancestor}{}", Self::SEPARATOR)?;
        }
        write!(formatter, "{}", self.leaf)
    }
}

impl FromStr for TaskGroupPath {
    type Err = TaskGroupPathError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let names = raw
            .split(Self::SEPARATOR)
            .map(|segment| {
                TaskGroupName::try_new(segment).map_err(|source| TaskGroupPathError::Name {
                    segment: segment.to_string(),
                    source,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Self::try_new(names)
    }
}

/// Reports a group path that is empty, too deep, repeats a name, or holds an invalid name.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TaskGroupPathError {
    #[error("group path must name at least one group")]
    Empty,
    #[error("group paths nest at most {} groups", TaskGroupPath::DEPTH_MAX)]
    TooDeep,
    #[error("group path repeats {name}")]
    RepeatedName { name: TaskGroupName },
    #[error("invalid group name {segment:?}: {source}")]
    Name {
        segment: String,
        #[source]
        source: TaskGroupNameError,
    },
}

/// Classifies how a blocked task lists: under its blocker, or as its own row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FoldChoice {
    /// A direct continuation of its blocker; folds under it while blocked.
    Followup,
    /// A new piece of work that only waits on its blocker; stays a top-level row.
    Independent,
}

impl FoldChoice {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Followup => "followup",
            Self::Independent => "independent",
        }
    }

    #[must_use]
    pub const fn from_followup(followup: bool) -> Self {
        if followup {
            Self::Followup
        } else {
            Self::Independent
        }
    }

    #[must_use]
    pub const fn is_followup(self) -> bool {
        matches!(self, Self::Followup)
    }
}

impl fmt::Display for FoldChoice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for FoldChoice {
    type Err = ParseFoldChoiceError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw.trim() {
            "followup" => Ok(Self::Followup),
            "independent" => Ok(Self::Independent),
            other => Err(ParseFoldChoiceError {
                raw: other.to_string(),
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid fold choice {raw:?}; use followup or independent")]
pub struct ParseFoldChoiceError {
    raw: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(raw: &str) -> TaskGroupName {
        TaskGroupName::try_new(raw).unwrap()
    }

    #[test]
    fn group_names_normalize_like_tags_and_reject_other_shapes() {
        assert_eq!(name(" Release-Prep ").as_ref(), "release_prep");
        assert_eq!(name("v2_docs").as_ref(), "v2_docs");
        for raw in ["", "_x", "x_", "a__b", "a b", "a/b", "ação"] {
            assert_eq!(
                TaskGroupName::try_new(raw),
                Err(TaskGroupNameError::Invalid),
                "{raw:?}"
            );
        }
        assert!(TaskGroupName::try_new("a".repeat(TASK_GROUP_NAME_LEN_MAX)).is_ok());
        assert_eq!(
            TaskGroupName::try_new("a".repeat(TASK_GROUP_NAME_LEN_MAX + 1)),
            Err(TaskGroupNameError::TooLong)
        );
    }

    #[test]
    fn paths_parse_root_first_and_expose_leaf_and_parent() {
        let path: TaskGroupPath = "docs/Api-v2".parse().unwrap();
        assert_eq!(path.to_string(), "docs/api_v2");
        assert_eq!(path.leaf(), &name("api_v2"));
        assert_eq!(path.parent(), Some(&name("docs")));
        let root: TaskGroupPath = "docs".parse().unwrap();
        assert_eq!(root.parent(), None);
        assert_eq!(root.depth(), 1);
    }

    #[test]
    fn paths_reject_empty_segments_repeats_and_excess_depth() {
        for raw in ["", "docs/", "/docs", "a//b"] {
            assert!(matches!(
                raw.parse::<TaskGroupPath>(),
                Err(TaskGroupPathError::Name { .. })
            ));
        }
        assert!(matches!(
            "a/b/a".parse::<TaskGroupPath>(),
            Err(TaskGroupPathError::RepeatedName { .. })
        ));
        let deepest = (0..TaskGroupPath::DEPTH_MAX)
            .map(|index| format!("g{index}"))
            .collect::<Vec<_>>()
            .join("/");
        assert!(deepest.parse::<TaskGroupPath>().is_ok());
        assert_eq!(
            format!("{deepest}/extra").parse::<TaskGroupPath>(),
            Err(TaskGroupPathError::TooDeep)
        );
        assert_eq!(
            TaskGroupPath::try_new(Vec::new()),
            Err(TaskGroupPathError::Empty)
        );
    }

    #[test]
    fn fold_choices_round_trip_their_names() {
        for choice in [FoldChoice::Followup, FoldChoice::Independent] {
            assert_eq!(choice.as_str().parse::<FoldChoice>().unwrap(), choice);
            assert_eq!(FoldChoice::from_followup(choice.is_followup()), choice);
        }
        assert!("child".parse::<FoldChoice>().is_err());
    }
}
