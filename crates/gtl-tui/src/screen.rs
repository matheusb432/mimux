use gtl_models::tui_keybindings::{TuiKeybindingAction, TuiKeybindings};
use ratatui::layout::{Margin, Rect};
use unicode_width::UnicodeWidthStr as _;

use super::{chrome::Page, dialog::DialogChoice, help};

pub(super) const AREA_WIDTH_MIN: u16 = 24;
pub(super) const AREA_HEIGHT_MIN: u16 = 8;
const LABELS_WIDE_WIDTH_MIN: u16 = 100;

/// One of the Overview's two lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Panel {
    Files,
    Commits,
}

const DIFF_CONTROLS: [Control; 4] = [
    Control::pair(
        TuiKeybindingAction::PreviousFile,
        TuiKeybindingAction::NextFile,
        "File",
    ),
    Control::new(TuiKeybindingAction::Search, "Find"),
    Control::pair(
        TuiKeybindingAction::PreviousProject,
        TuiKeybindingAction::NextProject,
        "Project",
    ),
    Control::EXIT,
];

/// What leaving the shown screen does: quit, or return to the previous screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum ScreenExit {
    #[default]
    Quit,
    Back,
}

impl ScreenExit {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Quit => "Quit",
            Self::Back => "Back",
        }
    }
}

/// A clickable toolbar action, labelled with its first bound key on wide terminals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Control {
    pub action: TuiKeybindingAction,
    /// The action of a paired control's left half, such as the previous file.
    previous: Option<TuiKeybindingAction>,
    name: &'static str,
    exits_screen: bool,
}

impl Control {
    /// Leaves the shown screen, named by its [`ScreenExit`].
    pub const EXIT: Self = Self {
        action: TuiKeybindingAction::Quit,
        previous: None,
        name: "",
        exits_screen: true,
    };

    pub const fn new(action: TuiKeybindingAction, name: &'static str) -> Self {
        Self {
            action,
            previous: None,
            name,
            exits_screen: false,
        }
    }

    /// Steps backward from its left half and forward from its right half.
    pub const fn pair(
        previous: TuiKeybindingAction,
        next: TuiKeybindingAction,
        name: &'static str,
    ) -> Self {
        Self {
            previous: Some(previous),
            ..Self::new(next, name)
        }
    }

    /// The label, and for a paired control the columns of its leading part, which steps back.
    fn label(self, wide: bool, keybindings: &TuiKeybindings, exit: ScreenExit) -> (String, u16) {
        let name = if self.exits_screen {
            exit.name()
        } else {
            self.name
        };
        let Some(previous) = self.previous else {
            let label = if wide {
                help::action_label(keybindings, self.action, name)
            } else {
                format!(" {name} ")
            };
            return (label, 0);
        };
        let keys = [previous, self.action].map(|action| help::first_key(keybindings, action));
        let (back, forward) = match keys {
            [Some(back), Some(forward)] if wide => {
                (format!(" {back} "), format!("{forward} {name} "))
            }
            _ => (" ‹ ".to_owned(), format!("{name} › ")),
        };
        let back_width = u16::try_from(back.width()).unwrap_or(u16::MAX);
        (format!("{back}{forward}"), back_width)
    }
}

pub(super) struct Button {
    pub area: Rect,
    pub control: Control,
    pub label: String,
    /// The leading columns of a paired control, which run its previous action.
    back_width: u16,
}

impl Button {
    /// The button's click targets: a paired control's leading part steps back and the rest forward.
    pub fn targets(&self) -> impl Iterator<Item = (Rect, Target)> + use<> {
        let control = self.control;
        let (previous, next) = match control.previous {
            Some(previous) => {
                let back = self.back_width.min(self.area.width);
                (
                    Some((
                        Rect {
                            width: back,
                            ..self.area
                        },
                        Target::Control(Control {
                            action: previous,
                            previous: None,
                            ..control
                        }),
                    )),
                    Rect {
                        x: self.area.x + back,
                        width: self.area.width - back,
                        ..self.area
                    },
                )
            }
            None => (None, self.area),
        };
        previous
            .into_iter()
            .chain([(next, Target::Control(control))])
    }

    pub fn hovered(&self, hover: Option<Target>) -> bool {
        hover.is_some_and(|hover| self.targets().any(|(_, target)| target == hover))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Control(Control),
    Filter(Panel),
    Heading(Panel),
    Scrollbar,
    ListScrollbar(Panel),
    Dialog(DialogChoice),
    /// A project or setting row, by its index in the shown list.
    Row(usize),
    /// An Overview panel's item, by its value in the panel's list.
    Item(Panel, usize),
    Editor(EditorTarget),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EditorTarget {
    Branch,
    Confirmation,
    Save,
    Cancel,
}

/// One frame's regions: the bordered diff pane fills the page body.
#[derive(Default)]
pub(super) struct Screen {
    pub page: Page,
    pub exit: ScreenExit,
    pub content: Rect,
}

impl Screen {
    pub fn new(
        area: Rect,
        keybindings: &TuiKeybindings,
        status_height: u16,
        exit: ScreenExit,
    ) -> Self {
        let page = Page::new(area, keybindings, &DIFF_CONTROLS, exit, status_height);
        let content = page.body.inner(Margin {
            horizontal: 1,
            vertical: 1,
        });
        Self {
            page,
            exit,
            content,
        }
    }

    pub const fn is_too_small(&self) -> bool {
        self.page.is_too_small()
    }
}

/// Places `controls` in rows from the top of `area`; callers move them to the toolbar's row.
pub(super) fn buttons(
    area: Rect,
    keybindings: &TuiKeybindings,
    controls: &[Control],
    exit: ScreenExit,
) -> Vec<Button> {
    let labels_wide = area.width >= LABELS_WIDE_WIDTH_MIN;
    let mut buttons = Vec::new();
    let (mut x, mut row) = (0, 0);
    for &control in controls {
        let (label, back_width) = control.label(labels_wide, keybindings, exit);
        let width = u16::try_from(label.width()).unwrap_or(1).min(area.width);
        if x > 0 && x + width > area.width {
            x = 0;
            row += 1;
        }
        buttons.push(Button {
            area: Rect::new(area.x + x, row, width, 1),
            control,
            label,
            back_width,
        });
        x += width + 1;
    }
    buttons
}

pub(super) fn rows(buttons: &[Button]) -> u16 {
    buttons.last().map_or(1, |button| button.area.y + 1)
}
