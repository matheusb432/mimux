//! Interactive multiplexer picker used by sessionless WebSocket connections.
//!
//! [`resolve_choice`] parses input; [`run_pick`] owns terminal and process I/O.

/// What the user's menu input means against the current session list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickAction {
    Quit,
    None,
    New,
    Attach(String),
    Invalid,
}

/// Maps a user's menu input to an action against the current session list.
/// Numbers are 1-based menu indices; anything else attaches by exact name.
pub fn resolve_choice(choice: &str, sessions: &[String]) -> PickAction {
    let c = choice.trim();
    match c {
        "q" => PickAction::Quit,
        "" => PickAction::None,
        "n" => PickAction::New,
        _ => {
            if c.bytes().all(|b| b.is_ascii_digit()) {
                let idx: usize = match c.parse() {
                    Ok(i) => i,
                    Err(_) => return PickAction::Invalid, // Numeric overflow.
                };
                if (1..=sessions.len()).contains(&idx) {
                    return PickAction::Attach(sessions[idx - 1].clone());
                }
                return PickAction::Invalid;
            }
            if sessions.iter().any(|s| s == c) {
                PickAction::Attach(c.to_string())
            } else {
                PickAction::Invalid
            }
        }
    }
}

/// Runs the selected multiplexer picker until `q` or EOF.
///
/// # Errors
///
/// Returns an error when terminal I/O or the selected multiplexer command fails.
pub fn run_pick(
    multiplexer: &dyn mimux_infra::multiplexer::Multiplexer,
    attach: Option<&str>,
) -> anyhow::Result<()> {
    use std::io::{BufRead, Write};

    if let Some(session) = attach {
        multiplexer.attach_or_create(session)?;
        return Ok(());
    }

    let stdin = std::io::stdin();
    let mut line = String::new();
    loop {
        print!("\x1b[2J\x1b[H");
        let sessions = multiplexer
            .live_sessions()
            .into_iter()
            .map(|name| name.as_ref().to_owned())
            .collect::<Vec<_>>();
        println!("=== {} sessions ===", multiplexer.label());
        if sessions.is_empty() {
            println!("  (none running)");
        } else {
            for (i, s) in sessions.iter().enumerate() {
                println!("{:2}) {}", i + 1, s);
            }
        }
        println!("\n  n) new session    q) quit    [number/name] to attach");
        print!("pick: ");
        std::io::stdout().flush()?;

        line.clear();
        if stdin.lock().read_line(&mut line)? == 0 {
            break; // The WebSocket-backed PTY closed.
        }
        match resolve_choice(&line, &sessions) {
            PickAction::Quit => break,
            PickAction::None => {}
            PickAction::New => {
                print!("new session name: ");
                std::io::stdout().flush()?;
                line.clear();
                if stdin.lock().read_line(&mut line)? == 0 {
                    break;
                }
                if let Err(e) = multiplexer.attach_or_create(line.trim()) {
                    println!("{e}");
                    std::thread::sleep(std::time::Duration::from_millis(800));
                }
            }
            PickAction::Attach(target) => {
                if let Err(error) = multiplexer.attach_or_create(&target) {
                    println!("{error}");
                    std::thread::sleep(std::time::Duration::from_millis(800));
                }
            }
            PickAction::Invalid => {
                println!("no such session");
                std::thread::sleep(std::time::Duration::from_millis(800));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choice_q_quits_empty_reloops_n_news() {
        let s = vec!["a".to_string(), "b".to_string()];
        assert_eq!(resolve_choice("q", &s), PickAction::Quit);
        assert_eq!(resolve_choice("", &s), PickAction::None);
        assert_eq!(resolve_choice("  ", &s), PickAction::None);
        assert_eq!(resolve_choice("n", &s), PickAction::New);
    }

    #[test]
    fn choice_number_attaches_one_based() {
        let s = vec!["a".to_string(), "b".to_string()];
        assert_eq!(resolve_choice("1", &s), PickAction::Attach("a".into()));
        assert_eq!(resolve_choice("2", &s), PickAction::Attach("b".into()));
        assert_eq!(resolve_choice("0", &s), PickAction::Invalid);
        assert_eq!(resolve_choice("3", &s), PickAction::Invalid);
    }

    #[test]
    fn choice_name_attaches_unknown_invalid() {
        let s = vec!["a".to_string()];
        assert_eq!(resolve_choice("a", &s), PickAction::Attach("a".into()));
        assert_eq!(resolve_choice("zz", &s), PickAction::Invalid);
    }
}
