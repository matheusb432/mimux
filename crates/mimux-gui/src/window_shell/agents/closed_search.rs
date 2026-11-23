//! The Closed list's search over every closed thread the window's server holds, which the server
//! matches and pages, and the rows it found so far.

use mimux_models::agents::{
    AGENT_THREAD_SEARCH_WORDS_MAX, AgentThreadKey, AgentThreadListing, AgentThreadSearch,
};

use super::{AgentOutcome, AgentRequest, AgentRequestId, AgentRequestKind, AgentsPanel, Pending};

/// The search the Closed list runs and what it found.
#[derive(Debug)]
pub(super) struct ClosedSearch {
    /// The words as the owner typed them, which each page asks for again.
    query: String,
    /// Every page read so far, latest closed first.
    pub(super) found: Vec<AgentThreadListing>,
    next_page_token: Option<String>,
    stage: Stage,
}

#[derive(Debug, Eq, PartialEq)]
enum Stage {
    /// Waits for the page this request reads; replies to any other request are dropped.
    Reading(AgentRequestId),
    Read,
    Failed(String),
}

/// The Closed list's search: its words and what it says beside the rows it found.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClosedSearchView {
    pub query: String,
    pub status: ClosedSearchStatus,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ClosedSearchStatus {
    /// The first page is on its way.
    Searching,
    Found {
        /// Whether no closed thread matched.
        none: bool,
        more: ClosedSearchMore,
    },
    Failed(String),
}

/// Whether the server holds more of what the search found than the rows show.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClosedSearchMore {
    None,
    Available,
    Reading,
}

impl ClosedSearch {
    fn reading(&self) -> Option<AgentRequestId> {
        match self.stage {
            Stage::Reading(id) => Some(id),
            Stage::Read | Stage::Failed(_) => None,
        }
    }

    pub(super) fn listing(&self, thread: &AgentThreadKey) -> Option<&AgentThreadListing> {
        self.found
            .iter()
            .find(|listing| listing.thread.key == *thread)
    }

    /// What the list says of the search, `shown` being how many of its rows it shows.
    pub(super) fn view(&self, shown: usize) -> ClosedSearchView {
        let status = match &self.stage {
            Stage::Failed(message) => ClosedSearchStatus::Failed(message.clone()),
            Stage::Reading(_) if self.found.is_empty() => ClosedSearchStatus::Searching,
            Stage::Reading(_) => ClosedSearchStatus::Found {
                none: false,
                more: ClosedSearchMore::Reading,
            },
            Stage::Read => ClosedSearchStatus::Found {
                none: shown == 0,
                more: if self.next_page_token.is_some() {
                    ClosedSearchMore::Available
                } else {
                    ClosedSearchMore::None
                },
            },
        };
        ClosedSearchView {
            query: self.query.clone(),
            status,
        }
    }
}

impl AgentsPanel {
    /// Searches every closed thread for the words in `text`, in place of the newest; text with
    /// no word shows the newest again. `None` when no request is needed.
    pub fn search_closed(&mut self, text: &str) -> Option<AgentRequest> {
        if self
            .closed_search
            .as_ref()
            .is_some_and(|search| search.query == text)
        {
            return None;
        }
        match AgentThreadSearch::parse(text) {
            Ok(None) => {
                self.closed_search = None;
                None
            }
            Ok(Some(_)) => {
                let request = self.request(
                    Pending::SearchClosed,
                    AgentRequestKind::SearchClosed {
                        query: text.to_owned(),
                        page_token: None,
                    },
                );
                self.closed_search = Some(ClosedSearch {
                    query: text.to_owned(),
                    found: Vec::new(),
                    next_page_token: None,
                    stage: Stage::Reading(request.id),
                });
                Some(request)
            }
            Err(_) => {
                self.closed_search = Some(ClosedSearch {
                    query: text.to_owned(),
                    found: Vec::new(),
                    next_page_token: None,
                    stage: Stage::Failed(format!(
                        "Search with at most {AGENT_THREAD_SEARCH_WORDS_MAX} words"
                    )),
                });
                None
            }
        }
    }

    /// Reads the search's next page; `None` when it has none or one is on its way.
    pub fn more_closed(&mut self) -> Option<AgentRequest> {
        let search = self.closed_search.as_ref()?;
        if search.stage != Stage::Read {
            return None;
        }
        let kind = AgentRequestKind::SearchClosed {
            query: search.query.clone(),
            page_token: Some(search.next_page_token.clone()?),
        };
        let request = self.request(Pending::SearchClosed, kind);
        if let Some(search) = &mut self.closed_search {
            search.stage = Stage::Reading(request.id);
        }
        Some(request)
    }

    /// Lands a page the search asked for as `id`, unless a newer search or page replaced it.
    pub(super) fn land_closed_search(&mut self, id: AgentRequestId, outcome: AgentOutcome) {
        let Some(search) = &mut self.closed_search else {
            return;
        };
        if search.reading() != Some(id) {
            return;
        }
        match outcome {
            AgentOutcome::ClosedFound {
                listings,
                next_page_token,
            } => {
                search.found.extend(listings);
                search.next_page_token = next_page_token;
                search.stage = Stage::Read;
            }
            AgentOutcome::Failed(message) => {
                search.stage = Stage::Failed(format!("Couldn't search closed threads: {message}"));
            }
            AgentOutcome::Done
            | AgentOutcome::Resumed(_)
            | AgentOutcome::RevealFailed(_)
            | AgentOutcome::OutsideEveryProject
            | AgentOutcome::Peeked(_)
            | AgentOutcome::Pushed(_)
            | AgentOutcome::PushedAll(_) => search.stage = Stage::Read,
        }
    }
}
