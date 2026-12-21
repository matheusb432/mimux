//! `mimux tmux`: the tmux bindings that give tmux sessions the keys and marks Mimux's clients
//! describe, and `open-link`, which their Ctrl+click binding runs.

pub(crate) mod install;

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use clap::{
    Args, Subcommand,
    builder::{OsStringValueParser, TypedValueParser as _},
};
use mimux_client::local_server::{
    self,
    open_link::{
        LinkOpenerChoice, OpenLinkError, OpenLinkSettingReadError, OpenerErrorOutput, open_link,
    },
};
use mimux_models::{
    files::{AbsolutePath, AbsolutePathError},
    terminal::{LinkClick, LinkClickOrigin, shell_word},
};

use crate::{error::Error, output::Outcome};

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    #[command(subcommand)]
    command: TmuxCommand,
}

#[derive(Debug, Subcommand)]
enum TmuxCommand {
    /// Print optional tmux bindings for Mimux's keys and marks, to save and source from tmux's
    /// configuration: Ctrl+click opens links and paths, Ctrl+Shift+click swaps panes, Ctrl+Q quits
    /// a coding agent, Alt+w toggles a scratch popup, and the status line marks scratch sessions.
    Config,
    /// Install Alt+w and Ctrl+Q in tmux, keeping existing bindings.
    Install,
    /// Open the link or path a Ctrl+click in a tmux pane names, as mimux-gui opens one: through
    /// the command `gui.open_link` names in Mimux's configuration, which receives these options,
    /// else through the platform's opener. The bindings `config` prints run it. An opener still
    /// running after the wait bound is left running and counts as opened.
    OpenLink(OpenLinkArguments),
}

#[derive(Debug, Args)]
struct OpenLinkArguments {
    /// The hyperlink a program attached to the clicked cell (OSC 8), which opens in preference to
    /// the line's text.
    #[arg(long, default_value = "")]
    hyperlink: String,
    /// The text of the clicked line.
    #[arg(long, default_value = "")]
    line: String,
    /// The clicked cell's zero-based display column within the line.
    #[arg(long, default_value_t = 0)]
    column: u16,
    /// The absolute folder of the clicked pane, which relative paths resolve against; empty when
    /// it is unknown, as tmux leaves it for some panes.
    #[arg(
        long,
        value_name = "FOLDER",
        default_value = "",
        value_parser = OsStringValueParser::new().try_map(PaneFolder::from_argument),
    )]
    directory: PaneFolder,
    /// Open only web links, for a click in another machine's terminal.
    #[arg(long)]
    web_only: bool,
    /// Open through the platform's opener even when `gui.open_link` names a command, as that
    /// command does to hand a click back to Mimux.
    #[arg(long)]
    platform_opener: bool,
}

/// The clicked pane's folder, as `--directory` gives it.
#[derive(Clone, Debug)]
struct PaneFolder(Option<AbsolutePath>);

impl PaneFolder {
    fn from_argument(argument: OsString) -> Result<Self, AbsolutePathError> {
        if argument.is_empty() {
            return Ok(Self(None));
        }
        AbsolutePath::try_new(PathBuf::from(argument)).map(|folder| Self(Some(folder)))
    }
}

pub(crate) async fn run(arguments: Arguments) -> Result<Outcome, Error> {
    match arguments.command {
        TmuxCommand::Install => {
            crate::lifecycle::require_multiplexer(mimux_models::TerminalMultiplexer::Tmux)?;
            install::install().map(Outcome::success)
        }
        TmuxCommand::Config => {
            let mimux = std::env::current_exe().map_err(|error| {
                Error::Unexpected(format!("locating the mimux executable failed: {error}"))
            })?;
            Ok(Outcome::success(tmux_bindings(&mimux)?))
        }
        TmuxCommand::OpenLink(arguments) => open_clicked_link(arguments).await,
    }
}

async fn open_clicked_link(arguments: OpenLinkArguments) -> Result<Outcome, Error> {
    let click = LinkClick {
        hyperlink: Some(arguments.hyperlink).filter(|hyperlink| !hyperlink.is_empty()),
        line: arguments.line,
        column: arguments.column,
    };
    let origin = if arguments.web_only {
        LinkClickOrigin::OtherHost
    } else {
        LinkClickOrigin::ThisMachine {
            folder: arguments.directory.0,
        }
    };
    let choice = if arguments.platform_opener {
        LinkOpenerChoice::Platform
    } else {
        LinkOpenerChoice::read(&local_server::configuration_path()?).map_err(setting_error)?
    };
    // tmux shows what `run-shell` writes in the pane, and a browser the opener starts would keep
    // writing there.
    open_link(&choice, &click, &origin, OpenerErrorOutput::Discarded)
        .await
        .map_err(|error| opening_error(&error))?;
    Ok(Outcome::silent())
}

fn setting_error(error: OpenLinkSettingReadError) -> Error {
    match error {
        OpenLinkSettingReadError::Configuration(error) => error.into(),
        OpenLinkSettingReadError::TableInvalid(_)
        | OpenLinkSettingReadError::CommandInvalid { .. } => {
            Error::InvalidInvocation(error.to_string())
        }
    }
}

fn opening_error(error: &OpenLinkError) -> Error {
    match error {
        OpenLinkError::Spawn { .. } | OpenLinkError::NoPlatformOpener => {
            Error::Unavailable(error.to_string())
        }
        OpenLinkError::CommandNestedTooDeep { .. } => Error::InvalidInvocation(error.to_string()),
        OpenLinkError::PathUnresolved { .. }
        | OpenLinkError::Wait(_)
        | OpenLinkError::Failed { .. } => Error::Unexpected(error.to_string()),
    }
}

/// What Ctrl+Q runs: Ctrl+D for Codex, and Ctrl+C, Ctrl+D, Ctrl+D for Claude Code, whose Ctrl+C
/// first stops a turn or clears a draft, in the foreground of the pane, else Ctrl+Q. A process in
/// the foreground of the pane's terminal shows `+` in its state, so Codex counts while its
/// launcher leads the group under another name.
const QUIT_AGENT_BLOCK: &str = r#"{
  if-shell "ps -o comm=,stat= -t #{q:pane_tty} | grep -Eq '^codex[[:space:]]+[^[:space:]]*[+]'" {
    send-keys C-d
  } {
    if-shell "ps -o comm=,stat= -t #{q:pane_tty} | grep -Eq '^claude[[:space:]]+[^[:space:]]*[+]'" {
      send-keys C-c C-d C-d
    } {
      send-keys C-q
    }
  }
}"#;

const SCRATCH_COMMAND: &str = r##"if-shell -F "#{m:scratch-*,#{session_name}}" detach-client {
  run-shell -C "display-popup -w 100% -h 100% -d \"#{q:pane_current_path}\" -E tmux new-session -A -s \"scratch-#{q:session_name}\""
}"##;

/// tmux's configuration lines for Mimux's keys and marks, whose Ctrl+click binding runs `mimux`.
fn tmux_bindings(mimux: &Path) -> Result<String, Error> {
    let mimux = mimux.to_str().ok_or_else(|| {
        Error::Unexpected(format!(
            "the mimux executable's path is not UTF-8: {}",
            mimux.display()
        ))
    })?;
    let open_link = format!(
        "{} tmux open-link --hyperlink=#{{q:mouse_hyperlink}} --line=#{{q:mouse_line}} \
         --column=#{{mouse_x}} --directory=#{{q:pane_current_path}}",
        shell_word(mimux).replace('#', "##")
    );
    Ok(format!(
        r##"# Mimux's tmux bindings, which `mimux tmux config` prints. Source this file from tmux's
# configuration, before settings of your own that should replace these, such as status-left.

# The mouse bindings need tmux's mouse support.
set -g mouse on

# Ctrl+click opens the link or path under the pointer on this machine, as mimux-gui opens one; each
# click of a double or triple click opens again. Ctrl+Shift+click swaps the clicked pane with the
# active one.
bind -n C-MouseDown1Pane {{}}
bind -n C-MouseUp1Pane run-shell -b -t = "{open_link}"
bind -n C-S-MouseDown1Pane {{}}
bind -n C-S-MouseUp1Pane swap-pane -s @ -t =

# Ctrl+Q quits the coding agent in the foreground of the pane; other programs receive Ctrl+Q.
# Keyboards that report Ctrl with the shifted letter send C-Q.
bind -n C-q {QUIT_AGENT_BLOCK}
bind -n C-Q {QUIT_AGENT_BLOCK}

# Alt+w shows the session's scratch, the session scratch-<session>, in a popup over the window,
# started in the pane's folder; Alt+w in the popup hides it and leaves the scratch running.
bind -n M-w {SCRATCH_COMMAND}

# The status line marks a scratch session with a pencil and `scratch`; a status-left of your own
# keeps the mark with #{{E:@mimux-scratch-mark}}.
set -g @mimux-scratch-mark "#{{?#{{m:scratch-*,#{{session_name}}}},#[fg=colour179]#[bg=colour234] ✏ scratch #[default] ,}}"
set -g status-left "#{{E:@mimux-scratch-mark}}[#{{session_name}}] "
set -g status-left-length 40
"##,
        open_link = tmux_double_quoted(&open_link),
    ))
}

/// `text` for a double-quoted tmux string, where a backslash, a double quote, and `$` need a
/// backslash before them.
fn tmux_double_quoted(text: &str) -> String {
    text.chars()
        .flat_map(|character| {
            let escaped = matches!(character, '\\' | '"' | '$').then_some('\\');
            escaped.into_iter().chain([character])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ctrl_click_binding_runs_this_mimux_quoted_for_tmux_and_the_shell() {
        let bindings = tmux_bindings(Path::new("/opt/mimux/bin/mimux")).unwrap();
        assert!(
            bindings.contains(
                "bind -n C-MouseUp1Pane run-shell -b -t = \"/opt/mimux/bin/mimux tmux open-link \
                 --hyperlink=#{q:mouse_hyperlink} --line=#{q:mouse_line} --column=#{mouse_x} \
                 --directory=#{q:pane_current_path}\"\n"
            ),
            "{bindings}"
        );
        let unusual = tmux_bindings(Path::new("/opt/it's #1 \"$HOME\"/mimux")).unwrap();
        assert!(
            unusual.contains(
                r#"run-shell -b -t = "'/opt/it'\\''s ##1 \"\$HOME\"/mimux' tmux open-link"#
            ),
            "{unusual}"
        );
    }
}
