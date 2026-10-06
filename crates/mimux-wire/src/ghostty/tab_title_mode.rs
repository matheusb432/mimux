use mimux_models::TerminalTabTitleMode;
use serde::{Deserialize, Serialize};

/// Names each mode in desktop JSON; the derive fails to compile if the model's variants change.
#[derive(Serialize, Deserialize)]
#[serde(remote = "TerminalTabTitleMode", rename_all = "snake_case")]
pub(super) enum TabTitleModeJson {
    Name,
    Terminal,
    NameAndTerminal,
}
