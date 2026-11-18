mod fields;
mod render;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use gtl_models::{
    failure::{Failure, SettingsFailure},
    tui_keybindings::{TuiKeybindingAction, TuiKeybindingScope, TuiKeybindings},
    viewer::ViewerKeybindingAction,
};
use gtl_wire::viewer::{
    EditSettingsRequest, ResetSettings, ResetSettingsOk, ViewerSettingsRecovery, ViewerUserSettings,
};
use ratatui::{
    crossterm::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    layout::Rect,
};

use self::fields::{Field, SECTIONS};
pub(super) use self::render::draw;
use super::{
    chrome::{self, Page},
    dialog::{ConfirmDialog, Confirmation, ConfirmationDetail, DialogChoice},
    keys,
    motion::Direction,
    screen::{Control, ScreenExit, Target},
    views::View,
};

const WHEEL_STEP_ROWS: usize = 1;
const RESET_NAME: &str = "Reset";
const VALID_CONTROLS: [Control; 6] = [
    Control::new(TuiKeybindingAction::Select, "Change"),
    Control::new(TuiKeybindingAction::OpenConfigFile, "Edit file"),
    Control::new(TuiKeybindingAction::Refresh, "Reload"),
    Control::new(TuiKeybindingAction::OpenProjects, "Projects"),
    Control::new(TuiKeybindingAction::Help, "Help"),
    Control::EXIT,
];
const INVALID_CONTROLS: [Control; 6] = [
    Control::new(TuiKeybindingAction::OpenConfigFile, "Edit file"),
    Control::new(TuiKeybindingAction::Refresh, "Retry"),
    Control::new(TuiKeybindingAction::ResetSettings, "Reset"),
    Control::new(TuiKeybindingAction::OpenProjects, "Projects"),
    Control::new(TuiKeybindingAction::Help, "Help"),
    Control::EXIT,
];

/// The settings the server last returned, or what repairing an invalid document needs.
pub(super) enum UserSettingsState {
    Valid(Box<ViewerUserSettings>),
    Invalid(ViewerSettingsRecovery),
}

impl UserSettingsState {
    pub fn valid(&self) -> Option<&ViewerUserSettings> {
        match self {
            Self::Valid(settings) => Some(settings),
            Self::Invalid(_) => None,
        }
    }

    fn configuration_path(&self) -> Option<PathBuf> {
        match self {
            Self::Valid(settings) => settings.configuration_path.as_ref().map(PathBuf::from),
            Self::Invalid(recovery) => Some(PathBuf::from(&recovery.configuration_path)),
        }
    }
}

pub(super) enum SettingsCommand {
    None,
    Show(View),
    Close,
    Save(Box<EditSettingsRequest>),
    EditFile(PathBuf),
    Reset(ResetSettings),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    Heading(&'static str),
    Field(Field),
    TerminalKey(TuiKeybindingAction),
    ViewerKey(ViewerKeybindingAction),
}

impl Item {
    const fn selectable(self) -> bool {
        !matches!(self, Self::Heading(_))
    }
}

fn items() -> Vec<Item> {
    let mut items = Vec::new();
    for (heading, fields) in SECTIONS {
        items.push(Item::Heading(heading));
        items.extend(fields.iter().copied().map(Item::Field));
    }
    items.push(Item::Heading("TERMINAL KEYS"));
    items.extend(
        TuiKeybindingAction::ALL
            .iter()
            .copied()
            .map(Item::TerminalKey),
    );
    items.push(Item::Heading("DESKTOP VIEWER KEYS"));
    items.extend(ViewerKeybindingAction::ALL.into_iter().map(Item::ViewerKey));
    items
}

enum Mode {
    List,
    Help { offset: u16 },
    Reset(Box<ConfirmDialog<ResetSettings>>),
}

pub(super) struct Settings {
    items: Vec<Item>,
    selected: usize,
    scroll: usize,
    pub status: String,
    saving: bool,
    reload_wanted: bool,
    mode: Mode,
    pub exit: ScreenExit,
    page_layout: Page,
    list: Rect,
    targets: Vec<(Rect, Target)>,
    pub hover: Option<Target>,
}

impl Default for Settings {
    fn default() -> Self {
        let items = items();
        let selected = items.iter().position(|item| item.selectable()).unwrap_or(0);
        Self {
            items,
            selected,
            scroll: 0,
            status: String::new(),
            saving: false,
            reload_wanted: false,
            mode: Mode::List,
            exit: ScreenExit::Quit,
            page_layout: Page::default(),
            list: Rect::default(),
            targets: Vec::new(),
            hover: None,
        }
    }
}

impl Settings {
    pub fn reload(&mut self) {
        self.reload_wanted = true;
    }

    pub fn take_reload(&mut self) -> bool {
        std::mem::take(&mut self.reload_wanted)
    }

    pub fn reload_failed(&mut self, message: String) {
        self.status = message;
    }

    pub fn saved(
        &mut self,
        result: anyhow::Result<()>,
        describe_failure: fn(&anyhow::Error) -> String,
    ) {
        self.saving = false;
        self.reload();
        self.status = match result {
            Ok(()) => "Saved".into(),
            Err(error) if is_stale(&error) => {
                "Settings changed elsewhere; showing the saved values. Try again.".into()
            }
            Err(error) => describe_failure(&error),
        };
    }

    pub fn reset_done(
        &mut self,
        result: anyhow::Result<ResetSettingsOk>,
        describe_failure: fn(&anyhow::Error) -> String,
    ) {
        self.reload();
        self.status = match result {
            Ok(reset) => format!(
                "Reset settings to defaults; the invalid file is at {}",
                reset.backup_path
            ),
            Err(error) => describe_failure(&error),
        };
    }

    pub fn key(
        &mut self,
        key: KeyEvent,
        keybindings: &TuiKeybindings,
        state: &UserSettingsState,
        help_text: &str,
    ) -> SettingsCommand {
        match std::mem::replace(&mut self.mode, Mode::List) {
            Mode::List => keys::chord(key)
                .and_then(|chord| keybindings.action(TuiKeybindingScope::Settings, chord))
                .map_or(SettingsCommand::None, |action| self.act(action, state)),
            Mode::Help { offset } => {
                self.help_key(key, keybindings, offset, help_text);
                SettingsCommand::None
            }
            Mode::Reset(dialog) => {
                match keys::chord(key)
                    .and_then(|chord| keybindings.action(TuiKeybindingScope::Dialog, chord))
                {
                    Some(TuiKeybindingAction::ConfirmPush) => {
                        self.choose_reset(dialog.payload, DialogChoice::Confirm)
                    }
                    Some(TuiKeybindingAction::CancelPush) => {
                        self.choose_reset(dialog.payload, DialogChoice::Cancel)
                    }
                    _ => {
                        self.mode = Mode::Reset(dialog);
                        SettingsCommand::None
                    }
                }
            }
        }
    }

    fn help_key(&mut self, key: KeyEvent, keybindings: &TuiKeybindings, offset: u16, text: &str) {
        let page = self.page_layout.body.height.saturating_sub(2).max(1);
        let offset = match keys::chord(key)
            .and_then(|chord| keybindings.action(TuiKeybindingScope::Help, chord))
        {
            Some(
                TuiKeybindingAction::Help | TuiKeybindingAction::Quit | TuiKeybindingAction::Select,
            ) => return,
            Some(TuiKeybindingAction::MoveDown) => offset.saturating_add(1),
            Some(TuiKeybindingAction::MoveUp) => offset.saturating_sub(1),
            Some(TuiKeybindingAction::PageDown) => offset.saturating_add(page),
            Some(TuiKeybindingAction::PageUp) => offset.saturating_sub(page),
            _ => offset,
        };
        self.mode = Mode::Help {
            offset: offset.min(chrome::help_offset_max(text, self.page_layout.body)),
        };
    }

    fn choose_reset(&mut self, reset: ResetSettings, choice: DialogChoice) -> SettingsCommand {
        match choice {
            DialogChoice::Confirm => {
                "Resetting settings…".clone_into(&mut self.status);
                SettingsCommand::Reset(reset)
            }
            DialogChoice::Cancel => SettingsCommand::None,
        }
    }

    fn act(&mut self, action: TuiKeybindingAction, state: &UserSettingsState) -> SettingsCommand {
        if matches!(
            action,
            TuiKeybindingAction::MoveUp
                | TuiKeybindingAction::MoveDown
                | TuiKeybindingAction::PageUp
                | TuiKeybindingAction::PageDown
                | TuiKeybindingAction::GoToStart
                | TuiKeybindingAction::GoToEnd
        ) && !self.saving
        {
            self.status.clear();
        }
        match action {
            TuiKeybindingAction::MoveUp => self.step(Direction::Backward, 1),
            TuiKeybindingAction::MoveDown => self.step(Direction::Forward, 1),
            TuiKeybindingAction::PageUp => self.step(Direction::Backward, self.visible_rows()),
            TuiKeybindingAction::PageDown => self.step(Direction::Forward, self.visible_rows()),
            TuiKeybindingAction::GoToStart => self.step(Direction::Backward, self.items.len()),
            TuiKeybindingAction::GoToEnd => self.step(Direction::Forward, self.items.len()),
            TuiKeybindingAction::Select | TuiKeybindingAction::MoveRight => {
                return self.change(state, Direction::Forward);
            }
            TuiKeybindingAction::MoveLeft => return self.change(state, Direction::Backward),
            TuiKeybindingAction::Refresh => {
                self.status.clear();
                self.reload();
            }
            TuiKeybindingAction::OpenConfigFile => {
                if let Some(path) = state.configuration_path() {
                    return SettingsCommand::EditFile(path);
                }
                "The user configuration path is unavailable.".clone_into(&mut self.status);
            }
            TuiKeybindingAction::ResetSettings => self.ask_reset(state),
            TuiKeybindingAction::OpenProjects => return SettingsCommand::Show(View::Projects),
            TuiKeybindingAction::OpenOverview => return SettingsCommand::Show(View::Overview),
            TuiKeybindingAction::Help => self.mode = Mode::Help { offset: 0 },
            TuiKeybindingAction::Quit => return SettingsCommand::Close,
            _ => {}
        }
        SettingsCommand::None
    }

    fn ask_reset(&mut self, state: &UserSettingsState) {
        let UserSettingsState::Invalid(recovery) = state else {
            "Settings are valid; reset only replaces an invalid settings file."
                .clone_into(&mut self.status);
            return;
        };
        self.mode = Mode::Reset(Box::new(ConfirmDialog::new(
            ResetSettings {
                revision: recovery.revision.clone(),
            },
            Confirmation {
                heading: "Reset settings".into(),
                details: vec![
                    ConfirmationDetail {
                        label: "File".into(),
                        value: recovery.configuration_path.clone(),
                    },
                    ConfirmationDetail {
                        label: "Backup".into(),
                        value: "The invalid file is kept beside it".into(),
                    },
                ],
                question: "Replace the invalid settings with defaults?".into(),
            },
            RESET_NAME,
        )));
    }

    fn change(&mut self, state: &UserSettingsState, direction: Direction) -> SettingsCommand {
        let Some(settings) = state.valid() else {
            return SettingsCommand::None;
        };
        match self.items.get(self.selected) {
            Some(Item::Field(_)) if self.saving => {
                "Saving…".clone_into(&mut self.status);
                SettingsCommand::None
            }
            Some(Item::Field(field)) => {
                self.saving = true;
                "Saving…".clone_into(&mut self.status);
                SettingsCommand::Save(Box::new(field.edit(settings, direction)))
            }
            Some(Item::TerminalKey(_) | Item::ViewerKey(_)) => {
                "Keys are read-only here; edit them in config.toml.".clone_into(&mut self.status);
                SettingsCommand::None
            }
            Some(Item::Heading(_)) | None => SettingsCommand::None,
        }
    }

    fn visible_rows(&self) -> usize {
        usize::from(self.list.height).max(1)
    }

    fn step(&mut self, direction: Direction, amount: usize) {
        let mut selected = self.selected;
        let mut remaining = amount;
        while remaining > 0 {
            let next = match direction {
                Direction::Forward => self.items[selected + 1..]
                    .iter()
                    .position(|item| item.selectable())
                    .map(|offset| selected + 1 + offset),
                Direction::Backward => self.items[..selected]
                    .iter()
                    .rposition(|item| item.selectable()),
            };
            let Some(next) = next else {
                break;
            };
            selected = next;
            remaining -= 1;
        }
        self.selected = selected;
    }

    pub fn mouse(
        &mut self,
        mouse: MouseEvent,
        state: &UserSettingsState,
        help_text: &str,
    ) -> SettingsCommand {
        let target = self.target_at(mouse.column, mouse.row);
        self.hover =
            target.filter(|target| matches!(target, Target::Control(_) | Target::Dialog(_)));
        let clicked = matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left));
        match std::mem::replace(&mut self.mode, Mode::List) {
            Mode::Reset(dialog) => match target {
                Some(Target::Dialog(choice)) if clicked => {
                    self.choose_reset(dialog.payload, choice)
                }
                _ => {
                    self.mode = Mode::Reset(dialog);
                    SettingsCommand::None
                }
            },
            Mode::Help { offset } => {
                let offset = match mouse.kind {
                    MouseEventKind::ScrollDown => offset.saturating_add(1),
                    MouseEventKind::ScrollUp => offset.saturating_sub(1),
                    _ => offset,
                };
                self.mode = Mode::Help {
                    offset: offset.min(chrome::help_offset_max(help_text, self.page_layout.body)),
                };
                SettingsCommand::None
            }
            Mode::List => match (mouse.kind, target) {
                (MouseEventKind::Down(MouseButton::Left), Some(Target::Control(control))) => {
                    self.act(control.action, state)
                }
                (MouseEventKind::Down(MouseButton::Left), Some(Target::Row(index))) => {
                    if self.items.get(index).is_some_and(|item| item.selectable()) {
                        self.selected = index;
                        return self.change(state, Direction::Forward);
                    }
                    SettingsCommand::None
                }
                (MouseEventKind::ScrollDown, _) => {
                    self.step(Direction::Forward, WHEEL_STEP_ROWS);
                    SettingsCommand::None
                }
                (MouseEventKind::ScrollUp, _) => {
                    self.step(Direction::Backward, WHEEL_STEP_ROWS);
                    SettingsCommand::None
                }
                _ => SettingsCommand::None,
            },
        }
    }

    fn target_at(&self, column: u16, row: u16) -> Option<Target> {
        self.targets
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains((column, row).into()))
            .map(|(_, target)| *target)
    }
}

fn is_stale(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref::<gtl_client::ViewerClientError>(),
        Some(gtl_client::ViewerClientError::Failed(Failure::Settings(
            SettingsFailure::Stale
        )))
    )
}
