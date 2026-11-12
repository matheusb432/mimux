//! How a browser page of the app started, which tells a page the system ended apart from one the
//! app or the user reloaded.

/// How the browser reached the page, as its navigation timing reports.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageNavigation {
    Navigate,
    Reload,
    BackForward,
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

/// Why the app replaced its own page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageRestartReason {
    ServerContractChanged,
    ConnectionRestored,
    Paired,
    ComputerSwitched,
    ComputerFellBack,
    ComputerForgotten,
}

/// One page start, as the page reports it to its server.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClientStart {
    pub navigation: PageNavigation,
    pub previous_page_end: PreviousPageEnd,
    /// The reason the previous page gave when the app replaced it.
    pub restart_reason: Option<PageRestartReason>,
}
