use std::collections::HashMap;

use mimux_wire::ghostty::SessionEntry;

/// Ordered from the closest match; a name typed in full always ranks first.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Closeness {
    Exact,
    Prefix,
    Substring,
    Project,
    Host,
    Scattered,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct SessionMatch {
    pub catalog_row: usize,
    /// Character indices of the session name that matched the query.
    pub session_positions: Vec<usize>,
    /// Character indices of the project name that matched the query.
    pub project_positions: Vec<usize>,
    /// Character indices of the remote host that matched the query.
    pub host_positions: Vec<usize>,
    /// For a host offer, the matched hosts offering its project, in catalog order.
    pub offer_hosts: Vec<String>,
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
                host_positions: Vec::new(),
                offer_hosts: Vec::new(),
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
        host_positions: Vec::new(),
        offer_hosts: Vec::new(),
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
    let host: Vec<char> = entry
        .host
        .iter()
        .flat_map(|host| host.chars())
        .map(fold)
        .collect();
    if let Some(start) = find(&host, query) {
        return Some((
            Closeness::Host,
            SessionMatch {
                host_positions: (start..start + query.len()).collect(),
                ..matched(Vec::new(), Vec::new())
            },
        ));
    }
    let positions = scattered(&session, query)?;
    Some((Closeness::Scattered, matched(positions, Vec::new())))
}

/// Keeps one host offer per project where it ranks: the chosen host's when it matched, else the
/// closest.
pub(super) fn collapse_host_offers(
    sessions: &[SessionEntry],
    matches: Vec<SessionMatch>,
    chosen_hosts: &HashMap<String, String>,
) -> Vec<SessionMatch> {
    let offer = |matched: &SessionMatch| {
        let entry = sessions
            .get(matched.catalog_row)
            .filter(|entry| entry.host_offer)?;
        Some((entry, entry.host.clone()?))
    };
    let mut hosts_by_project: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    let mut kept_rows: HashMap<String, usize> = HashMap::new();
    for matched in &matches {
        let Some((entry, host)) = offer(matched) else {
            continue;
        };
        let is_chosen = chosen_hosts.get(&entry.project) == Some(&host);
        hosts_by_project
            .entry(entry.project.clone())
            .or_default()
            .push((matched.catalog_row, host));
        if is_chosen || !kept_rows.contains_key(&entry.project) {
            kept_rows.insert(entry.project.clone(), matched.catalog_row);
        }
    }
    matches
        .into_iter()
        .filter_map(|mut matched| {
            let Some((entry, _)) = offer(&matched) else {
                return Some(matched);
            };
            if kept_rows.get(&entry.project) != Some(&matched.catalog_row) {
                return None;
            }
            let mut hosts = hosts_by_project.remove(&entry.project).unwrap_or_default();
            hosts.sort_by_key(|(catalog_row, _)| *catalog_row);
            matched.offer_hosts = hosts.into_iter().map(|(_, host)| host).collect();
            Some(matched)
        })
        .collect()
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
            in_profile: true,
            color: String::new(),
            host: None,
            host_offer: false,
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
    fn remote_sessions_match_their_host_after_local_names_and_projects() {
        let mut catalog = catalog();
        catalog.push(SessionEntry {
            host: Some("notebook".to_owned()),
            ..entry("gtl-3", "Gateway")
        });
        let ranked = rank(&catalog, "note");
        assert_eq!(
            ranked
                .iter()
                .map(|matched| matched.catalog_row)
                .collect::<Vec<_>>(),
            [4, 6]
        );
        assert_eq!(ranked[1].host_positions, [0, 1, 2, 3]);
        assert_eq!(rank(&catalog, "gtl-3")[0].catalog_row, 6);
    }

    #[test]
    fn host_offers_collapse_to_the_chosen_or_closest_host_per_project() {
        let offer = |host: &str, session: &str, project_name: &str| SessionEntry {
            host: Some(host.to_owned()),
            host_offer: true,
            project: project_name.to_owned(),
            ..entry(session, project_name)
        };
        let catalog = vec![
            entry("mux", "Mux"),
            offer("notebook", "mux", "Mux"),
            offer("rig", "mux-1", "Mux"),
            offer("notebook", "gtl", "Gateway"),
        ];
        let shown = |query: &str, chosen: &[(&str, &str)]| {
            let chosen = chosen
                .iter()
                .map(|(project, host)| ((*project).to_owned(), (*host).to_owned()))
                .collect();
            collapse_host_offers(&catalog, rank(&catalog, query), &chosen)
                .into_iter()
                .map(|matched| (matched.catalog_row, matched.offer_hosts))
                .collect::<Vec<_>>()
        };
        let hosts = |hosts: &[&str]| hosts.iter().map(|host| (*host).to_owned()).collect();
        assert_eq!(
            shown("", &[]),
            [
                (0, Vec::new()),
                (1, hosts(&["notebook", "rig"])),
                (3, hosts(&["notebook"]))
            ]
        );
        assert_eq!(
            shown("", &[("Mux", "rig")]),
            [
                (0, Vec::new()),
                (2, hosts(&["notebook", "rig"])),
                (3, hosts(&["notebook"]))
            ]
        );
        assert_eq!(shown("rig", &[("Mux", "notebook")]), [(2, hosts(&["rig"]))]);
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
