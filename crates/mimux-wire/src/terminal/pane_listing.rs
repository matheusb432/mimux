//! The environment an observing host's `ssh` gives `mimux terminal panes --json`, which has the
//! command keep listing over that one connection.

use std::time::Duration;

/// `1` asks for the panes again, on one line, for each line the command's input carries, in place
/// of one listing. The command ends once its input closes or no request came for
/// [`TERMINAL_PANES_REQUEST_WAIT_MAX`], and its observer opens a new connection when it ended
/// sooner than the observer left. A Mimux that predates the variable ignores it and lists once, so
/// its observer opens a connection for each listing.
pub const TERMINAL_PANES_REPEAT_VARIABLE: &str = "MIMUX_TERMINAL_PANES_REPEAT";

/// How long a repeating listing waits for a request before it ends by itself, so that one whose
/// observer left without its input closing does not stay: an observer gives up a connection to a
/// host that sleeps, and the host's SSH server can hold that connection open once it wakes. An
/// observer that keeps the command asks several times within this, and one that asks later finds
/// the command ended and opens a new connection.
pub const TERMINAL_PANES_REQUEST_WAIT_MAX: Duration = Duration::from_mins(5);

/// Whether the environment a lister reads through `variable` asks it to repeat its listing.
pub fn repeat_requested(variable: impl Fn(&str) -> Option<String>) -> bool {
    variable(TERMINAL_PANES_REPEAT_VARIABLE).is_some_and(|value| value == "1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_variable_set_to_one_asks_for_repeated_listings() {
        let requested = |value: Option<&str>| {
            repeat_requested(|name| {
                (name == TERMINAL_PANES_REPEAT_VARIABLE)
                    .then(|| value.map(str::to_owned))
                    .flatten()
            })
        };
        assert!(requested(Some("1")));
        assert!(!requested(Some("0")));
        assert!(!requested(Some("")));
        assert!(!requested(None));
    }
}
