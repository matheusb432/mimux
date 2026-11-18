use ratatui::style::{Color, Modifier, Style};
use rmpv::Value;

const GRID_CELLS_MAX: usize = 1 << 20;
const HIGHLIGHTS_MAX: usize = 1 << 16;
const MODES_MAX: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CursorShape {
    Block,
    Bar,
    Underline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CursorStyle {
    pub shape: CursorShape,
    pub blinking: bool,
}

#[derive(Clone, Copy, Default)]
struct Highlight {
    foreground: Option<Color>,
    background: Option<Color>,
    modifiers: Modifier,
}

struct Cell {
    symbol: String,
    highlight: usize,
}

impl Cell {
    fn blank() -> Self {
        Self {
            symbol: " ".into(),
            highlight: 0,
        }
    }

    fn set(&mut self, symbol: &str, highlight: usize) {
        self.symbol.clear();
        if symbol.chars().any(char::is_control) {
            self.symbol.push(' ');
        } else {
            self.symbol.push_str(symbol);
        }
        self.highlight = highlight;
    }
}

/// Neovim's single line grid, following `ext_linegrid` redraw events.
pub(crate) struct NvimScreen {
    width: usize,
    height: usize,
    cells: Vec<Cell>,
    highlights: Vec<Highlight>,
    foreground_default: Option<Color>,
    background_default: Option<Color>,
    cursor_row: usize,
    cursor_column: usize,
    cursor_style_enabled: bool,
    cursor_styles: Vec<Option<CursorStyle>>,
    mode_index: usize,
    busy: bool,
}

impl NvimScreen {
    pub fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            cells: Vec::new(),
            highlights: Vec::new(),
            foreground_default: None,
            background_default: None,
            cursor_row: 0,
            cursor_column: 0,
            cursor_style_enabled: false,
            cursor_styles: Vec::new(),
            mode_index: 0,
            busy: false,
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Returns the cell's text, empty for the second column of a wide character, and its style.
    /// The default background stays transparent so the pane keeps the terminal background.
    pub fn cell(&self, row: usize, column: usize) -> Option<(&str, Style)> {
        if column >= self.width {
            return None;
        }
        let cell = self.cells.get(row * self.width + column)?;
        let highlight = self
            .highlights
            .get(cell.highlight)
            .copied()
            .unwrap_or_default();
        let mut style = Style::new().add_modifier(highlight.modifiers);
        if let Some(foreground) = highlight.foreground.or(self.foreground_default) {
            style = style.fg(foreground);
        }
        if let Some(background) = highlight
            .background
            .filter(|background| Some(*background) != self.background_default)
        {
            style = style.bg(background);
        }
        Some((&cell.symbol, style))
    }

    /// Hidden while Neovim reports itself busy.
    pub fn cursor(&self) -> Option<(usize, usize)> {
        (!self.busy).then_some((self.cursor_row, self.cursor_column))
    }

    pub fn cursor_style(&self) -> Option<CursorStyle> {
        if !self.cursor_style_enabled {
            return None;
        }
        self.cursor_styles.get(self.mode_index).copied().flatten()
    }

    /// Applies one `redraw` notification and reports whether it ended a frame with `flush`.
    pub fn apply_redraw(&mut self, batches: &[Value]) -> bool {
        let mut flushed = false;
        for batch in batches {
            let Some([name, calls @ ..]) = batch.as_array().map(Vec::as_slice) else {
                continue;
            };
            let Some(name) = name.as_str() else {
                continue;
            };
            for args in calls.iter().filter_map(Value::as_array) {
                flushed |= self.apply_event(name, args);
            }
        }
        flushed
    }

    fn apply_event(&mut self, name: &str, args: &[Value]) -> bool {
        match name {
            "grid_resize" => self.resize(args),
            "grid_clear" => self.cells.iter_mut().for_each(|cell| cell.set(" ", 0)),
            "grid_line" => self.line(args),
            "grid_scroll" => self.scroll(args),
            "grid_cursor_goto" => {
                self.cursor_row = usize_at(args, 1).unwrap_or(self.cursor_row);
                self.cursor_column = usize_at(args, 2).unwrap_or(self.cursor_column);
            }
            "hl_attr_define" => self.define_highlight(args),
            "default_colors_set" => {
                self.foreground_default = args.first().and_then(rgb);
                self.background_default = args.get(1).and_then(rgb);
            }
            "mode_info_set" => self.define_modes(args),
            "mode_change" => self.mode_index = usize_at(args, 1).unwrap_or(self.mode_index),
            "busy_start" => self.busy = true,
            "busy_stop" => self.busy = false,
            "flush" => return true,
            _ => {}
        }
        false
    }

    fn resize(&mut self, args: &[Value]) {
        let (Some(width), Some(height)) = (usize_at(args, 1), usize_at(args, 2)) else {
            return;
        };
        let height = height.min(GRID_CELLS_MAX / width.max(1));
        let mut cells: Vec<_> = std::iter::repeat_with(Cell::blank)
            .take(width * height)
            .collect();
        // Neovim can postpone the redraw, such as while an operator is pending.
        for row in 0..height.min(self.height) {
            for column in 0..width.min(self.width) {
                std::mem::swap(
                    &mut cells[row * width + column],
                    &mut self.cells[row * self.width + column],
                );
            }
        }
        self.width = width;
        self.height = height;
        self.cells = cells;
    }

    fn line(&mut self, args: &[Value]) {
        let (Some(row), Some(mut column), Some(cells)) = (
            usize_at(args, 1),
            usize_at(args, 2),
            args.get(3).and_then(Value::as_array),
        ) else {
            return;
        };
        if row >= self.height {
            return;
        }
        // A cell without a highlight ID reuses the previous cell's.
        let mut highlight = 0;
        for cell in cells {
            let Some(cell) = cell.as_array() else {
                return;
            };
            let Some(text) = cell.first().and_then(Value::as_str) else {
                return;
            };
            if let Some(id) = usize_at(cell, 1) {
                highlight = id;
            }
            let repeat = cell.get(2).and_then(Value::as_u64).unwrap_or(1);
            let end = usize::try_from(repeat)
                .map_or(usize::MAX, |repeat| column.saturating_add(repeat))
                .min(self.width);
            for target in column..end {
                self.cells[row * self.width + target].set(text, highlight);
            }
            column = end;
        }
    }

    /// Moves a region by whole rows; Neovim redraws the rows it uncovers.
    fn scroll(&mut self, args: &[Value]) {
        let (Some(top), Some(bottom), Some(left), Some(right), Some(rows)) = (
            usize_at(args, 1),
            usize_at(args, 2),
            usize_at(args, 3),
            usize_at(args, 4),
            args.get(5).and_then(Value::as_i64),
        ) else {
            return;
        };
        let bottom = bottom.min(self.height);
        let right = right.min(self.width);
        let Ok(distance) = usize::try_from(rows.unsigned_abs()) else {
            return;
        };
        if top >= bottom || left >= right || distance >= bottom - top {
            return;
        }
        let swap_rows = |cells: &mut Vec<Cell>, target: usize, source: usize| {
            for column in left..right {
                cells.swap(target * self.width + column, source * self.width + column);
            }
        };
        if rows > 0 {
            for row in top..bottom - distance {
                swap_rows(&mut self.cells, row, row + distance);
            }
        } else {
            for row in (top + distance..bottom).rev() {
                swap_rows(&mut self.cells, row, row - distance);
            }
        }
    }

    fn define_highlight(&mut self, args: &[Value]) {
        let (Some(id), Some(attributes)) = (usize_at(args, 0), args.get(1).and_then(Value::as_map))
        else {
            return;
        };
        if id >= HIGHLIGHTS_MAX {
            return;
        }
        let mut highlight = Highlight::default();
        for (key, value) in attributes {
            let enabled = value.as_bool() == Some(true);
            match key.as_str() {
                Some("foreground") => highlight.foreground = rgb(value),
                Some("background") => highlight.background = rgb(value),
                Some("reverse") if enabled => highlight.modifiers |= Modifier::REVERSED,
                Some("italic") if enabled => highlight.modifiers |= Modifier::ITALIC,
                Some("bold") if enabled => highlight.modifiers |= Modifier::BOLD,
                Some("strikethrough") if enabled => highlight.modifiers |= Modifier::CROSSED_OUT,
                Some("underline" | "undercurl" | "underdouble" | "underdotted" | "underdashed")
                    if enabled =>
                {
                    highlight.modifiers |= Modifier::UNDERLINED;
                }
                _ => {}
            }
        }
        if self.highlights.len() <= id {
            self.highlights.resize(id + 1, Highlight::default());
        }
        self.highlights[id] = highlight;
    }

    fn define_modes(&mut self, args: &[Value]) {
        self.cursor_style_enabled = args.first().and_then(Value::as_bool) == Some(true);
        self.cursor_styles = args
            .get(1)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MODES_MAX)
            .map(|mode| {
                let mode = mode.as_map()?;
                let field = |name: &str| {
                    mode.iter()
                        .find_map(|(key, value)| (key.as_str() == Some(name)).then_some(value))
                };
                let shape = match field("cursor_shape")?.as_str()? {
                    "block" => CursorShape::Block,
                    "vertical" => CursorShape::Bar,
                    "horizontal" => CursorShape::Underline,
                    _ => return None,
                };
                let blink_ms = |name| field(name).and_then(Value::as_u64).unwrap_or(0);
                Some(CursorStyle {
                    shape,
                    blinking: blink_ms("blinkon") > 0 && blink_ms("blinkoff") > 0,
                })
            })
            .collect();
    }
}

fn usize_at(values: &[Value], index: usize) -> Option<usize> {
    usize::try_from(values.get(index)?.as_u64()?).ok()
}

/// Neovim sends -1 for an unset color.
fn rgb(value: &Value) -> Option<Color> {
    let color = u32::try_from(value.as_i64()?).ok()?;
    let [_, red, green, blue] = color.to_be_bytes();
    Some(Color::Rgb(red, green, blue))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, calls: Vec<Vec<Value>>) -> Value {
        let mut batch = vec![Value::from(name)];
        batch.extend(calls.into_iter().map(Value::Array));
        Value::Array(batch)
    }

    fn map(entries: Vec<(&str, Value)>) -> Value {
        Value::Map(
            entries
                .into_iter()
                .map(|(key, value)| (Value::from(key), value))
                .collect(),
        )
    }

    fn cells(cells: Vec<Vec<Value>>) -> Value {
        Value::Array(cells.into_iter().map(Value::Array).collect())
    }

    fn row_text(screen: &NvimScreen, row: usize) -> String {
        (0..screen.size().0)
            .map(|column| screen.cell(row, column).unwrap().0)
            .collect()
    }

    fn screen(width: u64, height: u64) -> NvimScreen {
        let mut screen = NvimScreen::new();
        screen.apply_redraw(&[call(
            "grid_resize",
            vec![vec![1.into(), width.into(), height.into()]],
        )]);
        screen
    }

    #[test]
    fn grid_lines_repeat_cells_reuse_highlights_and_drop_control_characters() {
        let mut screen = screen(8, 2);
        let flushed = screen.apply_redraw(&[
            call(
                "default_colors_set",
                vec![vec![
                    0xab_b2bf.into(),
                    0x28_2c34.into(),
                    (-1).into(),
                    0.into(),
                    0.into(),
                ]],
            ),
            call(
                "hl_attr_define",
                vec![
                    vec![
                        1.into(),
                        map(vec![
                            ("foreground", 0xe8_730c.into()),
                            ("bold", true.into()),
                        ]),
                        map(Vec::new()),
                        Value::Array(Vec::new()),
                    ],
                    vec![
                        2.into(),
                        map(vec![
                            ("background", 0x28_2c34.into()),
                            ("reverse", true.into()),
                        ]),
                        map(Vec::new()),
                        Value::Array(Vec::new()),
                    ],
                ],
            ),
            call(
                "grid_line",
                vec![vec![
                    1.into(),
                    0.into(),
                    1.into(),
                    cells(vec![
                        vec!["#".into(), 1.into(), 2.into()],
                        vec!["x".into()],
                        vec!["\u{1b}".into(), 2.into()],
                        vec!["界".into(), 0.into()],
                        vec!["".into()],
                        vec!["z".into(), 0.into(), 9.into()],
                    ]),
                    false.into(),
                ]],
            ),
            call("flush", vec![Vec::new()]),
        ]);
        assert!(flushed);
        assert_eq!(row_text(&screen, 0), " ##x 界z");
        let (_, reused) = screen.cell(0, 3).unwrap();
        assert_eq!(reused.fg, Some(Color::Rgb(0xe8, 0x73, 0x0c)));
        assert!(reused.add_modifier.contains(Modifier::BOLD));
        let (_, reversed) = screen.cell(0, 4).unwrap();
        assert_eq!(reversed.fg, Some(Color::Rgb(0xab, 0xb2, 0xbf)));
        assert_eq!(
            reversed.bg, None,
            "the default background stays transparent"
        );
        assert!(reversed.add_modifier.contains(Modifier::REVERSED));
        assert_eq!(screen.cell(0, 6).unwrap().0, "");
    }

    #[test]
    fn scrolling_moves_region_rows_up_and_down() {
        let mut screen = screen(2, 4);
        for (row, text) in ["a", "b", "c", "d"].into_iter().enumerate() {
            screen.apply_redraw(&[call(
                "grid_line",
                vec![vec![
                    1.into(),
                    u64::try_from(row).unwrap().into(),
                    0.into(),
                    cells(vec![vec![text.into(), 0.into(), 2.into()]]),
                ]],
            )]);
        }
        let scroll = |rows: i64| {
            call(
                "grid_scroll",
                vec![vec![
                    1.into(),
                    0.into(),
                    4.into(),
                    1.into(),
                    2.into(),
                    rows.into(),
                    0.into(),
                ]],
            )
        };
        screen.apply_redraw(&[scroll(1)]);
        assert_eq!(
            (0..3).map(|row| row_text(&screen, row)).collect::<Vec<_>>(),
            ["ab", "bc", "cd"]
        );
        screen.apply_redraw(&[scroll(-2)]);
        assert_eq!(row_text(&screen, 2), "cb");
        assert_eq!(row_text(&screen, 3), "dc");
        screen.apply_redraw(&[call(
            "grid_resize",
            vec![vec![1.into(), 3.into(), 3.into()]],
        )]);
        assert_eq!(row_text(&screen, 2), "cb ");
        screen.apply_redraw(&[scroll(4), call("grid_clear", vec![vec![1.into()]])]);
        assert_eq!(row_text(&screen, 2), "   ");
    }

    #[test]
    fn mode_changes_select_cursor_styles_and_busy_hides_the_cursor() {
        let mut screen = screen(4, 2);
        assert_eq!(screen.cursor_style(), None);
        screen.apply_redraw(&[
            call(
                "mode_info_set",
                vec![vec![
                    true.into(),
                    Value::Array(vec![
                        map(vec![("cursor_shape", "block".into())]),
                        map(vec![
                            ("cursor_shape", "vertical".into()),
                            ("blinkon", 400.into()),
                            ("blinkoff", 250.into()),
                        ]),
                    ]),
                ]],
            ),
            call("mode_change", vec![vec!["insert".into(), 1.into()]]),
            call("grid_cursor_goto", vec![vec![1.into(), 1.into(), 3.into()]]),
        ]);
        assert_eq!(
            screen.cursor_style(),
            Some(CursorStyle {
                shape: CursorShape::Bar,
                blinking: true
            })
        );
        assert_eq!(screen.cursor(), Some((1, 3)));
        screen.apply_redraw(&[call("busy_start", vec![Vec::new()])]);
        assert_eq!(screen.cursor(), None);
    }
}
