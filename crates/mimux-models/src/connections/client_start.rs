//! How a browser page of the app started, which tells a page the system ended apart from one the
//! app or the user reloaded.

/// How the browser reached the page, as its navigation timing reports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageNavigation {
    Navigate,
    Reload,
    BackForward,
}

impl PageNavigation {
    /// The navigation's stable name, which the client event log's readers use.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Navigate => "navigate",
            Self::Reload => "reload",
            Self::BackForward => "back_forward",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Navigate, Self::Reload, Self::BackForward]
            .into_iter()
            .find(|navigation| navigation.as_str() == name)
    }
}

/// How the page before this one in the same browsing session ended.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreviousPageEnd {
    /// No earlier page of the app ran in this browsing session.
    None,
    /// The earlier page unloaded, as a navigation or reload does.
    Unloaded,
    /// The earlier page ended without unloading, as when the system ends its process.
    Vanished,
}

impl PreviousPageEnd {
    /// The end's stable name, which the client event log's readers use.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Unloaded => "unloaded",
            Self::Vanished => "vanished",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::None, Self::Unloaded, Self::Vanished]
            .into_iter()
            .find(|end| end.as_str() == name)
    }
}

/// Why the app replaced its own page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageRestartReason {
    ServerContractChanged,
    ConnectionRestored,
    Paired,
}

impl PageRestartReason {
    /// The reason's stable name, which the client event log's readers use.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ServerContractChanged => "server_contract_changed",
            Self::ConnectionRestored => "connection_restored",
            Self::Paired => "paired",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [
            Self::ServerContractChanged,
            Self::ConnectionRestored,
            Self::Paired,
        ]
        .into_iter()
        .find(|reason| reason.as_str() == name)
    }
}

/// One page start, as the page reports it to its server.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClientStart {
    pub navigation: PageNavigation,
    pub previous_page_end: PreviousPageEnd,
    /// The reason the previous page gave when the app replaced it.
    pub restart_reason: Option<PageRestartReason>,
}
