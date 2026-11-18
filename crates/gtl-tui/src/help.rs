use std::fmt::Write as _;

use gtl_models::tui_keybindings::{TuiChords, TuiKeybindingAction, TuiKeybindings};
use unicode_width::UnicodeWidthStr as _;

use super::wrap::wrap_lines;

const KEY_COLUMN_WIDTH_MIN: usize = 15;
const FIXED_QUIT: &str = "ctrl+c";
const UNBOUND: &str = "(unbound)";
const CLOSE: &str = "Close this screen, or quit from the last one";

/// The screen a help page describes; each lists only its own actions, navigation first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HelpScreen {
    Overview,
    Diff,
    Projects,
    Settings,
}

type HelpRow = (TuiKeybindingAction, &'static str);

const OVERVIEW_ROWS: &[HelpRow] = &[
    (TuiKeybindingAction::MoveUp, "Highlight the previous row"),
    (TuiKeybindingAction::MoveDown, "Highlight the next row"),
    (TuiKeybindingAction::MoveLeft, "Focus the files panel"),
    (TuiKeybindingAction::MoveRight, "Focus the commits panel"),
    (TuiKeybindingAction::HalfPageUp, "Half page up"),
    (TuiKeybindingAction::HalfPageDown, "Half page down"),
    (TuiKeybindingAction::PageUp, "Page up"),
    (TuiKeybindingAction::PageDown, "Page down"),
    (TuiKeybindingAction::GoToStart, "Highlight the first row"),
    (TuiKeybindingAction::GoToEnd, "Highlight the last row"),
    (
        TuiKeybindingAction::PreviousProject,
        "Highlight the previous project, wrapping around",
    ),
    (
        TuiKeybindingAction::NextProject,
        "Highlight the next project, wrapping around",
    ),
    (
        TuiKeybindingAction::Select,
        "Open the highlighted file's diff, or every file's diff from a commits row",
    ),
    (
        TuiKeybindingAction::ShowDiff,
        "Open every file's diff for the highlighted row",
    ),
    (
        TuiKeybindingAction::Push,
        "Push the highlighted commit, or the newest from the header",
    ),
    (
        TuiKeybindingAction::Refresh,
        "List projects and read every section again",
    ),
    (
        TuiKeybindingAction::ToggleProjectScope,
        "List the default project scope or every project",
    ),
    (TuiKeybindingAction::Search, "Filter the focused panel"),
    (
        TuiKeybindingAction::SortFiles,
        "Sort files by path or by changes",
    ),
    (
        TuiKeybindingAction::ToggleCommitSearch,
        "Search the branch's complete history, or show the comparison again",
    ),
    (TuiKeybindingAction::OpenProjects, "Show projects"),
    (TuiKeybindingAction::OpenSettings, "Show settings"),
    (TuiKeybindingAction::Help, "Toggle this help"),
    (TuiKeybindingAction::Quit, CLOSE),
];

const DIFF_ROWS: &[HelpRow] = &[
    (TuiKeybindingAction::MoveUp, "Scroll up"),
    (TuiKeybindingAction::MoveDown, "Scroll down"),
    (TuiKeybindingAction::HalfPageUp, "Half page up"),
    (TuiKeybindingAction::HalfPageDown, "Half page down"),
    (TuiKeybindingAction::PageUp, "Page up"),
    (TuiKeybindingAction::PageDown, "Page down"),
    (TuiKeybindingAction::GoToStart, "Go to the start"),
    (TuiKeybindingAction::GoToEnd, "Go to the end"),
    (TuiKeybindingAction::PreviousFile, "Previous file"),
    (TuiKeybindingAction::NextFile, "Next file"),
    (TuiKeybindingAction::PreviousHunk, "Previous hunk"),
    (TuiKeybindingAction::NextHunk, "Next hunk"),
    (
        TuiKeybindingAction::PreviousProject,
        "Previous project's diff, wrapping around",
    ),
    (
        TuiKeybindingAction::NextProject,
        "Next project's diff, wrapping around",
    ),
    (TuiKeybindingAction::Search, "Find text"),
    (TuiKeybindingAction::NextMatch, "Next match"),
    (TuiKeybindingAction::PreviousMatch, "Previous match"),
    (TuiKeybindingAction::MoveLeft, "Pan an unwrapped view left"),
    (
        TuiKeybindingAction::MoveRight,
        "Pan an unwrapped view right",
    ),
    (TuiKeybindingAction::ToggleWrap, "Toggle wrapping"),
    (
        TuiKeybindingAction::ToggleFullContext,
        "Toggle full context",
    ),
    (TuiKeybindingAction::Refresh, "Read the diff again"),
    (
        TuiKeybindingAction::Push,
        "Push the shown commit, or else the comparison's newest",
    ),
    (TuiKeybindingAction::OpenOverview, "Show the overview"),
    (TuiKeybindingAction::OpenProjects, "Show projects"),
    (TuiKeybindingAction::OpenSettings, "Show settings"),
    (TuiKeybindingAction::Help, "Toggle this help"),
    (TuiKeybindingAction::Quit, CLOSE),
];

const PROJECTS_ROWS: &[HelpRow] = &[
    (
        TuiKeybindingAction::MoveUp,
        "Highlight the previous project",
    ),
    (TuiKeybindingAction::MoveDown, "Highlight the next project"),
    (TuiKeybindingAction::HalfPageUp, "Half page up"),
    (TuiKeybindingAction::HalfPageDown, "Half page down"),
    (TuiKeybindingAction::PageUp, "Page up"),
    (TuiKeybindingAction::PageDown, "Page down"),
    (
        TuiKeybindingAction::GoToStart,
        "Highlight the first project",
    ),
    (TuiKeybindingAction::GoToEnd, "Highlight the last project"),
    (
        TuiKeybindingAction::Select,
        "Show the highlighted project first in the overview",
    ),
    (TuiKeybindingAction::Push, "Push the highlighted project"),
    (
        TuiKeybindingAction::EditProject,
        "Edit the project's comparison branch and viewer push confirmation",
    ),
    (
        TuiKeybindingAction::ToggleProjectPaused,
        "Pause or resume the project",
    ),
    (
        TuiKeybindingAction::FilterProjects,
        "Show active, paused, or all projects",
    ),
    (
        TuiKeybindingAction::ToggleProjectScope,
        "Show the default project scope or every project",
    ),
    (
        TuiKeybindingAction::SortProjects,
        "Sort projects by changes, name, or branch",
    ),
    (TuiKeybindingAction::Refresh, "Read the projects again"),
    (TuiKeybindingAction::OpenOverview, "Show the overview"),
    (TuiKeybindingAction::OpenSettings, "Show settings"),
    (TuiKeybindingAction::Help, "Toggle this help"),
    (TuiKeybindingAction::Quit, CLOSE),
];

const SETTINGS_ROWS: &[HelpRow] = &[
    (
        TuiKeybindingAction::MoveUp,
        "Highlight the previous setting",
    ),
    (TuiKeybindingAction::MoveDown, "Highlight the next setting"),
    (TuiKeybindingAction::MoveLeft, "Choose the previous value"),
    (TuiKeybindingAction::MoveRight, "Choose the next value"),
    (TuiKeybindingAction::PageUp, "Page up"),
    (TuiKeybindingAction::PageDown, "Page down"),
    (
        TuiKeybindingAction::GoToStart,
        "Highlight the first setting",
    ),
    (TuiKeybindingAction::GoToEnd, "Highlight the last setting"),
    (
        TuiKeybindingAction::Select,
        "Change the highlighted setting",
    ),
    (
        TuiKeybindingAction::OpenConfigFile,
        "Edit config.toml in $VISUAL or $EDITOR",
    ),
    (
        TuiKeybindingAction::ResetSettings,
        "Back up invalid settings and replace them with defaults",
    ),
    (TuiKeybindingAction::Refresh, "Read the settings again"),
    (TuiKeybindingAction::OpenOverview, "Show the overview"),
    (TuiKeybindingAction::OpenProjects, "Show projects"),
    (TuiKeybindingAction::Help, "Toggle this help"),
    (TuiKeybindingAction::Quit, CLOSE),
];

impl HelpScreen {
    const fn rows(self) -> &'static [HelpRow] {
        match self {
            Self::Overview => OVERVIEW_ROWS,
            Self::Diff => DIFF_ROWS,
            Self::Projects => PROJECTS_ROWS,
            Self::Settings => SETTINGS_ROWS,
        }
    }

    const fn pushes(self) -> bool {
        !matches!(self, Self::Settings)
    }

    const fn typing(self) -> &'static str {
        match self {
            Self::Overview => {
                "TYPING\n\nThe filter field types every character.\nBackspace deletes, and Enter or Esc leaves it."
            }
            Self::Diff => {
                "TYPING\n\nThe find field types every character.\nEnter finds, Backspace deletes, and Esc leaves it."
            }
            Self::Projects => {
                "TYPING\n\nThe project editor's fields type every character.\nTab moves between fields, Space toggles the checkbox, Enter saves, and Esc leaves."
            }
            Self::Settings => "",
        }
    }

    const fn mouse(self) -> &'static str {
        match self {
            Self::Overview => {
                "MOUSE\n\nClick a control to activate it; Project's leading key or arrow steps back, and the rest steps forward.\nClick a row or file to highlight it, and again to open its diff.\nClick a filter row to type a filter.\nScroll the wheel over either panel, or click or drag its scrollbar."
            }
            Self::Diff => {
                "MOUSE\n\nClick a control to activate it; File's and Project's leading key or arrow steps back, and the rest steps forward.\nScroll the wheel over the diff, or click or drag its scrollbar.\nDrag diff text to select it and release to copy.\nCopy uses the terminal clipboard (OSC 52; 64 KiB maximum).\nInside tmux it also fills the tmux paste buffer.\nLine numbers are omitted and wrapped lines are joined.\nEsc clears a selection before closing the diff.\nShift-drag uses native selection where the terminal supports it."
            }
            Self::Projects => {
                "MOUSE\n\nClick a control to activate it.\nClick a project to open its overview.\nScroll the wheel over the list."
            }
            Self::Settings => {
                "MOUSE\n\nClick a control to activate it.\nClick a setting to change it.\nScroll the wheel over the list."
            }
        }
    }
}

pub(super) fn first_key(
    keybindings: &TuiKeybindings,
    action: TuiKeybindingAction,
) -> Option<String> {
    keybindings[action].first().map(|chord| chord.to_string())
}

pub(super) fn action_label(
    keybindings: &TuiKeybindings,
    action: TuiKeybindingAction,
    name: &str,
) -> String {
    match first_key(keybindings, action) {
        Some(key) => format!(" {key} {name} "),
        None => format!(" {name} "),
    }
}

pub(super) fn refresh_hint(keybindings: &TuiKeybindings) -> String {
    first_key(keybindings, TuiKeybindingAction::Refresh).map_or_else(
        || "click Refresh".into(),
        |key| format!("press {key} to refresh"),
    )
}

pub(super) fn every_project_hint(keybindings: &TuiKeybindings) -> String {
    first_key(keybindings, TuiKeybindingAction::ToggleProjectScope).map_or_else(
        || "Click Scope to show every project".into(),
        |key| format!("Press {key} to show every project"),
    )
}

pub(super) fn quit_key(keybindings: &TuiKeybindings) -> String {
    first_key(keybindings, TuiKeybindingAction::Quit).unwrap_or_else(|| FIXED_QUIT.into())
}

/// The help pages of the screens the app shows beside the diff, which builds its own.
pub(super) struct HelpTexts {
    overview: String,
    projects: String,
    settings: String,
}

impl HelpTexts {
    pub fn new(keybindings: &TuiKeybindings) -> Self {
        Self {
            overview: text(keybindings, HelpScreen::Overview),
            projects: text(keybindings, HelpScreen::Projects),
            settings: text(keybindings, HelpScreen::Settings),
        }
    }

    pub fn overview(&self) -> &str {
        &self.overview
    }

    pub fn projects(&self) -> &str {
        &self.projects
    }

    pub fn settings(&self) -> &str {
        &self.settings
    }
}

pub(super) fn text(keybindings: &TuiKeybindings, screen: HelpScreen) -> String {
    let rows = screen
        .rows()
        .iter()
        .map(|&(action, description)| (keys_text(&keybindings[action]), description))
        .chain([(FIXED_QUIT.to_owned(), "Quit from anywhere")])
        .collect::<Vec<_>>();
    let dialog_rows = [
        (TuiKeybindingAction::ConfirmPush, "Confirm the push"),
        (TuiKeybindingAction::CancelPush, "Cancel"),
    ]
    .map(|(action, description)| (keys_text(&keybindings[action]), description));
    let dialog_rows = if screen.pushes() {
        dialog_rows.as_slice()
    } else {
        &[]
    };
    let key_width = rows
        .iter()
        .chain(dialog_rows)
        .map(|(keys, _)| keys.width() + 2)
        .max()
        .unwrap_or_default()
        .max(KEY_COLUMN_WIDTH_MIN);
    let mut text =
        String::from("KEYS\n\nRebind them in the [tui_keybindings] table of config.toml.\n\n");
    for (keys, description) in &rows {
        write_row(&mut text, keys, key_width, description);
    }
    if screen.pushes() {
        text.push_str("\nPUSH DIALOG\n\n");
        for (keys, description) in dialog_rows {
            write_row(&mut text, keys, key_width, description);
        }
        let _ = writeln!(
            text,
            "When the branch no longer contains the commit to push, {}.",
            refresh_hint(keybindings)
        );
    }
    for section in [screen.typing(), screen.mouse()] {
        if !section.is_empty() {
            let _ = write!(text, "\n{section}\n");
        }
    }
    let _ = write!(text, "\n{}", return_hint(keybindings));
    text
}

fn write_row(text: &mut String, keys: &str, key_width: usize, description: &str) {
    let padding = " ".repeat(key_width.saturating_sub(keys.width()));
    let _ = writeln!(text, "{keys}{padding}{description}");
}

pub(super) fn keys_text(chords: &TuiChords) -> String {
    if chords.is_empty() {
        UNBOUND.to_owned()
    } else {
        chords.to_string()
    }
}

fn return_hint(keybindings: &TuiKeybindings) -> String {
    let keys = [
        TuiKeybindingAction::Help,
        TuiKeybindingAction::Quit,
        TuiKeybindingAction::Select,
    ]
    .into_iter()
    .filter_map(|action| first_key(keybindings, action))
    .take(2)
    .collect::<Vec<_>>();
    if keys.is_empty() {
        format!("Press {FIXED_QUIT} to quit")
    } else {
        format!("Press {} to return", keys.join(" or "))
    }
}

/// The help text's rows at `width` columns, wrapped between words.
pub(super) fn rows(text: &str, width: u16) -> Vec<String> {
    text.lines()
        .flat_map(|line| {
            if line.is_empty() {
                vec![String::new()]
            } else {
                wrap_lines(line, usize::from(width))
            }
        })
        .collect()
}

pub(super) fn scroll_max(text: &str, width: u16, page: usize) -> u16 {
    u16::try_from(rows(text, width).len().saturating_sub(page)).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    use gtl_models::tui_keybindings::{TuiKeybindingAction, TuiKeybindingScope, TuiKeybindings};

    use super::{HelpScreen, text};

    #[test]
    fn each_screen_lists_only_its_own_actions_navigation_first() {
        let keybindings = TuiKeybindings::default();
        for (screen, scope) in [
            (HelpScreen::Overview, TuiKeybindingScope::Overview),
            (HelpScreen::Diff, TuiKeybindingScope::Diff),
            (HelpScreen::Projects, TuiKeybindingScope::Projects),
            (HelpScreen::Settings, TuiKeybindingScope::Settings),
        ] {
            assert!(
                screen
                    .rows()
                    .iter()
                    .all(|&(action, _)| scope.contains(action)),
                "{screen:?} lists an action its scope does not bind"
            );
            assert_eq!(
                screen.rows()[0].0,
                TuiKeybindingAction::MoveUp,
                "{screen:?}"
            );
            assert!(text(&keybindings, screen).starts_with("KEYS\n"));
        }
        let diff = text(&keybindings, HelpScreen::Diff);
        for (key, description) in [("{ ", "Previous file"), ("( ", "Previous hunk")] {
            assert!(
                diff.lines()
                    .any(|line| line.starts_with(key) && line.ends_with(description)),
                "{diff}"
            );
        }
        assert!(!diff.contains("Highlight"), "{diff}");
        let settings = text(&keybindings, HelpScreen::Settings);
        assert!(!settings.contains("PUSH DIALOG"), "{settings}");
        assert!(!settings.contains("Find text"), "{settings}");
    }
}
