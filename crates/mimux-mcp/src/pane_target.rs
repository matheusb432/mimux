//! The pane a call reads or types into: a session on this box or a host, and one of its panes.

use mimux_models::{RemoteHost, SessionName, terminal_activity::TerminalPaneId};

use crate::{ToolError, vocabulary};

pub(crate) struct PaneTarget {
    pub(crate) session: SessionName,
    pub(crate) host: Option<RemoteHost>,
    /// Absent for the pane the session shows.
    pub(crate) pane: Option<TerminalPaneId>,
}

impl PaneTarget {
    /// Reads the `session`, `host`, and `pane` fields the pane tools share.
    pub(crate) fn parse(
        session: &str,
        host: Option<&str>,
        pane: Option<&str>,
    ) -> Result<Self, ToolError> {
        Ok(Self {
            session: vocabulary::parse_session(session)?,
            host: host.map(vocabulary::parse_host).transpose()?,
            pane: pane.map(vocabulary::parse_pane).transpose()?,
        })
    }
}
