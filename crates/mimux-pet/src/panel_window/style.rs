//! The Iced panels' look: the Solid box palette of `crate::palette` and Maple Mono, each panel a
//! block whose far side and base sit in shade, with keys that press down in Clawd's clay.

use iced::{
    Background, Border, Color, Element, Font, Length, Padding, Shadow, Theme,
    alignment::Vertical,
    font::{Family, Weight},
    theme::Palette,
    widget::{Column, Row, button, column, container, row, space},
};

use crate::{
    canvas::Rgba,
    paint, palette,
    sprites::{self, Sprite},
};

const fn color(rgba: Rgba) -> Color {
    Color::from_rgb8(rgba.red, rgba.green, rgba.blue)
}

pub const FACE: Color = color(palette::FACE);
pub const SIDE: Color = color(palette::SIDE);
pub const LIP: Color = color(palette::LIP);
pub const WELL: Color = color(palette::WELL);
pub const INK: Color = color(palette::INK);
pub const MUTED: Color = color(palette::MUTED);
pub const FAINT: Color = color(palette::FAINT);
pub const CLAWD: Color = color(palette::CLAWD);
pub const CLAY_SHADE: Color = color(palette::CLAY_SHADE);
const LIP_HOVER: Color = color(palette::LIP_HOVER);
pub const ON_CLAY: Color = color(palette::ON_CLAY);
pub const WARN: Color = color(palette::WARN);
/// The hourglass's sand, as Clawd's hourglass draws it.
const SAND: Color = color(paint::SAND);
pub const ALERT: Color = color(palette::ALERT);
pub const DONE: Color = color(palette::DONE);

pub const FONT: Font = Font {
    family: Family::Name("Maple Mono"),
    ..Font::MONOSPACE
};
pub const FONT_BOLD: Font = Font {
    weight: Weight::Bold,
    ..FONT
};

const TERMINAL_FONT_PT: f32 = 11.0;
const PX_PER_PT: f32 = 96.0 / 72.0;
/// The terminal's font size, so panel text reads like the terminal beside it.
pub const TEXT_SIZE: f32 = TERMINAL_FONT_PT * PX_PER_PT;
/// One text line; fixed so a panel can size its window from its line count.
pub const LINE_PX: f32 = 22.0;
/// One of Clawd's art pixels at the 100% size.
pub const PIXEL_PX: f32 = 6.0;
/// A block's shaded far side, one of Clawd's pixels deep.
pub const BLOCK_SIDE_PX: f32 = PIXEL_PX;
/// A block's shaded base, and how far its far side starts below the top.
pub const BLOCK_BASE_PX: f32 = PIXEL_PX / 2.0;
/// The lit top edge of a block, and the panels' rules.
pub const LIP_PX: f32 = 2.0;
/// How much taller than its content the block frame draws a panel.
pub const FRAME_HEIGHT_PX: f32 = LIP_PX + BLOCK_BASE_PX;
const KEY_DEPTH_PX: f32 = 3.0;
const KEY_PADDING_X: f32 = 10.0;
const SWITCH_WIDTH_PX: f32 = 36.0;
const SWITCH_KNOB_PX: f32 = 14.0;
const SWITCH_INSET_PX: f32 = 3.0;
pub const METER_CELL_COUNT: u8 = 10;
const METER_CELL_GAP_PX: f32 = 2.0;
/// One pixel of the hourglass sprite, small enough to fit it in a text line.
const HOURGLASS_PIXEL_PX: f32 = 2.0;
/// One pixel of the panels' icons.
const ICON_PIXEL_PX: f32 = 2.0;
/// The hourglass as it reads mid-run, sand both above and below.
const HOURGLASS: Sprite = sprites::HOURGLASS[1];

pub fn theme() -> Theme {
    Theme::custom(
        "Desk",
        Palette {
            background: FACE,
            text: INK,
            primary: CLAWD,
            success: INK,
            warning: WARN,
            danger: ALERT,
        },
    )
}

pub fn square(width: f32, color: Color) -> Border {
    Border {
        color,
        width,
        radius: 0.0.into(),
    }
}

pub fn filled(background: Color, border: Border) -> container::Style {
    container::Style {
        text_color: Some(INK),
        background: Some(Background::Color(background)),
        border,
        shadow: Shadow::default(),
        snap: true,
    }
}

/// A flat block of one color.
pub fn fill(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_theme| filled(color, square(0.0, color))
}

/// A `WELL` rule across the panel, two pixels thick as the block's lit edge is.
pub fn rule<'a, Message: 'a>() -> Element<'a, Message> {
    container(space::horizontal())
        .width(Length::Fill)
        .height(LIP_PX)
        .style(fill(WELL))
        .into()
}

/// The panel as a block of Clawd's material: `content` on a `FACE` lit along its top edge, with
/// the far side and base in `SIDE`. The window's shape cuts away the corner above the far side.
pub fn block_frame<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let lip = container(space::horizontal())
        .width(Length::Fill)
        .height(LIP_PX)
        .style(fill(LIP));
    let face = container(column![lip, container(content).height(Length::Fill)])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(fill(FACE));
    container(face)
        .padding(Padding::ZERO.left(BLOCK_SIDE_PX).bottom(BLOCK_BASE_PX))
        .width(Length::Fill)
        .height(Length::Fill)
        .style(fill(SIDE))
        .into()
}

/// How a key sits on the face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyPosition {
    /// Raised, its base in shade below it.
    Up,
    /// Pressed into the face in clay, as the picked choice or the action to take.
    Down,
}

/// A key holding `label`: raised in `LIP` until pressed down in clay. Without `on_press`, it
/// stands faint and takes no presses.
pub fn key<'a, Message: Clone + 'a>(
    label: impl Into<Element<'a, Message>>,
    position: KeyPosition,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let depth = |color: Color| {
        container(space::horizontal())
            .width(Length::Fill)
            .height(KEY_DEPTH_PX)
            .style(fill(color))
    };
    let face = container(label).padding(Padding::from([1.0, KEY_PADDING_X]));
    let content = match position {
        KeyPosition::Up => column![face, depth(SIDE)],
        KeyPosition::Down => column![depth(CLAY_SHADE), face],
    };
    button(content.width(Length::Shrink))
        .padding(0)
        .style(move |_theme, status| key_style(position, status))
        .on_press_maybe(on_press)
        .into()
}

fn key_style(position: KeyPosition, status: button::Status) -> button::Style {
    let is_hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let (background, text_color) = match (position, is_hovered) {
        _ if status == button::Status::Disabled => (LIP, FAINT),
        (KeyPosition::Down, _) => (CLAWD, ON_CLAY),
        (KeyPosition::Up, true) => (LIP_HOVER, INK),
        (KeyPosition::Up, false) => (LIP, MUTED),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: square(0.0, background),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// An on and off switch: a sunk `SIDE` track whose knob sits right in clay while on.
pub fn switch<'a, Message: Clone + 'a>(is_on: bool, on_press: Message) -> Element<'a, Message> {
    let knob = container(space::horizontal())
        .width(SWITCH_KNOB_PX)
        .height(SWITCH_KNOB_PX)
        .style(fill(if is_on { CLAWD } else { FAINT }));
    let travel = space::horizontal().width(Length::Fill);
    let track = if is_on {
        row![travel, knob]
    } else {
        row![knob, travel]
    };
    button(
        container(track)
            .width(SWITCH_WIDTH_PX)
            .height(SWITCH_KNOB_PX + 2.0 * SWITCH_INSET_PX)
            .padding(SWITCH_INSET_PX),
    )
    .padding(0)
    .style(|_theme, _status| button::Style {
        background: Some(Background::Color(SIDE)),
        text_color: INK,
        border: square(0.0, SIDE),
        shadow: Shadow::default(),
        snap: true,
    })
    .on_press(on_press)
    .into()
}

/// How many of a meter's cells a share of its whole fills, from 0 to 1.
pub fn meter_cells_filled(share: f32) -> u8 {
    let share = if share.is_nan() {
        0.0
    } else {
        share.clamp(0.0, 1.0)
    };
    let cells = (share * f32::from(METER_CELL_COUNT)).round();
    (0..=METER_CELL_COUNT)
        .find(|count| f32::from(*count) >= cells)
        .unwrap_or(METER_CELL_COUNT)
}

/// Ten of Clawd's pixels, the first `filled_cell_count` in `fill_color` and the rest in `LIP`,
/// matching the usage line's meter.
pub fn meter<'a, Message: 'a>(filled_cell_count: u8, fill_color: Color) -> Element<'a, Message> {
    let cells = (0..METER_CELL_COUNT).map(|index| {
        let color = if index < filled_cell_count {
            fill_color
        } else {
            LIP
        };
        container(space::horizontal())
            .width(PIXEL_PX)
            .height(PIXEL_PX)
            .style(fill(color))
            .into()
    });
    container(Row::with_children(cells).spacing(METER_CELL_GAP_PX))
        .height(LINE_PX)
        .align_y(Vertical::Center)
        .into()
}

/// Clawd's hourglass, as he holds it up while a session's prompt cache cools.
pub fn hourglass<'a, Message: 'a>() -> Element<'a, Message> {
    pixel_sprite(HOURGLASS, HOURGLASS_PIXEL_PX, |character| match character {
        '#' => Some(WARN),
        '*' => Some(SAND),
        _ => None,
    })
}

/// mimux-gui's plug, as the lost-server strip shows it.
pub fn plug<'a, Message: 'a>() -> Element<'a, Message> {
    one_color_sprite(sprites::PLUG, WARN)
}

/// A disclosure's chevron, pointing down while what it discloses shows.
pub fn chevron<'a, Message: 'a>(is_open: bool) -> Element<'a, Message> {
    let sprite = if is_open {
        sprites::CHEVRON_DOWN
    } else {
        sprites::CHEVRON_RIGHT
    };
    one_color_sprite(sprite, FAINT)
}

/// An arrow leaving a box, on the key that opens a session in mimux-gui.
pub fn open_outward<'a, Message: 'a>() -> Element<'a, Message> {
    one_color_sprite(sprites::OPEN_OUTWARD, MUTED)
}

fn one_color_sprite<'a, Message: 'a>(sprite: Sprite, color: Color) -> Element<'a, Message> {
    pixel_sprite(sprite, ICON_PIXEL_PX, move |character| {
        (character == '#').then_some(color)
    })
}

/// `sprite` with each pixel a `pixel_px` square, colored by `palette` or left transparent.
fn pixel_sprite<'a, Message: 'a>(
    sprite: Sprite,
    pixel_px: f32,
    palette: impl Fn(char) -> Option<Color>,
) -> Element<'a, Message> {
    let rows = sprite.iter().map(|sprite_row| {
        let pixels = sprite_row.chars().map(|character| {
            let pixel = container(space::horizontal())
                .width(pixel_px)
                .height(pixel_px);
            match palette(character) {
                Some(color) => pixel.style(fill(color)).into(),
                None => pixel.into(),
            }
        });
        Row::with_children(pixels).into()
    });
    Column::with_children(rows).into()
}

/// The title bar's close button: quiet until the pointer is over it.
pub fn close_button(_theme: &Theme, status: button::Status) -> button::Style {
    let (background, text_color) = match status {
        button::Status::Hovered | button::Status::Pressed => (LIP, INK),
        button::Status::Active | button::Status::Disabled => (FACE, FAINT),
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color,
        border: square(0.0, background),
        shadow: Shadow::default(),
        snap: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meters_round_to_the_nearest_cell() {
        assert_eq!(meter_cells_filled(0.62), 6);
        assert_eq!(meter_cells_filled(0.19), 2);
        assert_eq!(meter_cells_filled(0.0), 0);
        assert_eq!(meter_cells_filled(1.0), 10);
    }

    #[test]
    fn meters_stay_within_their_cells() {
        assert_eq!(meter_cells_filled(-0.5), 0);
        assert_eq!(meter_cells_filled(7.0), 10);
        assert_eq!(meter_cells_filled(f32::NAN), 0);
    }
}
