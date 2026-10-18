//! Interactive multiplexer picker used by sessionless WebTransport connections.
//!
//! [`resolve_choice`] parses input; [`run_pick`] owns terminal and process I/O.

use mimux_models::SessionName;

/// What the user's menu input means against the current session list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickAction {
    Quit,
    None,
    New,
    Attach(SessionName),
    Invalid,
}

/// Maps a user's menu input to an action against the current session list.
/// Numbers are 1-based menu indices; anything else attaches by exact name.
#[must_use]
pub fn resolve_choice(choice: &str, sessions: &[SessionName]) -> PickAction {
    let c = choice.trim();
    match c {
        "q" => PickAction::Quit,
        "" => PickAction::None,
        "n" => PickAction::New,
        _ => resolve_candidate(c, sessions),
    }
}

fn resolve_candidate(candidate: &str, sessions: &[SessionName]) -> PickAction {
    if candidate.bytes().all(|byte| byte.is_ascii_digit()) {
        return candidate
            .parse::<usize>()
            .ok()
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| sessions.get(index))
            .map_or(PickAction::Invalid, |session| {
                PickAction::Attach(session.clone())
            });
    }
    sessions
        .iter()
        .find(|session| session.as_ref() == candidate)
        .map_or(PickAction::Invalid, |session| {
            PickAction::Attach(session.clone())
        })
}

enum PickLoop {
    Continue,
    Stop,
}

fn render_sessions(label: &str, sessions: &[SessionName]) {
    println!("=== {label} sessions ===");
    if sessions.is_empty() {
        println!("  (none running)");
        return;
    }
    for (index, session) in sessions.iter().enumerate() {
        println!("{:2}) {}", index + 1, session);
    }
}

fn attach_or_report(multiplexer: &dyn mimux_infra::multiplexer::Multiplexer, target: &SessionName) {
    if let Err(error) = multiplexer.attach_or_create(target) {
        println!("{error}");
        std::thread::sleep(std::time::Duration::from_millis(800));
    }
}

fn prompt_new_session(
    stdin: &std::io::Stdin,
    line: &mut String,
    multiplexer: &dyn mimux_infra::multiplexer::Multiplexer,
) -> anyhow::Result<PickLoop> {
    use std::io::{BufRead as _, Write as _};

    print!("new session name: ");
    std::io::stdout().flush()?;
    line.clear();
    if stdin.lock().read_line(line)? == 0 {
        return Ok(PickLoop::Stop);
    }
    match SessionName::normalize(std::mem::take(line)) {
        Ok(name) => attach_or_report(multiplexer, &name),
        Err(error) => println!("{error}"),
    }
    Ok(PickLoop::Continue)
}

fn handle_pick_action(
    action: PickAction,
    stdin: &std::io::Stdin,
    line: &mut String,
    multiplexer: &dyn mimux_infra::multiplexer::Multiplexer,
) -> anyhow::Result<PickLoop> {
    match action {
        PickAction::Quit => Ok(PickLoop::Stop),
        PickAction::None => Ok(PickLoop::Continue),
        PickAction::New => prompt_new_session(stdin, line, multiplexer),
        PickAction::Attach(target) => {
            attach_or_report(multiplexer, &target);
            Ok(PickLoop::Continue)
        }
        PickAction::Invalid => {
            println!("no such session");
            std::thread::sleep(std::time::Duration::from_millis(800));
            Ok(PickLoop::Continue)
        }
    }
}

fn run_pick_iteration(
    stdin: &std::io::Stdin,
    line: &mut String,
    multiplexer: &dyn mimux_infra::multiplexer::Multiplexer,
) -> anyhow::Result<PickLoop> {
    use std::io::{BufRead as _, Write as _};

    let sessions = multiplexer.session_names()?;
    print!("\x1b[2J\x1b[H");
    render_sessions(multiplexer.label(), &sessions);
    println!("\n  n) new session    q) quit    [number/name] to attach");
    print!("pick: ");
    std::io::stdout().flush()?;

    line.clear();
    if stdin.lock().read_line(line)? == 0 {
        return Ok(PickLoop::Stop);
    }
    handle_pick_action(resolve_choice(line, &sessions), stdin, line, multiplexer)
}

/// Runs the selected multiplexer picker until `q` or EOF.
///
/// # Errors
///
/// Returns an error when terminal I/O or the selected multiplexer command fails.
pub fn run_pick(
    multiplexer: &dyn mimux_infra::multiplexer::Multiplexer,
    attach: Option<&SessionName>,
) -> anyhow::Result<()> {
    if let Some(session) = attach {
        multiplexer.attach_or_create(session)?;
        return Ok(());
    }

    let stdin = std::io::stdin();
    let mut line = String::new();
    while let PickLoop::Continue = run_pick_iteration(&stdin, &mut line, multiplexer)? {}
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choice_q_quits_empty_reloops_n_news() {
        let s = vec![
            SessionName::try_new("a".to_owned()).unwrap(),
            SessionName::try_new("b".to_owned()).unwrap(),
        ];
        assert_eq!(resolve_choice("q", &s), PickAction::Quit);
        assert_eq!(resolve_choice("", &s), PickAction::None);
        assert_eq!(resolve_choice("  ", &s), PickAction::None);
        assert_eq!(resolve_choice("n", &s), PickAction::New);
    }

    #[test]
    fn choice_number_attaches_one_based() {
        let s = vec![
            SessionName::try_new("a".to_owned()).unwrap(),
            SessionName::try_new("b".to_owned()).unwrap(),
        ];
        assert_eq!(resolve_choice("1", &s), PickAction::Attach(s[0].clone()));
        assert_eq!(resolve_choice("2", &s), PickAction::Attach(s[1].clone()));
        assert_eq!(resolve_choice("0", &s), PickAction::Invalid);
        assert_eq!(resolve_choice("3", &s), PickAction::Invalid);
    }

    #[test]
    fn choice_name_attaches_unknown_invalid() {
        let s = vec![SessionName::try_new("a".to_owned()).unwrap()];
        assert_eq!(resolve_choice("a", &s), PickAction::Attach(s[0].clone()));
        assert_eq!(resolve_choice("zz", &s), PickAction::Invalid);
    }
}
