use ratatui::{
    buffer::Buffer,
    crossterm::event::{MouseButton, MouseEvent, MouseEventKind},
    layout::Position,
    style::Modifier,
};

use super::*;

fn fixture(lines: &[&str], width: u16, colors: bool) -> Pager {
    let mut pager = pager();
    pager.theme = ThemeStyles::new(ViewerTheme::Dark, colors);
    let mut files = files();
    files.truncate(1);
    files[0].path = "x.rs".into();
    files[0].compact = lines
        .iter()
        .enumerate()
        .map(|(index, text)| row(u32::try_from(index + 1).unwrap(), text))
        .collect();
    pager.replace(document(files));
    pager.prepare_frame(width, 30);
    pager
}

fn mouse(pager: &mut Pager, kind: MouseEventKind, position: Position) -> input::Action {
    input::mouse(
        pager,
        MouseEvent {
            kind,
            column: position.x,
            row: position.y,
            modifiers: KeyModifiers::NONE,
        },
    )
}

fn position(buffer: &Buffer, needle: &str) -> Position {
    let found = (0..buffer.area.height).find_map(|y| {
        let mut line = String::new();
        let mut columns = Vec::new();
        for x in 0..buffer.area.width {
            let symbol = buffer[(x, y)].symbol();
            columns.extend(std::iter::repeat_n(x, symbol.len()));
            line.push_str(symbol);
        }
        line.find(needle)
            .map(|byte| Position::new(columns[byte], y))
    });
    assert!(found.is_some(), "missing {needle:?} in {buffer:?}");
    found.unwrap()
}

fn drag(pager: &mut Pager, start: Position, end: Position) {
    assert!(matches!(
        mouse(pager, MouseEventKind::Down(MouseButton::Left), start),
        input::Action::Continue
    ));
    assert!(matches!(
        mouse(pager, MouseEventKind::Drag(MouseButton::Left), end),
        input::Action::Continue
    ));
    assert!(matches!(
        mouse(pager, MouseEventKind::Up(MouseButton::Left), end),
        input::Action::CopySelection
    ));
}

fn copied(pager: &Pager) -> String {
    pager.selection.unwrap().text(pager).unwrap()
}

#[test]
fn selection_copies_logical_lines_without_gutters_or_wrap_breaks_in_both_directions() {
    let lines = [
        "alpha beta gamma delta epsilon zeta eta theta",
        "",
        "  omega end",
    ];
    for width in [24, 45, 120] {
        for reverse in [false, true] {
            let mut pager = fixture(&lines, width, true);
            let buffer = screen_buffer(&mut pager, width, 30);
            let start = position(&buffer, "alpha");
            let mut end = position(&buffer, "omega");
            end.x += 4;
            let (start, end) = if reverse { (end, start) } else { (start, end) };
            drag(&mut pager, start, end);
            assert_eq!(copied(&pager), format!("{}\n\n  omega", lines[0]));
            pager.prepare_frame(80, 30);
            assert_eq!(copied(&pager), format!("{}\n\n  omega", lines[0]));
            pager.toggle_wrap();
            assert_eq!(copied(&pager), format!("{}\n\n  omega", lines[0]));
        }
    }
}

#[test]
fn selection_keeps_graphemes_and_syntax_colors_and_is_visible_without_color() {
    for colors in [true, false] {
        let mut pager = fixture(&["let 界e\u{301}👩‍💻 end"], 80, colors);
        let mut rows = files();
        rows.truncate(1);
        let text = "let 界e\u{301}👩‍💻 end";
        let mut source = row(1, text);
        source.syntax.push(gtl_wire::viewer::ViewerCodeSpan {
            byte_start: 0,
            byte_end: text.len(),
            syntax_class: Some(gtl_wire::viewer::ViewerSyntaxClass::Keyword),
            changed: false,
        });
        rows[0].compact = vec![source];
        pager.replace(document(rows));
        let buffer = screen_buffer(&mut pager, 80, 30);
        let start = position(&buffer, "界");
        let mut end = position(&buffer, "👩‍💻");
        end.x += 1;
        drag(&mut pager, Position::new(start.x + 1, start.y), end);
        assert_eq!(copied(&pager), "界e\u{301}👩‍💻");
        let selected = screen_buffer(&mut pager, 80, 30);
        for x in [start.x, start.x + 2, end.x - 1] {
            let cell = &selected[(x, start.y)];
            assert_eq!(cell.fg, buffer[(x, start.y)].fg);
            if colors {
                assert_eq!(Some(cell.bg), pager.theme.text_selection.bg);
            } else {
                assert!(cell.modifier.contains(Modifier::REVERSED));
            }
        }
        let gutter = pager.screen().content.x;
        assert_eq!(selected[(gutter, start.y)], buffer[(gutter, start.y)]);
    }
}

#[test]
fn selection_uses_horizontal_clipping_and_the_rendered_tab_expansion() {
    let mut pager = fixture(&["界\talpha beta gamma end"], 45, true);
    pager.toggle_wrap();
    pager.pan(Direction::Forward);
    let buffer = screen_buffer(&mut pager, 45, 30);
    let start = position(&buffer, "alpha");
    let mut end = position(&buffer, "gamma");
    end.x += 4;
    drag(&mut pager, start, end);
    assert_eq!(copied(&pager), "alpha beta gamma");
    pager.pan(Direction::Backward);
    let buffer = screen_buffer(&mut pager, 45, 30);
    let start = position(&buffer, "界");
    let end = position(&buffer, "alpha");
    drag(&mut pager, start, end);
    assert_eq!(copied(&pager), "界  a");
}

#[test]
fn selection_survives_wrapping_previously_unseen_rows_above_it() {
    let mut lines = vec![
        "    let source = render(\"café 界 👩‍💻\").with_context(\"source row\");";
        100
    ];
    lines.push("copy this target");
    let mut pager = fixture(&lines, 45, true);
    pager.set_search("copy this target".into());
    pager.find_first();
    let buffer = screen_buffer(&mut pager, 45, 30);
    let start = position(&buffer, "copy");
    let mut end = position(&buffer, "target");
    end.x += 5;
    drag(&mut pager, start, end);
    assert_eq!(copied(&pager), "copy this target");

    pager.scroll(Direction::Backward, 40);
    screen_buffer(&mut pager, 45, 30);
    assert_eq!(copied(&pager), "copy this target");
    pager.find_first();
    let buffer = screen_buffer(&mut pager, 45, 30);
    assert_eq!(Some(buffer[start].bg), pager.theme.text_selection.bg);
    assert_eq!(copied(&pager), "copy this target");
}

#[test]
fn clicks_do_not_copy_and_escape_clears_before_quitting() {
    let mut pager = fixture(&["select this text"], 80, true);
    let buffer = screen_buffer(&mut pager, 80, 30);
    let start = position(&buffer, "select");
    let end = position(&buffer, "text");
    mouse(&mut pager, MouseEventKind::Down(MouseButton::Left), start);
    assert!(matches!(
        mouse(&mut pager, MouseEventKind::Up(MouseButton::Left), start),
        input::Action::Continue
    ));
    assert!(pager.selection.is_none());
    drag(&mut pager, start, end);
    assert!(matches!(
        input::handle(&mut pager, KeyCode::Esc.into()),
        input::Action::Continue
    ));
    assert!(pager.selection.is_none());
    assert!(matches!(
        input::handle(&mut pager, KeyCode::Esc.into()),
        input::Action::Quit
    ));
    drag(&mut pager, start, end);
    assert!(matches!(
        input::handle(
            &mut pager,
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
        ),
        input::Action::Quit
    ));
}

#[test]
fn changed_content_invalidates_selection_and_hidden_diff_does_not_select() {
    let mut pager = fixture(&["alpha beta"], 45, true);
    let buffer = screen_buffer(&mut pager, 45, 30);
    let start = position(&buffer, "alpha");
    let end = position(&buffer, "beta");
    drag(&mut pager, start, end);
    pager.toggle_full_context();
    assert!(pager.selection.is_none());
    pager.mode = Mode::Help { offset: 0 };
    mouse(&mut pager, MouseEventKind::Down(MouseButton::Left), start);
    assert!(pager.selection.is_none());
}

#[test]
fn dragging_outside_the_diff_stays_in_selection_and_copy_is_bounded() {
    let lines = vec!["abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ---"; 2000];
    let mut pager = fixture(&lines, 120, true);
    let buffer = screen_buffer(&mut pager, 120, 30);
    let start = position(&buffer, "abcdefghijklmnopqrstuvwxyz");
    mouse(&mut pager, MouseEventKind::Down(MouseButton::Left), start);
    mouse(
        &mut pager,
        MouseEventKind::Drag(MouseButton::Left),
        Position::new(119, 29),
    );
    assert_eq!(pager.offset(), 1);
    assert!(matches!(pager.mode, Mode::Pager));
    pager.scroll_to_end();
    let end = Position::new(119, 29);
    assert!(matches!(
        mouse(&mut pager, MouseEventKind::Up(MouseButton::Left), end),
        input::Action::CopySelection
    ));
    assert!(
        pager
            .selection
            .unwrap()
            .text(&pager)
            .unwrap_err()
            .to_string()
            .contains("64 KiB")
    );
}
