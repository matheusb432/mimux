use mimux_wire::ghostty::SessionEntry;

/// Ordered from the closest match; a name typed in full always ranks first.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Closeness {
    Exact,
    Prefix,
    Substring,
    Project,
    Scattered,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct SessionMatch {
    pub catalog_row: usize,
    /// Character indices of the session name that matched the query.
    pub session_positions: Vec<usize>,
    /// Character indices of the project name that matched the query.
    pub project_positions: Vec<usize>,
}

/// Returns the sessions matching `query`, closest first; an empty query keeps catalog order.
pub(super) fn rank(sessions: &[SessionEntry], query: &str) -> Vec<SessionMatch> {
    let query: Vec<char> = query.trim().chars().map(fold).collect();
    if query.is_empty() {
        return (0..sessions.len())
            .map(|catalog_row| SessionMatch {
                catalog_row,
                session_positions: Vec::new(),
                project_positions: Vec::new(),
            })
            .collect();
    }
    let mut ranked: Vec<(Closeness, usize, SessionMatch)> = sessions
        .iter()
        .enumerate()
        .filter_map(|(catalog_row, entry)| {
            let (closeness, matched) = closeness(entry, &query, catalog_row)?;
            Some((closeness, entry.session.chars().count(), matched))
        })
        .collect();
    ranked.sort_by_key(|(closeness, length, matched)| (*closeness, *length, matched.catalog_row));
    ranked.into_iter().map(|(_, _, matched)| matched).collect()
}

fn closeness(
    entry: &SessionEntry,
    query: &[char],
    catalog_row: usize,
) -> Option<(Closeness, SessionMatch)> {
    let session: Vec<char> = entry.session.chars().map(fold).collect();
    let matched = |session_positions, project_positions| SessionMatch {
        catalog_row,
        session_positions,
        project_positions,
    };
    if let Some(start) = find(&session, query) {
        let closeness = if session.len() == query.len() {
            Closeness::Exact
        } else if start == 0 {
            Closeness::Prefix
        } else {
            Closeness::Substring
        };
        return Some((
            closeness,
            matched((start..start + query.len()).collect(), Vec::new()),
        ));
    }
    let project: Vec<char> = entry.project_name.chars().map(fold).collect();
    if let Some(start) = find(&project, query) {
        return Some((
            Closeness::Project,
            matched(Vec::new(), (start..start + query.len()).collect()),
        ));
    }
    let positions = scattered(&session, query)?;
    Some((Closeness::Scattered, matched(positions, Vec::new())))
}

fn find(haystack: &[char], needle: &[char]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Matches the query's characters in order with gaps, taking each at its earliest position.
fn scattered(haystack: &[char], needle: &[char]) -> Option<Vec<usize>> {
    let mut positions = Vec::with_capacity(needle.len());
    let mut start = 0;
    for character in needle {
        let offset = haystack
            .get(start..)?
            .iter()
            .position(|candidate| candidate == character)?;
        positions.push(start + offset);
        start += offset + 1;
    }
    Some(positions)
}

/// Lowercases to one character so match positions stay aligned with the original text.
fn fold(character: char) -> char {
    character.to_lowercase().next().unwrap_or(character)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(session: &str, project_name: &str) -> SessionEntry {
        SessionEntry {
            project: "P".to_owned(),
            project_name: project_name.to_owned(),
            session: session.to_owned(),
            live: false,
            color: String::new(),
        }
    }

    fn catalog() -> Vec<SessionEntry> {
        vec![
            entry("mux-1", "Mux"),
            entry("mux", "Mux"),
            entry("gtl", "Gateway"),
            entry("gtl-1", "Gateway"),
            entry("notes", "Mux docs"),
            entry("mux-2", "Mux"),
        ]
    }

    fn sessions(query: &str) -> Vec<&'static str> {
        let catalog = catalog();
        let names = ["mux-1", "mux", "gtl", "gtl-1", "notes", "mux-2"];
        rank(&catalog, query)
            .into_iter()
            .map(|matched| names[matched.catalog_row])
            .collect()
    }

    #[test]
    fn typed_names_rank_exact_then_prefix_then_substring_then_project_then_scattered() {
        assert_eq!(sessions("mux"), ["mux", "mux-1", "mux-2", "notes"]);
        assert_eq!(sessions("GTL-1"), ["gtl-1"]);
        assert_eq!(sessions("-1"), ["mux-1", "gtl-1"]);
        assert_eq!(sessions("gt1"), ["gtl-1"]);
        assert_eq!(
            sessions("  "),
            ["mux-1", "mux", "gtl", "gtl-1", "notes", "mux-2"]
        );
        assert_eq!(sessions("zz"), Vec::<&str>::new());
    }

    #[test]
    fn matches_report_the_characters_to_highlight() {
        let catalog = catalog();
        let ranked = rank(&catalog, "gt1");
        assert_eq!(ranked[0].session_positions, [0, 1, 4]);
        let ranked = rank(&catalog, "docs");
        assert_eq!(ranked[0].session_positions, Vec::<usize>::new());
        assert_eq!(ranked[0].project_positions, [4, 5, 6, 7]);
    }
}
