use std::{io, path::Path};

use anyhow::Context as _;
use ratatui::crossterm::{
    cursor::Show,
    event::{DisableMouseCapture, EnableMouseCapture},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};

/// Runs `$VISUAL` or `$EDITOR` on `path` in the normal screen, then restores the terminal UI's
/// modes. The caller must stop reading terminal events first so the editor receives every key.
pub(super) async fn edit(path: &Path) -> anyhow::Result<()> {
    let (program, arguments) = command();
    execute!(
        io::stdout(),
        DisableMouseCapture,
        LeaveAlternateScreen,
        Show
    )?;
    disable_raw_mode()?;
    let status = tokio::process::Command::new(&program)
        .args(&arguments)
        .arg(path)
        .status()
        .await;
    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, EnableMouseCapture)?;
    let status = status.with_context(|| format!("could not start the editor `{program}`"))?;
    anyhow::ensure!(
        status.success(),
        "the editor `{program}` exited with {status}"
    );
    Ok(())
}

fn command() -> (String, Vec<String>) {
    let configured = ["VISUAL", "EDITOR"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|value| value.to_string_lossy().trim().to_owned())
        .find(|value| !value.is_empty());
    split(configured.as_deref().unwrap_or(default_editor()))
}

/// Splits an editor setting such as `code --wait` at whitespace into its program and arguments.
fn split(command: &str) -> (String, Vec<String>) {
    let mut words = command.split_whitespace().map(str::to_owned);
    let program = words.next().unwrap_or_else(|| default_editor().to_owned());
    (program, words.collect())
}

const fn default_editor() -> &'static str {
    if cfg!(windows) { "notepad" } else { "vi" }
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn editor_settings_keep_their_arguments() {
        assert_eq!(
            split("code --wait"),
            ("code".to_owned(), vec!["--wait".to_owned()])
        );
        assert_eq!(split("  nano "), ("nano".to_owned(), Vec::new()));
    }
}
