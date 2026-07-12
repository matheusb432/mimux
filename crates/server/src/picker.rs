//! Interactive zellij session picker — the per-connection child in multiplex
//! mode. Pure menu logic (`resolve_choice`) is unit-tested; session listing and
//! attaching delegate to the infra zellij adapter. Side effects (zellij calls,
//! screen I/O) stay in `run_pick`.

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
                    Err(_) => return PickAction::Invalid, // absurdly long digit string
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

/// Runs the interactive picker loop served to each connection. Detaching drops
/// back to this menu; EOF or `q` quits. Attaching to an existing or new name is
/// a single `zellij attach <name> --create` (Spike 1: works nested, over a PTY).
///
/// # Errors
///
/// Returns [`std::io::Error`] when stdin/stdout become unusable.
pub fn run_pick(zellij: &str) -> std::io::Result<()> {
    use std::io::{BufRead, Write};

    use infra::zellij::{attach_or_create, list_sessions};

    let stdin = std::io::stdin();
    let mut line = String::new();
    loop {
        print!("\x1b[2J\x1b[H");
        let sessions = list_sessions(zellij);
        println!("=== zellij sessions ===");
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
            break; // EOF: the connection went away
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
                if let Err(e) = attach_or_create(zellij, line.trim()) {
                    println!("{e}");
                    std::thread::sleep(std::time::Duration::from_millis(800));
                }
            }
            PickAction::Attach(target) => {
                // returns here on detach; target came from the live list.
                let _ = attach_or_create(zellij, &target);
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
