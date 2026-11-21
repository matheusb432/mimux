//! Task search for the native task picker: matches a query against task IDs, in any form pwf
//! accepts for one, and titles, closest first, so a typed ID always ranks first.

use std::borrow::Borrow;

use crate::{
    fuzzy_match::{find, fold, scattered},
    task_tracker::TrackedTask,
};

/// Ordered from the closest match.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Closeness {
    Id,
    IdPrefix,
    IdSubstring,
    TitlePrefix,
    TitleSubstring,
    Scattered,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrackedTaskMatch {
    /// The task's index in the ranked tasks.
    pub task: usize,
    /// Character indices of the task ID that matched the query.
    pub id_positions: Vec<usize>,
    /// Character indices of the title that matched the query.
    pub title_positions: Vec<usize>,
}

impl TrackedTaskMatch {
    const fn unhighlighted(task: usize) -> Self {
        Self {
            task,
            id_positions: Vec::new(),
            title_positions: Vec::new(),
        }
    }
}

/// Returns the tasks matching `query`, closest first, ties in the given order; an empty query
/// keeps the given order.
///
/// IDs match without regard to case, separators, or the number's leading zeros, so `abc12`,
/// `ABC-0012`, `abc-12`, and `abc 12` all name `ABC-0012`.
pub fn rank<T: Borrow<TrackedTask>>(tasks: &[T], query: &str) -> Vec<TrackedTaskMatch> {
    let typed: Vec<char> = query.trim().chars().map(fold).collect();
    if typed.is_empty() {
        return (0..tasks.len())
            .map(TrackedTaskMatch::unhighlighted)
            .collect();
    }
    let query = Query {
        id: id_key(query)
            .into_iter()
            .map(|(character, _)| character)
            .collect(),
        compact: typed
            .iter()
            .copied()
            .filter(|character| !character.is_whitespace())
            .collect(),
        typed,
    };
    let mut ranked: Vec<(Closeness, TrackedTaskMatch)> = tasks
        .iter()
        .enumerate()
        .filter_map(|(index, task)| closeness(task.borrow(), &query, index))
        .collect();
    ranked.sort_by_key(|(closeness, _)| *closeness);
    ranked.into_iter().map(|(_, matched)| matched).collect()
}

struct Query {
    /// As typed, folded and trimmed.
    typed: Vec<char>,
    /// As an ID key, which may be empty.
    id: Vec<char>,
    /// Without whitespace, for scattered title matches.
    compact: Vec<char>,
}

fn closeness(
    task: &TrackedTask,
    query: &Query,
    index: usize,
) -> Option<(Closeness, TrackedTaskMatch)> {
    let id = id_key(task.id.as_ref());
    let id_chars: Vec<char> = id.iter().map(|(character, _)| *character).collect();
    let has_id_query = !query.id.is_empty();
    if has_id_query && let Some(start) = find(&id_chars, &query.id) {
        let closeness = if id_chars.len() == query.id.len() {
            Closeness::Id
        } else if start == 0 {
            Closeness::IdPrefix
        } else {
            Closeness::IdSubstring
        };
        return Some((
            closeness,
            TrackedTaskMatch {
                id_positions: original_positions(&id, start..start + query.id.len()),
                ..TrackedTaskMatch::unhighlighted(index)
            },
        ));
    }
    let title: Vec<char> = task.title.as_ref().chars().map(fold).collect();
    if let Some(start) = find(&title, &query.typed) {
        let closeness = if start == 0 {
            Closeness::TitlePrefix
        } else {
            Closeness::TitleSubstring
        };
        return Some((
            closeness,
            TrackedTaskMatch {
                title_positions: (start..start + query.typed.len()).collect(),
                ..TrackedTaskMatch::unhighlighted(index)
            },
        ));
    }
    if has_id_query && let Some(positions) = scattered(&id_chars, &query.id) {
        return Some((
            Closeness::Scattered,
            TrackedTaskMatch {
                id_positions: original_positions(&id, positions),
                ..TrackedTaskMatch::unhighlighted(index)
            },
        ));
    }
    let positions = scattered(&title, &query.compact)?;
    Some((
        Closeness::Scattered,
        TrackedTaskMatch {
            title_positions: positions,
            ..TrackedTaskMatch::unhighlighted(index)
        },
    ))
}

/// The indices in the ID's text of the characters at `key_positions` of its key.
fn original_positions(
    key: &[(char, usize)],
    key_positions: impl IntoIterator<Item = usize>,
) -> Vec<usize> {
    key_positions
        .into_iter()
        .filter_map(|position| key.get(position).map(|(_, original)| *original))
        .collect()
}

/// The ID's letters and digits, folded, without the leading zeros of each number, each with its
/// character index in `text`: `ABC-0012` keys as `abc12`.
fn id_key(text: &str) -> Vec<(char, usize)> {
    let characters: Vec<char> = text.chars().collect();
    let mut key = Vec::with_capacity(characters.len());
    let mut number_started = false;
    for (index, character) in characters.iter().copied().enumerate() {
        if character.is_ascii_digit() {
            let more_digits = characters.get(index + 1).is_some_and(char::is_ascii_digit);
            if !number_started && character == '0' && more_digits {
                continue;
            }
            number_started = true;
        } else {
            number_started = false;
            if !character.is_alphanumeric() {
                continue;
            }
        }
        key.push((fold(character), index));
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        agents::AgentTaskId,
        task_tracker::{TrackedTaskBody, TrackedTaskTitle},
    };

    fn task(id: &str, title: &str) -> TrackedTask {
        TrackedTask {
            id: AgentTaskId::try_new(id.to_owned()).unwrap(),
            title: TrackedTaskTitle::try_new(title.to_owned()).unwrap(),
            effort: None,
            priority: None,
            created_on: jiff::civil::date(2026, 11, 1),
            blocked_by: Vec::new(),
            claim: None,
            group: None,
            body: TrackedTaskBody::from_text(String::new()),
        }
    }

    fn tasks() -> Vec<TrackedTask> {
        vec![
            task("ABC-1266", "archive old notes"),
            task("ABC-0266", "merge duplicate rows"),
            task("ABC-0026", "abc 266 notes"),
            task("XYZ-0378", "draft session layout"),
            task("QRS-0246", "session options"),
        ]
    }

    fn ranked(query: &str) -> Vec<String> {
        let tasks = tasks();
        rank(&tasks, query)
            .into_iter()
            .map(|matched| tasks[matched.task].id.to_string())
            .collect()
    }

    #[test]
    fn every_form_of_an_id_finds_it_first() {
        for query in ["abc266", "ABC-0266", "abc-266", "abc 266", " Abc-266 "] {
            assert_eq!(ranked(query)[0], "ABC-0266", "{query:?}");
        }
        let tasks = tasks();
        assert_eq!(rank(&tasks, "abc 266")[0].id_positions, [0, 1, 2, 5, 6, 7]);
    }

    #[test]
    fn ids_rank_before_titles_and_ties_keep_the_given_order() {
        assert_eq!(
            ranked("abc26"),
            ["ABC-0026", "ABC-0266", "ABC-1266"],
            "the whole ID, then IDs it starts, then IDs holding its characters apart"
        );
        assert_eq!(
            ranked("266"),
            ["ABC-1266", "ABC-0266", "ABC-0026"],
            "IDs holding the query, then the title holding it"
        );
        assert_eq!(ranked("session"), ["QRS-0246", "XYZ-0378"]);
        assert_eq!(ranked("mg dup"), ["ABC-0266"]);
        assert_eq!(ranked(""), ranked("  "));
        assert_eq!(ranked("").len(), 5);
        assert_eq!(ranked("zzz"), Vec::<String>::new());
    }

    #[test]
    fn matches_report_the_characters_to_highlight() {
        let tasks = tasks();
        let session = rank(&tasks, "session");
        assert_eq!(session[1].title_positions, [6, 7, 8, 9, 10, 11, 12]);
        assert_eq!(session[1].id_positions, Vec::<usize>::new());
        let scattered = rank(&tasks, "xy378");
        assert_eq!(scattered[0].id_positions, [0, 1, 5, 6, 7]);
    }
}
