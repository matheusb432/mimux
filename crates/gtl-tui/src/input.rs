use gtl_models::tui_keybindings::{TuiKeybindingAction, TuiKeybindingScope};
use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};

use super::{
    chrome,
    dialog::DialogChoice,
    keys,
    motion::Direction,
    pager::{Landmark, Mode, Pager},
    push::{PushDialog, PushStart},
    screen::{Control, Target},
    selection::Selection,
    text_input::TextInput,
    views::View,
};

const WHEEL_STEP_ROWS: usize = 2;

#[derive(Clone)]
pub(super) enum Action {
    Continue,
    CopySelection,
    Refresh,
    Push,
    StartPush(PushStart),
    /// Open the previous or next project section's diff.
    Project(Direction),
    Show(View),
    Quit,
}

pub(super) fn handle(pager: &mut Pager, key: KeyEvent) -> Action {
    if keys::is_fixed_quit(key) {
        return Action::Quit;
    }
    if key.code == KeyCode::Esc
        && matches!(pager.mode, Mode::Pager)
        && pager.selection.take().is_some()
    {
        return Action::Continue;
    }
    if let Some(selection) = &mut pager.selection {
        selection.stop_dragging();
    }
    match std::mem::take(&mut pager.mode) {
        Mode::Pager => diff_key(pager, key),
        Mode::Help { offset } => {
            help_key(pager, key, offset);
            Action::Continue
        }
        Mode::Search(query) => {
            search_key(pager, key, query);
            Action::Continue
        }
        Mode::Push(dialog) => push_key(pager, key, dialog),
    }
}

fn bound(pager: &Pager, scope: TuiKeybindingScope, key: KeyEvent) -> Option<TuiKeybindingAction> {
    keys::chord(key).and_then(|chord| pager.keybindings().action(scope, chord))
}

fn push_key(pager: &mut Pager, key: KeyEvent, dialog: Box<PushDialog>) -> Action {
    match bound(pager, TuiKeybindingScope::Dialog, key) {
        Some(TuiKeybindingAction::ConfirmPush) => {
            choose_push(pager, dialog.payload, DialogChoice::Confirm)
        }
        Some(TuiKeybindingAction::CancelPush) => {
            choose_push(pager, dialog.payload, DialogChoice::Cancel)
        }
        _ => {
            pager.mode = Mode::Push(dialog);
            Action::Continue
        }
    }
}

fn choose_push(pager: &mut Pager, start: PushStart, choice: DialogChoice) -> Action {
    match choice {
        DialogChoice::Confirm => Action::StartPush(pager.confirm_push(start)),
        DialogChoice::Cancel => {
            pager.cancel_push();
            Action::Continue
        }
    }
}

fn help_key(pager: &mut Pager, key: KeyEvent, offset: u16) {
    let page = u16::try_from(pager.page_rows()).unwrap_or(u16::MAX);
    let offset = match bound(pager, TuiKeybindingScope::Help, key) {
        Some(
            TuiKeybindingAction::Help | TuiKeybindingAction::Quit | TuiKeybindingAction::Select,
        ) => {
            return;
        }
        Some(TuiKeybindingAction::MoveDown) => offset.saturating_add(1),
        Some(TuiKeybindingAction::MoveUp) => offset.saturating_sub(1),
        Some(TuiKeybindingAction::PageDown) => offset.saturating_add(page),
        Some(TuiKeybindingAction::PageUp) => offset.saturating_sub(page),
        _ => offset,
    };
    scroll_help(pager, offset);
}

fn scroll_help(pager: &mut Pager, offset: u16) {
    let offset_max = chrome::help_offset_max(pager.help(), pager.screen().page.body);
    pager.mode = Mode::Help {
        offset: offset.min(offset_max),
    };
}

fn search_key(pager: &mut Pager, key: KeyEvent, mut query: TextInput) {
    match key.code {
        KeyCode::Esc => return,
        KeyCode::Enter => {
            pager.set_search(query.into_string());
            pager.find_first();
            return;
        }
        KeyCode::Backspace => query.pop(),
        _ => {
            if let Some(character) = keys::typed_character(key) {
                query.push(character);
            }
        }
    }
    pager.mode = Mode::Search(query);
}

fn diff_key(pager: &mut Pager, key: KeyEvent) -> Action {
    bound(pager, TuiKeybindingScope::Diff, key)
        .map_or(Action::Continue, |action| diff_action(pager, action))
}

fn diff_action(pager: &mut Pager, action: TuiKeybindingAction) -> Action {
    let half_page = (pager.page_rows() / 2).max(1);
    match action {
        TuiKeybindingAction::MoveUp => pager.scroll(Direction::Backward, 1),
        TuiKeybindingAction::MoveDown => pager.scroll(Direction::Forward, 1),
        TuiKeybindingAction::MoveLeft if !pager.wrap() => pager.pan(Direction::Backward),
        TuiKeybindingAction::MoveRight if !pager.wrap() => pager.pan(Direction::Forward),
        TuiKeybindingAction::HalfPageUp => pager.scroll(Direction::Backward, half_page),
        TuiKeybindingAction::HalfPageDown => pager.scroll(Direction::Forward, half_page),
        TuiKeybindingAction::PageUp => pager.scroll(Direction::Backward, pager.page_rows()),
        TuiKeybindingAction::PageDown => pager.scroll(Direction::Forward, pager.page_rows()),
        TuiKeybindingAction::GoToStart => pager.scroll_to_start(),
        TuiKeybindingAction::GoToEnd => pager.scroll_to_end(),
        TuiKeybindingAction::PreviousHunk => pager.jump(Landmark::Hunk, Direction::Backward),
        TuiKeybindingAction::NextHunk => pager.jump(Landmark::Hunk, Direction::Forward),
        TuiKeybindingAction::PreviousFile => pager.step_file(Direction::Backward),
        TuiKeybindingAction::NextFile => pager.step_file(Direction::Forward),
        TuiKeybindingAction::PreviousProject => return Action::Project(Direction::Backward),
        TuiKeybindingAction::NextProject => return Action::Project(Direction::Forward),
        TuiKeybindingAction::Search => pager.mode = Mode::Search(TextInput::default()),
        TuiKeybindingAction::NextMatch => pager.find_next(Direction::Forward),
        TuiKeybindingAction::PreviousMatch => pager.find_next(Direction::Backward),
        TuiKeybindingAction::ToggleWrap => pager.toggle_wrap(),
        TuiKeybindingAction::ToggleFullContext => pager.toggle_full_context(),
        TuiKeybindingAction::Refresh => return Action::Refresh,
        TuiKeybindingAction::Push => return Action::Push,
        TuiKeybindingAction::Help if matches!(pager.mode, Mode::Help { .. }) => {
            pager.mode = Mode::Pager;
        }
        TuiKeybindingAction::Help => pager.mode = Mode::Help { offset: 0 },
        TuiKeybindingAction::Quit => return Action::Quit,
        TuiKeybindingAction::OpenProjects => return Action::Show(View::Projects),
        TuiKeybindingAction::OpenSettings => return Action::Show(View::Settings),
        TuiKeybindingAction::OpenOverview => return Action::Show(View::Overview),
        _ => {}
    }
    Action::Continue
}

/// Performs a toolbar control's action as its key would.
fn control(pager: &mut Pager, control: Control) -> Action {
    diff_action(pager, control.action)
}

pub(super) fn mouse(pager: &mut Pager, mouse: MouseEvent) -> Action {
    if !matches!(pager.mode, Mode::Pager)
        && let Some(selection) = &mut pager.selection
    {
        selection.stop_dragging();
    }
    let target = pager.target_at(mouse.column, mouse.row);
    pager.hover = target.filter(|target| matches!(target, Target::Control(_) | Target::Dialog(_)));
    if let Mode::Push(dialog) = &pager.mode {
        let start = dialog.payload.clone();
        return match (mouse.kind, target) {
            (MouseEventKind::Down(MouseButton::Left), Some(Target::Dialog(choice))) => {
                choose_push(pager, start, choice)
            }
            _ => Action::Continue,
        };
    }
    let position = (mouse.column, mouse.row).into();
    if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
        pager.selection = None;
    }
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => match target {
            Some(Target::Control(button)) => return control(pager, button),
            Some(Target::Scrollbar) => scrollbar(pager, mouse.row),
            None => pager.begin_selection(position),
            Some(
                Target::Filter(_)
                | Target::Heading(_)
                | Target::ListScrollbar(_)
                | Target::Dialog(_)
                | Target::Row(_)
                | Target::Item(..)
                | Target::Editor(_),
            ) => {}
        },
        MouseEventKind::Drag(MouseButton::Left)
            if pager.selection.is_some_and(Selection::dragging) =>
        {
            pager.drag_selection(position);
        }
        MouseEventKind::Drag(MouseButton::Left) if target == Some(Target::Scrollbar) => {
            scrollbar(pager, mouse.row);
        }
        MouseEventKind::Up(MouseButton::Left) if pager.finish_selection(position) => {
            return Action::CopySelection;
        }
        MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
            wheel(pager, mouse);
            pager.extend_selection(position);
        }
        MouseEventKind::ScrollLeft if !pager.wrap() => pager.pan(Direction::Backward),
        MouseEventKind::ScrollRight if !pager.wrap() => pager.pan(Direction::Forward),
        _ => {}
    }
    Action::Continue
}

fn wheel(pager: &mut Pager, mouse: MouseEvent) {
    let direction = if mouse.kind == MouseEventKind::ScrollDown {
        Direction::Forward
    } else {
        Direction::Backward
    };
    let position = (mouse.column, mouse.row).into();
    if let Mode::Help { offset } = pager.mode {
        let offset = u16::try_from(direction.step(usize::from(offset), 1)).unwrap_or(u16::MAX);
        scroll_help(pager, offset);
        return;
    }
    if pager.screen().content.contains(position) {
        pager.scroll(direction, WHEEL_STEP_ROWS);
    }
}

fn scrollbar(pager: &mut Pager, row: u16) {
    let content = pager.screen().content;
    let position = usize::from(row.saturating_sub(content.y));
    let height = usize::from(content.height.saturating_sub(1));
    pager.scroll_to_ratio(position, height);
}
