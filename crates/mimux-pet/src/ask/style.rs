//! The answer form's widgets in the desk panels' look: a `WELL` rail whose open stop sits on the
//! face behind a clay edge, option rows lit `LIP` under the cursor, square boxes that fill with
//! clay once picked, and an inset field for typed answers.

use iced::{
    Background, Shadow, Theme,
    widget::{button, container, scrollable, text_input},
};

use crate::panel_window::style::{CLAWD, FACE, FAINT, INK, LIP, MUTED, SIDE, WELL, filled, square};

/// A stop on the question rail: the open one on the face, the others on the rail until hovered.
pub fn rail_item(is_open: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let is_hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (background, text_color) = match (is_open, is_hovered) {
            (true, _) => (Some(Background::Color(FACE)), INK),
            (false, true) => (Some(Background::Color(LIP)), INK),
            (false, false) => (None, MUTED),
        };
        button::Style {
            background,
            text_color,
            border: square(0.0, WELL),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The clay edge that marks the open stop on the rail.
pub fn rail_edge(is_open: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        if is_open {
            filled(CLAWD, square(0.0, CLAWD))
        } else {
            container::Style::default()
        }
    }
}

/// A choice's box: sunk and hollow, or filled with clay inside a dark rim once picked.
pub fn check(is_picked: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        if is_picked {
            filled(CLAWD, square(3.0, SIDE))
        } else {
            filled(SIDE, square(2.0, LIP))
        }
    }
}

/// Lights whatever the keyboard cursor rests on with `LIP`.
pub fn lit(is_cursor: bool) -> impl Fn(&Theme) -> container::Style {
    move |_theme| {
        if is_cursor {
            filled(LIP, square(0.0, LIP))
        } else {
            container::Style::default()
        }
    }
}

/// An option row; the cursor row and a hovered row get the `LIP` highlight.
pub fn row(is_cursor: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let is_hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = if is_cursor || is_hovered { LIP } else { FACE };
        button::Style {
            background: Some(Background::Color(background)),
            text_color: INK,
            border: square(0.0, background),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

pub fn other_input(_theme: &Theme, status: text_input::Status) -> text_input::Style {
    let border = match status {
        text_input::Status::Focused { .. } => CLAWD,
        text_input::Status::Hovered => FAINT,
        text_input::Status::Active | text_input::Status::Disabled => LIP,
    };
    text_input::Style {
        background: Background::Color(WELL),
        border: square(1.0, border),
        icon: MUTED,
        placeholder: FAINT,
        value: INK,
        selection: LIP,
    }
}

pub fn body_scroll(_theme: &Theme, _status: scrollable::Status) -> scrollable::Style {
    let rail = scrollable::Rail {
        background: None,
        border: square(0.0, FACE),
        scroller: scrollable::Scroller {
            background: Background::Color(LIP),
            border: square(0.0, LIP),
        },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: Background::Color(WELL),
            border: square(1.0, LIP),
            shadow: Shadow::default(),
            icon: MUTED,
        },
    }
}
