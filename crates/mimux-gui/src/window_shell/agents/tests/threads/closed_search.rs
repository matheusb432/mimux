//! The Closed list's search: its requests, the pages they land, and the rows it shows.

use super::*;
use crate::window_shell::agents::{
    AgentRequestId, ClosedSearchMore, ClosedSearchStatus, ClosedSearchView,
};

fn exited(name: &str, owner: &str, minute: i64) -> AgentThread {
    ended(
        thread(name, owner, AgentActivity::Done(None), 5, minute),
        AgentThreadEndReason::SessionEnd,
        minute + 1,
    )
}

fn found(
    panel: &mut AgentsPanel,
    id: AgentRequestId,
    listings: Vec<AgentThreadListing>,
    next_page_token: Option<&str>,
) {
    panel.reply(
        AgentReply {
            id,
            outcome: AgentOutcome::ClosedFound {
                listings,
                next_page_token: next_page_token.map(str::to_owned),
            },
        },
        at(30),
    );
}

fn asked(request: &AgentRequest) -> Option<(&str, Option<&str>)> {
    match &request.kind {
        AgentRequestKind::SearchClosed { query, page_token } => {
            Some((query.as_str(), page_token.as_deref()))
        }
        _ => None,
    }
}

fn status(view: &AgentsPanelView) -> Option<&ClosedSearchStatus> {
    view.closed_search.as_ref().map(|search| &search.status)
}

#[test]
fn a_search_shows_what_the_server_found_in_place_of_the_newest_and_pages_it() {
    let mut panel = panel(Vec::new(), Vec::new());
    panel.observe_threads(history(
        Vec::new(),
        vec![closed_at(exited("newest", "tower", 20), 22)],
    ));

    let first = panel.search_closed("orb").unwrap();
    assert_eq!(asked(&first), Some(("orb", None)));
    assert_eq!(
        panel.search_closed("orb"),
        None,
        "the same words ask nothing again"
    );
    let searching = view(&panel, 30);
    assert_eq!(searching.closed, []);
    assert_eq!(
        searching.closed_search,
        Some(ClosedSearchView {
            query: "orb".to_owned(),
            status: ClosedSearchStatus::Searching,
        })
    );

    found(
        &mut panel,
        first.id,
        vec![
            closed_at(exited("orbit", "tower", 2), 4),
            closed_at(exited("orb", "gus", 1), 3),
        ],
        Some("page-2"),
    );
    let page = view(&panel, 30);
    assert_eq!(sessions(&page.closed), ["orbit", "gus:orb"]);
    assert!(
        page.closed
            .iter()
            .all(|row| row.resumable && row.zone == AgentZone::Closed)
    );
    assert_eq!(
        status(&page),
        Some(&ClosedSearchStatus::Found {
            none: false,
            more: ClosedSearchMore::Available,
        })
    );
    assert!(
        panel.ask_resume(&local_key("orbit")),
        "a found thread resumes from its row"
    );

    let next = panel.more_closed().unwrap();
    assert_eq!(asked(&next), Some(("orb", Some("page-2"))));
    assert_eq!(panel.more_closed(), None, "one page at a time");
    found(
        &mut panel,
        next.id,
        vec![closed_at(exited("orbital", "tower", 0), 1)],
        None,
    );
    let paged = view(&panel, 30);
    assert_eq!(sessions(&paged.closed), ["orbit", "gus:orb", "orbital"]);
    assert_eq!(
        status(&paged),
        Some(&ClosedSearchStatus::Found {
            none: false,
            more: ClosedSearchMore::None,
        })
    );

    assert_eq!(panel.search_closed("  "), None);
    let cleared = view(&panel, 30);
    assert_eq!(sessions(&cleared.closed), ["newest"]);
    assert_eq!(cleared.closed_search, None);
}

#[test]
fn only_the_latest_search_lands_and_a_failure_or_crowded_search_says_why() {
    let mut panel = panel(Vec::new(), Vec::new());
    panel.observe_threads(history(Vec::new(), Vec::new()));
    let earlier = panel.search_closed("orb").unwrap();
    let later = panel.search_closed("orbit").unwrap();
    found(
        &mut panel,
        earlier.id,
        vec![closed_at(exited("orb", "tower", 1), 2)],
        None,
    );
    assert_eq!(
        status(&view(&panel, 30)),
        Some(&ClosedSearchStatus::Searching)
    );

    found(&mut panel, later.id, Vec::new(), None);
    assert_eq!(
        status(&view(&panel, 30)),
        Some(&ClosedSearchStatus::Found {
            none: true,
            more: ClosedSearchMore::None,
        })
    );

    let failing = panel.search_closed("ember").unwrap();
    panel.reply(
        AgentReply {
            id: failing.id,
            outcome: AgentOutcome::Failed("the server did not answer in time".to_owned()),
        },
        at(30),
    );
    assert_eq!(
        status(&view(&panel, 30)),
        Some(&ClosedSearchStatus::Failed(
            "Couldn't search closed threads: the server did not answer in time".to_owned()
        ))
    );

    assert_eq!(panel.search_closed("a b c d e f g h i"), None);
    assert!(matches!(
        status(&view(&panel, 30)),
        Some(ClosedSearchStatus::Failed(_))
    ));
}

#[test]
fn a_found_thread_reopened_leaves_the_results_for_its_new_zone() {
    let mut panel = panel(Vec::new(), Vec::new());
    panel.observe_threads(history(Vec::new(), Vec::new()));
    let search = panel.search_closed("orbit").unwrap();
    found(
        &mut panel,
        search.id,
        vec![closed_at(exited("orbit", "tower", 2), 4)],
        None,
    );

    let reopen = panel.reopen_thread(&local_key("orbit")).unwrap();
    assert_eq!(view(&panel, 30).closed, [], "it leaves at once");
    panel.reply(
        AgentReply {
            id: reopen.id,
            outcome: AgentOutcome::Done,
        },
        at(30),
    );
    panel.observe_threads(history(
        vec![awaiting(exited("orbit", "tower", 2))],
        Vec::new(),
    ));
    let reopened = view(&panel, 30);
    assert_eq!(sessions(&reopened.to_review), ["orbit"]);
    assert_eq!(reopened.closed, []);
}
