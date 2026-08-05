use mimux_models::SessionName;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TerminalTarget {
    pub name: SessionName,
    pub cwd: Option<String>,
}
