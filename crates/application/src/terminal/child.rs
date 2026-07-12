//! Pure child-command policy shared by the process root and the raw terminal
//! attach path.

/// The command sapp-serve runs as the pty child, per mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildSpec {
    pub program: String,
    pub args: Vec<String>,
}

/// The reserved `?term=` name whose PTY is a hermetic `cat` echo.
pub const ECHO_TERM: &str = "__sapp_echo__";

pub fn build_child(attach: Option<&str>, self_exe: &str, mux_bin: &str) -> ChildSpec {
    match attach {
        Some(session) => ChildSpec {
            program: mux_bin.to_string(),
            args: vec!["attach".into(), session.into(), "--create".into()],
        },
        None => ChildSpec {
            program: self_exe.to_string(),
            args: vec!["pick".into()],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplex_runs_self_pick() {
        let spec = build_child(None, "/bin/sapp-serve", "mux-bin");
        assert_eq!(spec.program, "/bin/sapp-serve");
        assert_eq!(spec.args, vec!["pick"]);
    }

    #[test]
    fn mirror_attaches_or_creates_one_mux_session() {
        let spec = build_child(Some("self"), "/bin/sapp-serve", "mux-bin");
        assert_eq!(spec.program, "mux-bin");
        assert_eq!(spec.args, vec!["attach", "self", "--create"]);
    }
}
