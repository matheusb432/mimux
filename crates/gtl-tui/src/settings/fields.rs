use gtl_models::settings::{DiffFilesSort, ViewerDateFormat, ViewerLanguage, ViewerScalePercent};
use gtl_wire::viewer::{
    EditSettingsRequest, FieldUpdate, ViewerDiffDensity, ViewerDiffLayout, ViewerTheme,
    ViewerUserSettings,
};

use crate::motion::Direction;

const THEMES: [Option<ViewerTheme>; 6] = [
    None,
    Some(ViewerTheme::Dark),
    Some(ViewerTheme::Mirage),
    Some(ViewerTheme::Glacier),
    Some(ViewerTheme::Graphite),
    Some(ViewerTheme::Carbon),
];
const THEME_NAMES: [&str; 6] = [
    "Built-in default (Dark)",
    "Dark",
    "Mirage",
    "Glacier",
    "Graphite",
    "Carbon",
];
const SCALE_PERCENT_MIN: u32 = 100;
const SCALE_PERCENT_STEP: u32 = 25;
const SCALE_NAMES: [&str; 9] = [
    "100%", "125%", "150%", "175%", "200%", "225%", "250%", "275%", "300%",
];
const LANGUAGE_NAMES: [&str; 2] = ["English (US)", "Português (Brasil)"];
const DATE_FORMATS: [ViewerDateFormat; 4] = [
    ViewerDateFormat::Iso,
    ViewerDateFormat::DayFirst,
    ViewerDateFormat::MonthFirst,
    ViewerDateFormat::Relative,
];
const DATE_FORMAT_NAMES: [&str; 4] = [
    "ISO · 2026-06-28 13:45",
    "Day first · 28/06/2026 13:45",
    "Month first · 06/28/2026 1:45 PM",
    "Relative · 3 hours ago",
];
const LAYOUT_NAMES: [&str; 2] = ["Unified", "Side by side"];
const DENSITY_NAMES: [&str; 2] = ["Changes only", "Full file"];
const FILES_SORT_NAMES: [&str; 2] = ["Path", "Changes"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::settings) enum Field {
    Theme,
    InterfaceSize,
    ReducedMotion,
    Language,
    DateFormat,
    Layout,
    Density,
    WrapLines,
    CopyWithLineContext,
    FocusWindow,
    CliNoConfirmation,
    ViewerNoConfirmation,
    TerminalWrapLines,
    TerminalFullContext,
    TerminalFilesSort,
    TerminalNoConfirmation,
}

pub(in crate::settings) const SECTIONS: [(&str, &[Field]); 5] = [
    (
        "APPEARANCE",
        &[Field::Theme, Field::InterfaceSize, Field::ReducedMotion],
    ),
    ("LANGUAGE & DATES", &[Field::Language, Field::DateFormat]),
    (
        "DIFF TAB",
        &[
            Field::Layout,
            Field::Density,
            Field::WrapLines,
            Field::CopyWithLineContext,
        ],
    ),
    (
        "GIT",
        &[
            Field::FocusWindow,
            Field::CliNoConfirmation,
            Field::ViewerNoConfirmation,
        ],
    ),
    (
        "TERMINAL",
        &[
            Field::TerminalWrapLines,
            Field::TerminalFullContext,
            Field::TerminalFilesSort,
            Field::TerminalNoConfirmation,
        ],
    ),
];

pub(in crate::settings) enum FieldValue {
    Toggle(bool),
    Choice {
        index: usize,
        names: &'static [&'static str],
    },
}

impl Field {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Theme => "Theme",
            Self::InterfaceSize => "Interface size",
            Self::ReducedMotion => "Reduced motion",
            Self::Language => "Language",
            Self::DateFormat => "Date format",
            Self::Layout => "Layout",
            Self::Density => "View",
            Self::WrapLines | Self::TerminalWrapLines => "Wrap lines",
            Self::CopyWithLineContext => "Copy with line context",
            Self::FocusWindow => "Focus window when opening a diff",
            Self::CliNoConfirmation => "No confirmation on push in the CLI",
            Self::ViewerNoConfirmation => "No confirmation on push in the viewer",
            Self::TerminalFullContext => "Full context",
            Self::TerminalFilesSort => "Sort files by",
            Self::TerminalNoConfirmation => "No confirmation on push in the terminal",
        }
    }

    pub const fn hint(self) -> &'static str {
        match self {
            Self::Theme => "Colors for the desktop viewer, saved diffs, and this terminal.",
            Self::InterfaceSize => "Scales the desktop viewer.",
            Self::ReducedMotion => {
                "Always reduce animations. When unchecked, follow your system preference."
            }
            Self::Language => "Desktop viewer and saved diffs; the terminal stays in English.",
            Self::DateFormat => "Dates use your time zone. Saved HTML diffs keep ISO dates.",
            Self::Layout | Self::Density => "Desktop viewer diff tabs.",
            Self::WrapLines => "Fit source lines to the width of desktop viewer diff tabs.",
            Self::CopyWithLineContext => {
                "Include the file path and line numbers when copying source from a diff."
            }
            Self::FocusWindow => "Bring the desktop window forward when a command opens a diff.",
            Self::CliNoConfirmation => {
                "Push immediately from the CLI. Off by default to prevent accidental pushes."
            }
            Self::ViewerNoConfirmation => {
                "Push immediately from the viewer. Off by default to prevent accidental pushes."
            }
            Self::TerminalWrapLines => "Fit source lines to the terminal width.",
            Self::TerminalFullContext => "Show whole files instead of the changed hunks.",
            Self::TerminalFilesSort => "Order the terminal files and diffs by path or by changes.",
            Self::TerminalNoConfirmation => {
                "Push immediately from the terminal. Off by default to prevent accidental pushes."
            }
        }
    }

    pub fn value(self, settings: &ViewerUserSettings) -> FieldValue {
        let choice = |index, names| FieldValue::Choice { index, names };
        let terminal = settings.tui_preferences;
        match self {
            Self::Theme => choice(
                THEMES
                    .iter()
                    .position(|theme| *theme == settings.configured_theme)
                    .unwrap_or_default(),
                &THEME_NAMES,
            ),
            Self::InterfaceSize => choice(
                usize::try_from(
                    settings
                        .accessibility
                        .ui_scale_percent
                        .into_inner()
                        .saturating_sub(SCALE_PERCENT_MIN)
                        / SCALE_PERCENT_STEP,
                )
                .unwrap_or_default(),
                &SCALE_NAMES,
            ),
            Self::ReducedMotion => FieldValue::Toggle(settings.accessibility.reduce_motion),
            Self::Language => choice(
                ViewerLanguage::ALL
                    .iter()
                    .position(|language| *language == settings.language)
                    .unwrap_or_default(),
                &LANGUAGE_NAMES,
            ),
            Self::DateFormat => choice(
                DATE_FORMATS
                    .iter()
                    .position(|format| *format == settings.date_format)
                    .unwrap_or_default(),
                &DATE_FORMAT_NAMES,
            ),
            Self::Layout => choice(
                usize::from(settings.render_options.layout == ViewerDiffLayout::Split),
                &LAYOUT_NAMES,
            ),
            Self::Density => choice(
                usize::from(settings.render_options.density == ViewerDiffDensity::Full),
                &DENSITY_NAMES,
            ),
            Self::WrapLines => FieldValue::Toggle(settings.render_options.wrap_lines),
            Self::CopyWithLineContext => FieldValue::Toggle(settings.copy_with_line_context),
            Self::FocusWindow => FieldValue::Toggle(settings.focus_window_on_diff),
            Self::CliNoConfirmation => FieldValue::Toggle(!settings.push_confirmation.cli_required),
            Self::ViewerNoConfirmation => {
                FieldValue::Toggle(!settings.push_confirmation.viewer_required)
            }
            Self::TerminalWrapLines => FieldValue::Toggle(terminal.wrap_lines),
            Self::TerminalFullContext => FieldValue::Toggle(terminal.full_context),
            Self::TerminalFilesSort => choice(
                usize::from(terminal.files_sort == DiffFilesSort::Changes),
                &FILES_SORT_NAMES,
            ),
            Self::TerminalNoConfirmation => {
                FieldValue::Toggle(!settings.push_confirmation.tui_required)
            }
        }
    }

    /// The edit that moves this setting one value in `direction`, or toggles it.
    pub fn edit(self, settings: &ViewerUserSettings, direction: Direction) -> EditSettingsRequest {
        let mut edit = EditSettingsRequest {
            expected_revision: Some(settings.revision),
            ..EditSettingsRequest::default()
        };
        let index = match self.value(settings) {
            FieldValue::Toggle(value) => {
                self.toggle(&mut edit, !value);
                return edit;
            }
            FieldValue::Choice { index, names } => {
                let count = names.len();
                match direction {
                    Direction::Forward => (index + 1) % count,
                    Direction::Backward => (index + count - 1) % count,
                }
            }
        };
        self.choose(&mut edit, index);
        edit
    }

    fn toggle(self, edit: &mut EditSettingsRequest, value: bool) {
        let update = FieldUpdate::Update(value);
        let opposite = FieldUpdate::Update(!value);
        match self {
            Self::ReducedMotion => edit.reduce_motion = update,
            Self::WrapLines => edit.wrap_lines = update,
            Self::CopyWithLineContext => edit.copy_with_line_context = update,
            Self::FocusWindow => edit.focus_window_on_diff = update,
            Self::CliNoConfirmation => edit.push_confirmation_required = opposite,
            Self::ViewerNoConfirmation => edit.viewer_push_confirmation_required = opposite,
            Self::TerminalWrapLines => edit.tui_wrap_lines = update,
            Self::TerminalFullContext => edit.tui_full_context = update,
            Self::TerminalNoConfirmation => edit.tui_push_confirmation_required = opposite,
            Self::Theme
            | Self::InterfaceSize
            | Self::Language
            | Self::DateFormat
            | Self::Layout
            | Self::Density
            | Self::TerminalFilesSort => {}
        }
    }

    fn choose(self, edit: &mut EditSettingsRequest, index: usize) {
        match self {
            Self::Theme => {
                edit.theme = THEMES
                    .get(index)
                    .copied()
                    .flatten()
                    .map_or(FieldUpdate::Clear, FieldUpdate::Update);
            }
            Self::InterfaceSize => {
                let percent = u32::try_from(index)
                    .ok()
                    .and_then(|index| index.checked_mul(SCALE_PERCENT_STEP))
                    .and_then(|offset| offset.checked_add(SCALE_PERCENT_MIN))
                    .and_then(|percent| ViewerScalePercent::try_new(percent).ok());
                if let Some(percent) = percent {
                    edit.ui_scale_percent = FieldUpdate::Update(percent);
                }
            }
            Self::Language => {
                if let Some(language) = ViewerLanguage::ALL.get(index) {
                    edit.language = FieldUpdate::Update(*language);
                }
            }
            Self::DateFormat => {
                if let Some(format) = DATE_FORMATS.get(index) {
                    edit.date_format = FieldUpdate::Update(*format);
                }
            }
            Self::Layout => {
                edit.layout = FieldUpdate::Update(if index == 1 {
                    ViewerDiffLayout::Split
                } else {
                    ViewerDiffLayout::Unified
                });
            }
            Self::Density => {
                edit.density = FieldUpdate::Update(if index == 1 {
                    ViewerDiffDensity::Full
                } else {
                    ViewerDiffDensity::Compact
                });
            }
            Self::TerminalFilesSort => {
                edit.tui_files_sort = FieldUpdate::Update(if index == 1 {
                    DiffFilesSort::Changes
                } else {
                    DiffFilesSort::Path
                });
            }
            Self::ReducedMotion
            | Self::WrapLines
            | Self::CopyWithLineContext
            | Self::FocusWindow
            | Self::CliNoConfirmation
            | Self::ViewerNoConfirmation
            | Self::TerminalWrapLines
            | Self::TerminalFullContext
            | Self::TerminalNoConfirmation => {}
        }
    }
}
