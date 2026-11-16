//! Session search shared by the native session pickers: matches a query against session, project,
//! and host names, closest first, so a name typed in full ranks first unless it is another host's
//! offer and the search also finds a session to start in its project on this machine.

use std::collections::HashMap;

use crate::fuzzy_match::{find, fold, scattered};

/// What session search reads from a catalog row.
pub trait SearchableSession {
    fn session_name(&self) -> &str;
    /// Identifies the row's project; host offers collapse per project.
    fn project_key(&self) -> &str;
    fn project_name(&self) -> &str;
    /// The host running the session; `None` for this machine.
    fn host_name(&self) -> Option<&str>;
    /// Whether the host's last listing showed the session running.
    fn is_live(&self) -> bool;
    /// Whether the row offers to start the project's session on its host.
    fn is_host_offer(&self) -> bool;
}

impl SearchableSession for super::TerminalCatalogSession {
    fn session_name(&self) -> &str {
        self.session.name().as_ref()
    }

    fn project_key(&self) -> &str {
        self.project.as_ref()
    }

    fn project_name(&self) -> &str {
        self.project_name.as_ref()
    }

    fn host_name(&self) -> Option<&str> {
        self.session.host().map(AsRef::as_ref)
    }

    fn is_live(&self) -> bool {
        self.live
    }

    fn is_host_offer(&self) -> bool {
        self.host_offer
    }
}

/// Ordered from the closest match.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Closeness {
    Exact,
    Prefix,
    Substring,
    Project,
    Host,
    Scattered,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionMatch {
    pub catalog_row: usize,
    /// Character indices of the session name that matched the query.
    pub session_positions: Vec<usize>,
    /// Character indices of the project name that matched the query.
    pub project_positions: Vec<usize>,
    /// Character indices of the remote host that matched the query.
    pub host_positions: Vec<usize>,
    /// For a host offer, the catalog rows of the matched offers of its project, in catalog order;
    /// [`collapse_host_offers`] fills it.
    pub offer_rows: Vec<usize>,
}

impl SessionMatch {
    const fn unhighlighted(catalog_row: usize) -> Self {
        Self {
            catalog_row,
            session_positions: Vec::new(),
            project_positions: Vec::new(),
            host_positions: Vec::new(),
            offer_rows: Vec::new(),
        }
    }
}

/// Returns the sessions matching `query`, closest first, then shortest, with each host offer after
/// the matched rows that start its project's session on this machine; an empty query keeps
/// catalog order.
pub fn rank<S: SearchableSession>(sessions: &[S], query: &str) -> Vec<SessionMatch> {
    let query: Vec<char> = query.trim().chars().map(fold).collect();
    if query.is_empty() {
        return (0..sessions.len())
            .map(SessionMatch::unhighlighted)
            .collect();
    }
    let mut ranked: Vec<(Closeness, usize, SessionMatch)> = sessions
        .iter()
        .enumerate()
        .filter_map(|(catalog_row, entry)| {
            let (closeness, matched) = closeness(entry, &query, catalog_row)?;
            Some((closeness, entry.session_name().chars().count(), matched))
        })
        .collect();
    ranked.sort_by_key(|(closeness, length, matched)| (*closeness, *length, matched.catalog_row));
    host_offers_after_local_starts(
        sessions,
        ranked.into_iter().map(|(_, _, matched)| matched).collect(),
    )
}

/// Moves each host offer ranked above a row that starts its project's session on this machine to
/// right after the last such row, so the closest session to start runs here; other rows keep
/// their order.
fn host_offers_after_local_starts<S: SearchableSession>(
    sessions: &[S],
    ranked: Vec<SessionMatch>,
) -> Vec<SessionMatch> {
    let entry = |matched: &SessionMatch| sessions.get(matched.catalog_row);
    let mut last_local_start_by_project: HashMap<&str, usize> = HashMap::new();
    for (position, matched) in ranked.iter().enumerate() {
        if let Some(entry) = entry(matched)
            && entry.host_name().is_none()
            && !entry.is_live()
        {
            last_local_start_by_project.insert(entry.project_key(), position);
        }
    }
    let anchors: Vec<(usize, bool)> = ranked
        .iter()
        .enumerate()
        .map(|(position, matched)| {
            entry(matched)
                .filter(|entry| entry.is_host_offer())
                .and_then(|offer| last_local_start_by_project.get(offer.project_key()))
                .filter(|local_start| **local_start > position)
                .map_or((position, false), |local_start| (*local_start, true))
        })
        .collect();
    let mut anchored: Vec<((usize, bool), SessionMatch)> =
        anchors.into_iter().zip(ranked).collect();
    anchored.sort_by_key(|(anchor, _)| *anchor);
    anchored.into_iter().map(|(_, matched)| matched).collect()
}

fn closeness<S: SearchableSession>(
    entry: &S,
    query: &[char],
    catalog_row: usize,
) -> Option<(Closeness, SessionMatch)> {
    let session: Vec<char> = entry.session_name().chars().map(fold).collect();
    let span = |start: usize| (start..start + query.len()).collect::<Vec<_>>();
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
            SessionMatch {
                session_positions: span(start),
                ..SessionMatch::unhighlighted(catalog_row)
            },
        ));
    }
    let project: Vec<char> = entry.project_name().chars().map(fold).collect();
    if let Some(start) = find(&project, query) {
        return Some((
            Closeness::Project,
            SessionMatch {
                project_positions: span(start),
                ..SessionMatch::unhighlighted(catalog_row)
            },
        ));
    }
    let host: Vec<char> = entry
        .host_name()
        .into_iter()
        .flat_map(str::chars)
        .map(fold)
        .collect();
    if let Some(start) = find(&host, query) {
        return Some((
            Closeness::Host,
            SessionMatch {
                host_positions: span(start),
                ..SessionMatch::unhighlighted(catalog_row)
            },
        ));
    }
    let positions = scattered(&session, query)?;
    Some((
        Closeness::Scattered,
        SessionMatch {
            session_positions: positions,
            ..SessionMatch::unhighlighted(catalog_row)
        },
    ))
}

/// Keeps one host offer per project where it ranks: the chosen host's when it matched, else the
/// closest. `is_chosen` tells whether an offer is on the host chosen for its project.
pub fn collapse_host_offers<S: SearchableSession>(
    sessions: &[S],
    matches: Vec<SessionMatch>,
    is_chosen: impl Fn(&S) -> bool,
) -> Vec<SessionMatch> {
    let offer = |matched: &SessionMatch| {
        sessions
            .get(matched.catalog_row)
            .filter(|entry| entry.is_host_offer() && entry.host_name().is_some())
    };
    let mut offers_by_project: Vec<(&str, usize, Vec<usize>)> = Vec::new();
    for matched in &matches {
        let Some(entry) = offer(matched) else {
            continue;
        };
        let project = entry.project_key();
        match offers_by_project
            .iter_mut()
            .find(|(candidate, _, _)| *candidate == project)
        {
            Some((_, kept, rows)) => {
                rows.push(matched.catalog_row);
                if is_chosen(entry) {
                    *kept = matched.catalog_row;
                }
            }
            None => {
                offers_by_project.push((project, matched.catalog_row, vec![matched.catalog_row]));
            }
        }
    }
    for (_, _, rows) in &mut offers_by_project {
        rows.sort_unstable();
    }
    matches
        .into_iter()
        .filter_map(|mut matched| {
            let Some(entry) = offer(&matched) else {
                return Some(matched);
            };
            let (_, kept, rows) = offers_by_project
                .iter()
                .find(|(candidate, _, _)| *candidate == entry.project_key())?;
            if *kept != matched.catalog_row {
                return None;
            }
            matched.offer_rows.clone_from(rows);
            Some(matched)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Entry {
        session: &'static str,
        project: &'static str,
        project_name: &'static str,
        host: Option<&'static str>,
        live: bool,
        host_offer: bool,
    }

    impl SearchableSession for Entry {
        fn session_name(&self) -> &str {
            self.session
        }

        fn project_key(&self) -> &str {
            self.project
        }

        fn project_name(&self) -> &str {
            self.project_name
        }

        fn host_name(&self) -> Option<&str> {
            self.host
        }

        fn is_live(&self) -> bool {
            self.live
        }

        fn is_host_offer(&self) -> bool {
            self.host_offer
        }
    }

    const fn entry(session: &'static str, project_name: &'static str) -> Entry {
        Entry {
            session,
            project: project_name,
            project_name,
            host: None,
            live: true,
            host_offer: false,
        }
    }

    fn offer(host: &'static str, session: &'static str, project_name: &'static str) -> Entry {
        Entry {
            host: Some(host),
            live: false,
            host_offer: true,
            ..entry(session, project_name)
        }
    }

    fn catalog() -> Vec<Entry> {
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
        rank(&catalog, query)
            .into_iter()
            .map(|matched| catalog[matched.catalog_row].session)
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
        catalog.push(Entry {
            host: Some("notebook"),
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
    fn host_offers_follow_the_rows_that_start_their_project_on_this_machine() {
        let catalog = vec![
            entry("kite", "Kite"),
            Entry {
                live: false,
                ..entry("kite-1", "Kite")
            },
            entry("kite-2", "Kite"),
            offer("notebook", "kite", "Kite"),
            offer("notebook", "kites", "Kites"),
        ];
        let ranked = |query| {
            rank(&catalog, query)
                .into_iter()
                .map(|matched| matched.catalog_row)
                .collect::<Vec<_>>()
        };

        assert_eq!(ranked("kite"), [0, 4, 1, 3, 2]);
        assert_eq!(ranked("kite-"), [1, 2]);
        assert_eq!(ranked("note"), [3, 4]);
        assert_eq!(ranked(""), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn host_offers_collapse_to_the_chosen_or_closest_host_per_project() {
        let catalog = vec![
            entry("mux", "Mux"),
            offer("notebook", "mux", "Mux"),
            offer("rig", "mux-1", "Mux"),
            offer("notebook", "gtl", "Gateway"),
        ];
        let shown = |query: &str, chosen: &[(&str, &str)]| {
            collapse_host_offers(&catalog, rank(&catalog, query), |entry| {
                chosen
                    .iter()
                    .any(|(project, host)| entry.project == *project && entry.host == Some(*host))
            })
            .into_iter()
            .map(|matched| (matched.catalog_row, matched.offer_rows))
            .collect::<Vec<_>>()
        };
        assert_eq!(
            shown("", &[]),
            [(0, Vec::new()), (1, vec![1, 2]), (3, vec![3])]
        );
        assert_eq!(
            shown("", &[("Mux", "rig")]),
            [(0, Vec::new()), (2, vec![1, 2]), (3, vec![3])]
        );
        assert_eq!(shown("rig", &[("Mux", "notebook")]), [(2, vec![2])]);
    }

    #[test]
    fn collapsed_offers_keep_ranked_rows_and_list_their_alternatives_in_catalog_order() {
        let catalog = vec![
            offer("rig", "session", "Mux"),
            offer("rig", "session", "Gateway"),
            offer("notebook", "session", "Mux"),
            offer("notebook", "session", "Gateway"),
            entry("session", "Other"),
        ];
        let matches = [3, 0, 4, 2, 1, 2, 999]
            .into_iter()
            .map(SessionMatch::unhighlighted)
            .collect();
        let collapsed = collapse_host_offers(&catalog, matches, |entry| {
            entry.project == "Mux" && entry.host == Some("notebook")
        });

        assert_eq!(
            collapsed
                .into_iter()
                .map(|matched| (matched.catalog_row, matched.offer_rows))
                .collect::<Vec<_>>(),
            [
                (3, vec![1, 3]),
                (4, vec![]),
                (2, vec![0, 2, 2]),
                (2, vec![0, 2, 2]),
                (999, vec![]),
            ]
        );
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
