mod palette;

use gtl_wire::{
    terminal_diff::RowKind,
    viewer::{ViewerFileStatus, ViewerSyntaxClass, ViewerTheme},
};
use palette::Palette;
use ratatui::style::{Modifier, Style};

#[derive(Clone)]
pub(super) struct ThemeStyles {
    pub background: Style,
    pub surface: Style,
    pub surface_bold: Style,
    pub text: Style,
    pub text_bold: Style,
    pub muted: Style,
    pub border: Style,
    pub accent: Style,
    pub accent_bold: Style,
    pub badge: Style,
    pub selected: Style,
    pub text_selection: Style,
    pub selected_control: Style,
    pub added: Style,
    pub removed: Style,
    pub added_ink: Style,
    pub removed_ink: Style,
    pub scrollbar: Style,
    pub row_markers: RowMarkers,
    row_context: Style,
    row_added: Style,
    row_removed: Style,
    row_hunk: Style,
    row_meta: Style,
    gutter_context: Style,
    gutter_added: Style,
    gutter_removed: Style,
    syntax: SyntaxSlots<Style>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RowMarkers {
    Hidden,
    Shown,
}

#[derive(Clone, Copy)]
struct SyntaxSlots<T> {
    keyword: T,
    string: T,
    comment: T,
    type_name: T,
    function: T,
    number: T,
    constant: T,
    operator: T,
    tag: T,
    variable: T,
}

impl<T: Copy> SyntaxSlots<T> {
    fn map<U>(self, slot: impl Fn(T) -> U) -> SyntaxSlots<U> {
        SyntaxSlots {
            keyword: slot(self.keyword),
            string: slot(self.string),
            comment: slot(self.comment),
            type_name: slot(self.type_name),
            function: slot(self.function),
            number: slot(self.number),
            constant: slot(self.constant),
            operator: slot(self.operator),
            tag: slot(self.tag),
            variable: slot(self.variable),
        }
    }

    const fn get(&self, class: ViewerSyntaxClass) -> T {
        match class {
            ViewerSyntaxClass::Keyword => self.keyword,
            ViewerSyntaxClass::String => self.string,
            ViewerSyntaxClass::Comment => self.comment,
            ViewerSyntaxClass::Type => self.type_name,
            ViewerSyntaxClass::Function => self.function,
            ViewerSyntaxClass::Number => self.number,
            ViewerSyntaxClass::Constant => self.constant,
            ViewerSyntaxClass::Operator => self.operator,
            ViewerSyntaxClass::Tag => self.tag,
            ViewerSyntaxClass::Variable => self.variable,
        }
    }
}

impl ThemeStyles {
    pub(super) fn new(theme: ViewerTheme, colors: bool) -> Self {
        let palette = Palette::new(theme);
        let foreground = |color| {
            if colors {
                Style::default().fg(color)
            } else {
                Style::default()
            }
        };
        let background = |style: Style, color| {
            if colors { style.bg(color) } else { style }
        };
        let text = foreground(palette.text);
        let code = foreground(palette.code);
        let surface = background(text, palette.surface);
        let selected = background(Style::default(), palette.selected).add_modifier(Modifier::BOLD);
        let mut syntax = palette.syntax.map(foreground);
        syntax.keyword = syntax.keyword.add_modifier(Modifier::BOLD);
        syntax.comment = syntax.comment.add_modifier(Modifier::ITALIC);
        Self {
            background: background(text, palette.background),
            surface,
            surface_bold: surface.add_modifier(Modifier::BOLD),
            text,
            text_bold: text.add_modifier(Modifier::BOLD),
            muted: foreground(palette.muted),
            border: foreground(palette.border),
            accent: foreground(palette.accent),
            accent_bold: foreground(palette.accent).add_modifier(Modifier::BOLD),
            badge: background(foreground(palette.background), palette.accent)
                .add_modifier(Modifier::BOLD),
            selected,
            text_selection: if colors {
                background(Style::default(), palette.selected)
            } else {
                Style::default().add_modifier(Modifier::REVERSED)
            },
            selected_control: selected.patch(foreground(palette.accent)),
            added: foreground(palette.added),
            removed: foreground(palette.removed),
            added_ink: foreground(palette.added_ink),
            removed_ink: foreground(palette.removed_ink),
            scrollbar: foreground(palette.scrollbar),
            row_markers: if colors {
                RowMarkers::Hidden
            } else {
                RowMarkers::Shown
            },
            row_context: code,
            row_added: background(code, palette.added_background),
            row_removed: background(code, palette.removed_background),
            row_hunk: background(foreground(palette.gutter), palette.sunk),
            row_meta: foreground(palette.muted),
            gutter_context: foreground(palette.gutter),
            gutter_added: background(foreground(palette.added), palette.added_gutter),
            gutter_removed: background(foreground(palette.removed), palette.removed_gutter),
            syntax,
        }
    }

    pub(super) const fn row(&self, kind: RowKind) -> Style {
        match kind {
            RowKind::Context => self.row_context,
            RowKind::Added => self.row_added,
            RowKind::Removed => self.row_removed,
            RowKind::Hunk => self.row_hunk,
            RowKind::Meta => self.row_meta,
        }
    }

    pub(super) const fn gutter(&self, kind: RowKind) -> Style {
        match kind {
            RowKind::Added => self.gutter_added,
            RowKind::Removed => self.gutter_removed,
            RowKind::Context | RowKind::Hunk | RowKind::Meta => self.gutter_context,
        }
    }

    pub(super) const fn syntax(&self, class: ViewerSyntaxClass) -> Style {
        self.syntax.get(class)
    }

    /// The viewer's file status letter and colour, which stays readable without colour.
    pub(super) const fn file_status(&self, status: ViewerFileStatus) -> (&'static str, Style) {
        match status {
            ViewerFileStatus::Modified => ("M ", self.muted),
            ViewerFileStatus::Renamed => ("R ", self.accent),
            ViewerFileStatus::Added => ("A ", self.added_ink),
            ViewerFileStatus::Deleted => ("D ", self.removed_ink),
        }
    }
}
