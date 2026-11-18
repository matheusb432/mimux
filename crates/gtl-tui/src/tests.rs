use gtl_models::tui_keybindings::TuiKeybindings;
use gtl_wire::{
    terminal_diff::{File, Row, RowKind, TerminalCommits, TerminalDiff},
    viewer::{ViewerFileStatus, ViewerTheme},
};
use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
};

use super::{
    document::{Document, FileIndex},
    input,
    motion::Direction,
    pager::{ComparisonSource, Mode, Pager},
    render,
    theme::ThemeStyles,
};

mod keybindings;
mod one_file;
pub(crate) mod push;
mod selection;

/// Settings as the server returns them for a fresh configuration file.
pub(crate) fn user_settings() -> gtl_wire::viewer::ViewerUserSettings {
    use gtl_models::{
        settings::{
            DiffFilesSort, ProjectsPageSize, ProjectsSort, PushConfirmationPreferences,
            TuiPreferences, UserSettingsRevision, ViewerAccessibility, ViewerDateFormat,
            ViewerLanguage,
        },
        viewer::{ViewerKeybindingPlatform, ViewerKeybindings, ViewerSidebarVisibility},
    };
    use gtl_wire::viewer::{
        ViewerDiffDensity, ViewerDiffLayout, ViewerRenderOptions, ViewerUserSettings,
    };

    ViewerUserSettings {
        keybindings: ViewerKeybindings::for_platform(ViewerKeybindingPlatform::Linux),
        tui_keybindings: TuiKeybindings::default(),
        tui_preferences: TuiPreferences::default(),
        accessibility: ViewerAccessibility::default(),
        language: ViewerLanguage::EnUs,
        date_format: ViewerDateFormat::Iso,
        tour_visibility: gtl_models::settings::ViewerTourVisibility::default(),
        revision: UserSettingsRevision::from_digest([1; 32]),
        focus_window_on_diff: true,
        copy_with_line_context: false,
        diff_files_sort: DiffFilesSort::default(),
        sidebars: ViewerSidebarVisibility::default(),
        projects_sort: ProjectsSort::default(),
        projects_page_size: ProjectsPageSize::default(),
        configuration_path: Some("/fixture/config/git-tools/config.toml".into()),
        configured_theme: None,
        effective_theme: ViewerTheme::default(),
        render_options: ViewerRenderOptions {
            wrap_lines: false,
            layout: ViewerDiffLayout::Unified,
            density: ViewerDiffDensity::Compact,
        },
        push_confirmation: PushConfirmationPreferences::default(),
        viewer_push_no_confirmation_projects: Vec::new(),
    }
}

/// The terminal text `draw` renders, one string per row.
pub(crate) fn rows(
    width: u16,
    height: u16,
    draw: impl FnOnce(&mut ratatui::Frame<'_>),
) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(draw).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect()
}

fn pager() -> Pager {
    Pager::new(
        ThemeStyles::new(ViewerTheme::Dark, true),
        ComparisonSource::Repository,
        TuiKeybindings::default(),
    )
}

fn row(number: u32, text: &str) -> Row {
    Row {
        kind: RowKind::Context,
        text: text.into(),
        old_line_number: Some(number),
        new_line_number: Some(number),
        syntax: Vec::new(),
    }
}

fn document(files: Vec<File>) -> Document {
    Document::from(
        TerminalDiff::try_new(
            "Repository · HEAD".into(),
            Vec::new(),
            None,
            TerminalCommits::default(),
            files,
        )
        .unwrap(),
    )
}

fn files() -> Vec<File> {
    let full = (1..=80)
        .map(|number| {
            row(
                number,
                &if number == 30 {
                    "needle 界 e\u{301} long line with repeated words to wrap on the phone".into()
                } else {
                    format!("context {number}")
                },
            )
        })
        .collect::<Vec<_>>();
    let mut compact = vec![Row {
        kind: RowKind::Hunk,
        text: "@@ -28,5 +28,5 @@".into(),
        old_line_number: None,
        new_line_number: None,
        syntax: Vec::new(),
    }];
    compact.extend_from_slice(&full[27..33]);
    vec![
        File {
            path: "src/first.rs".into(),
            status: ViewerFileStatus::Modified,
            added: 1,
            removed: 1,
            compact,
            full,
        },
        File {
            path: "src/second.rs".into(),
            status: ViewerFileStatus::Added,
            added: 1,
            removed: 0,
            compact: vec![row(1, "another needle")],
            full: Vec::new(),
        },
    ]
}

fn press(pager: &mut Pager, key: char) {
    let _ = input::handle(pager, KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
}

fn screen_buffer(pager: &mut Pager, width: u16, height: u16) -> ratatui::buffer::Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    pager.prepare_frame(width, height);
    terminal
        .draw(|frame| render::draw(frame, &*pager, false))
        .unwrap();
    terminal.backend().buffer().clone()
}

fn screen(pager: &mut Pager, width: u16, height: u16) -> String {
    screen_buffer(pager, width, height)
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect::<String>()
}

#[test]
fn wrapped_source_keeps_every_character_at_the_minimum_terminal_width() {
    let source = "abcdefghijklmnopqrstuvwx";
    let mut files = files();
    files.truncate(1);
    files[0].path = "x.rs".into();
    files[0].compact = vec![row(1, source)];
    let mut pager = pager();
    pager.prepare_frame(24, 12);
    pager.replace(document(files));

    for width in [24, 25] {
        let buffer = screen_buffer(&mut pager, width, 12);
        let content = pager.screen().content;
        let gutter = u16::try_from(pager.layout().gutter(FileIndex::new(0)).width()).unwrap();
        let mut rendered = String::new();
        for row in content.y..content.bottom() {
            for column in content.x + gutter..content.right() {
                rendered.push_str(buffer[(column, row)].symbol());
            }
        }
        assert!(rendered.contains(source), "{rendered}");
    }
}

#[test]
fn syntax_boundaries_preserve_joined_emoji_in_wrapped_and_unwrapped_frames() {
    use gtl_wire::viewer::{ViewerCodeSpan, ViewerSyntaxClass};

    let mut source = row(1, "👩‍💻 tail");
    source.syntax = [
        (0, 4, Some(ViewerSyntaxClass::Keyword)),
        (4, source.text.len(), None),
    ]
    .into_iter()
    .map(|(byte_start, byte_end, syntax_class)| ViewerCodeSpan {
        byte_start,
        byte_end,
        syntax_class,
        changed: false,
    })
    .collect();
    let mut fixture = files();
    fixture.truncate(1);
    fixture[0].compact = vec![source];
    let mut pager = pager();
    pager.replace(document(fixture));
    let foreground = pager.theme.syntax(ViewerSyntaxClass::Keyword).fg.unwrap();
    for width in [24, 45, 120] {
        for _ in 0..2 {
            pager.toggle_wrap();
            let buffer = screen_buffer(&mut pager, width, 12);
            let emoji = buffer
                .content
                .iter()
                .find(|cell| cell.symbol() == "👩‍💻")
                .unwrap();
            assert_eq!(emoji.fg, foreground);
        }
    }
}

#[test]
fn phone_layout_preserves_source_across_context_wrap_resize_and_refresh() {
    let mut pager = pager();
    pager.prepare_frame(40, 12);
    pager.replace(document(files()));
    pager.set_search("needle".into());
    pager.find_first();
    assert!(screen(&mut pager, 40, 12).contains("needle"));
    press(&mut pager, 'c');
    assert!(screen(&mut pager, 40, 12).contains("context 31"));
    press(&mut pager, 'w');
    assert!(screen(&mut pager, 100, 20).contains("needle"));
    assert!(screen(&mut pager, 32, 10).contains("needle"));
    let mut refreshed = files();
    refreshed[0].full[29].text = "refreshed needle".into();
    refreshed.insert(
        0,
        File {
            path: "before.txt".into(),
            status: ViewerFileStatus::Added,
            added: 0,
            removed: 0,
            compact: Vec::new(),
            full: Vec::new(),
        },
    );
    pager.replace(document(refreshed));
    assert!(screen(&mut pager, 40, 12).contains("refreshed needle"));
}

#[test]
fn expanding_a_hunk_keeps_its_surrounding_source_in_view() {
    let mut pager = pager();
    pager.prepare_frame(40, 12);
    pager.replace(document(files()));
    press(&mut pager, ')');
    press(&mut pager, 'c');
    let view = screen(&mut pager, 40, 12);
    assert!(view.contains("context 28"));
    assert!(view.contains("needle"));
}

#[test]
fn repeated_search_advances_even_when_matches_share_the_last_screen() {
    let mut pager = pager();
    pager.prepare_frame(100, 30);
    pager.replace(document(files()));
    pager.set_search("needle".into());
    pager.find_first();
    let first = pager.offset();
    press(&mut pager, 'n');
    assert_ne!(pager.offset(), first);
    assert!(pager.status.starts_with("Match 2/2"));
    press(&mut pager, 'n');
    assert_eq!(pager.offset(), first);
    press(&mut pager, 'N');
    assert!(pager.status.starts_with("Match 2/2"));
    press(&mut pager, 'N');
    assert_eq!(pager.offset(), first);
}

#[test]
fn search_results_follow_query_context_wrap_resize_and_refresh() {
    let mut pager = pager();
    pager.prepare_frame(100, 30);
    let mut original = files();
    original[0].full[0].text = "wrapping prefix ".repeat(8);
    pager.replace(document(original));
    pager.set_search("CONTEXT 10".into());
    pager.find_first();
    assert!(pager.status.starts_with("No matches"));
    press(&mut pager, 'c');
    pager.find_first();
    assert!(pager.status.starts_with("Match 1/1"));
    assert!(screen(&mut pager, 100, 30).contains("context 10"));

    pager.set_search("long line".into());
    for (width, height) in [(32, 12), (120, 30)] {
        pager.prepare_frame(width, height);
        press(&mut pager, 'n');
        assert!(pager.status.starts_with("Match 1/1"));
        assert_eq!(
            pager
                .layout()
                .source(
                    pager.document(),
                    &pager.layout().entry_at(pager.offset()).unwrap()
                )
                .unwrap()
                .new_line_number,
            Some(30)
        );
        press(&mut pager, 'w');
        press(&mut pager, 'n');
        assert!(pager.status.starts_with("Match 1/1"));
        assert_eq!(
            pager
                .layout()
                .source(
                    pager.document(),
                    &pager.layout().entry_at(pager.offset()).unwrap()
                )
                .unwrap()
                .new_line_number,
            Some(30)
        );
        assert!(screen(&mut pager, width, height).contains("needle"));
    }

    let mut refreshed = files();
    refreshed[0].full[29].text = "replacement match".into();
    pager.replace(document(refreshed));
    press(&mut pager, 'n');
    assert!(pager.status.starts_with("No matches"));
    pager.set_search("replacement".into());
    press(&mut pager, 'n');
    assert!(pager.status.starts_with("Match 1/1"));
    assert!(screen(&mut pager, 120, 30).contains("replacement match"));
    pager.set_search(String::new());
    assert_eq!(pager.search().match_count(), 0);
}

#[test]
fn help_lists_the_diff_keys_and_remains_accessible_on_short_screens() {
    let mut pager = pager();
    pager.prepare_frame(40, 8);
    pager.replace(document(files()));
    press(&mut pager, '?');
    let help = screen(&mut pager, 40, 8);
    assert!(help.contains(" HELP "), "{help}");
    assert!(pager.help().contains("Previous file"));
    for retired in ["files list", "commits list", "reviewed", "uncommitted"] {
        assert!(
            !pager.help().contains(retired),
            "{retired} is still in help"
        );
    }
    for _ in 0..100 {
        press(&mut pager, ' ');
    }
    assert!(screen(&mut pager, 40, 8).contains("Press ? or q to return"));
    press(&mut pager, 'q');
    assert!(matches!(pager.mode, Mode::Pager));
}

#[test]
fn scrolling_is_not_limited_to_u16_rows() {
    let mut files = files();
    files[0].compact = (1..=70_000)
        .map(|number| row(number, &format!("line {number}")))
        .collect();
    let mut pager = pager();
    pager.prepare_frame(40, 12);
    pager.replace(document(files));
    press(&mut pager, 'G');
    assert!(screen(&mut pager, 40, 12).contains("line 70000"));
}

#[test]
fn one_file_header_shows_status_letters_and_changes_at_desktop_and_phone_widths_without_relying_on_color()
-> anyhow::Result<()> {
    let cases = [
        ("m.rs", ViewerFileStatus::Modified, 'M'),
        ("r.rs", ViewerFileStatus::Renamed, 'R'),
        ("a.rs", ViewerFileStatus::Added, 'A'),
        ("d.rs", ViewerFileStatus::Deleted, 'D'),
    ];
    let files = cases
        .iter()
        .map(|&(path, status, _)| {
            let mut file = changed_file(path, 3, 1);
            file.status = status;
            file
        })
        .collect::<Vec<_>>();
    for colors in [true, false] {
        for (path, status, code) in cases {
            let mut pager = pager().with_file(path.into());
            pager.theme = ThemeStyles::new(ViewerTheme::Dark, colors);
            pager.replace(document(files.clone()));
            for width in [24, 32, 45, 120] {
                let buffer = screen_buffer(&mut pager, width, 24);
                let header = (0..width)
                    .map(|column| buffer[(column, 0)].symbol())
                    .collect::<String>();
                let expected = format!("{code} {path} +3 −1");
                anyhow::ensure!(
                    header.contains(&expected),
                    "missing {expected} at width {width}: {header}"
                );
                let start = header.find(&expected).unwrap_or_default();
                let column = u16::try_from(header[..start].chars().count())?;
                let style = match status {
                    ViewerFileStatus::Modified => pager.theme.muted,
                    ViewerFileStatus::Renamed => pager.theme.accent,
                    ViewerFileStatus::Added => pager.theme.added_ink,
                    ViewerFileStatus::Deleted => pager.theme.removed_ink,
                };
                assert_eq!(buffer[(column, 0)].fg, style.fg.unwrap_or_default());
            }
        }
    }
    Ok(())
}

#[test]
fn mouse_targets_follow_the_toolbar_after_resize() {
    use gtl_models::tui_keybindings::TuiKeybindingAction;
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

    use super::screen::Target;

    let click = |pager: &mut Pager, column, row| {
        input::mouse(
            pager,
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            },
        )
    };
    let mut pager = pager();
    pager.replace(document(files()));
    for (width, height) in [(120, 30), (40, 12), (24, 12)] {
        screen(&mut pager, width, height);
        let targets = pager.targets().to_vec();
        for (area, _) in &targets {
            assert!(area.right() <= width && area.bottom() <= height);
            assert!(
                targets
                    .iter()
                    .all(|(other, _)| area == other || area.intersection(*other).is_empty())
            );
        }
        let half = |action| {
            targets
                .iter()
                .find(|(_, target)| {
                    matches!(target, Target::Control(control) if control.action == action)
                })
                .map(|(area, _)| *area)
                .unwrap()
        };
        let next = half(TuiKeybindingAction::NextFile);
        let previous = half(TuiKeybindingAction::PreviousFile);
        assert_eq!(previous.right(), next.x, "{width}×{height}");
        let _ = click(&mut pager, next.x, next.y);
        assert_eq!(pager.current_file(), Some(FileIndex::new(1)));
        let _ = click(&mut pager, previous.x, previous.y);
        assert_eq!(pager.offset(), 0);
        let find = half(TuiKeybindingAction::Search);
        let _ = click(&mut pager, find.x, find.y);
        assert!(matches!(pager.mode, Mode::Search(_)));
        pager.mode = Mode::Pager;
    }
    screen(&mut pager, 120, 30);
    let content = pager.screen().content;
    let _ = input::mouse(
        &mut pager,
        MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: content.x,
            row: content.y,
            modifiers: KeyModifiers::NONE,
        },
    );
    assert_eq!(pager.offset(), 2);
}

#[test]
fn theme_syntax_colors_survive_wrapping_and_horizontal_clipping() {
    use gtl_wire::viewer::{ViewerCodeSpan, ViewerSyntaxClass};
    use ratatui::style::Color;

    let classes = [
        ("k", ViewerSyntaxClass::Keyword),
        ("s", ViewerSyntaxClass::String),
        ("t", ViewerSyntaxClass::Type),
        ("c", ViewerSyntaxClass::Comment),
        ("v", ViewerSyntaxClass::Variable),
    ];
    let mut files = files();
    files.truncate(1);
    files[0].path = "x.rs".into();
    let mut source = row(
        1,
        &classes
            .iter()
            .map(|(glyph, _)| glyph.repeat(8))
            .collect::<String>(),
    );
    source.kind = RowKind::Added;
    source.syntax = classes
        .iter()
        .enumerate()
        .map(|(index, (_, class))| ViewerCodeSpan {
            byte_start: index * 8,
            byte_end: (index + 1) * 8,
            syntax_class: Some(*class),
            changed: false,
        })
        .collect();
    files[0].compact = vec![source];

    let cases = [
        (ViewerTheme::Dark, true),
        (ViewerTheme::Mirage, true),
        (ViewerTheme::Glacier, true),
        (ViewerTheme::Graphite, true),
        (ViewerTheme::Carbon, true),
        (ViewerTheme::Mirage, false),
    ]
    .into_iter()
    .flat_map(|(theme, colors)| {
        [(120, true, 0), (24, true, 0), (24, false, 3)]
            .map(move |(width, wrap, pans)| (theme, colors, width, wrap, pans))
    });
    for (theme, colors, width, wrap, pans) in cases {
        let mut pager = Pager::new(
            ThemeStyles::new(theme, colors),
            ComparisonSource::Repository,
            TuiKeybindings::default(),
        );
        if !wrap {
            pager.toggle_wrap();
        }
        for _ in 0..pans {
            pager.pan(Direction::Forward);
        }
        pager.replace(document(files.clone()));
        pager.scroll(Direction::Forward, 1);
        let buffer = screen_buffer(&mut pager, width, 16);
        let buffer = &buffer;
        let mut rendered = 0;
        let content = pager.screen().content;
        for cell in (content.y..content.bottom())
            .flat_map(|row| (content.x..content.right()).map(move |column| &buffer[(column, row)]))
        {
            if let Some((_, class)) = classes.iter().find(|(glyph, _)| cell.symbol() == *glyph) {
                assert_eq!(
                    cell.fg,
                    pager.theme.syntax(*class).fg.unwrap_or(Color::Reset)
                );
                assert_eq!(
                    cell.bg,
                    pager.theme.row(RowKind::Added).bg.unwrap_or(Color::Reset)
                );
                rendered += 1;
            }
            if !colors {
                assert_eq!(cell.fg, Color::Reset);
                assert_eq!(cell.bg, Color::Reset);
            }
        }
        assert!(rendered > 0, "{theme:?} at width {width}");
    }
}

#[test]
fn dragging_the_scrollbar_reaches_the_last_file() {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

    use super::screen::Target;

    let mut files = files();
    for index in 0..30 {
        let mut file = files[1].clone();
        file.path = format!("src/extra{index}.rs");
        files.push(file);
    }
    let mut pager = pager();
    pager.replace(document(files));
    screen(&mut pager, 120, 14);
    let area = pager
        .targets()
        .iter()
        .find(|(_, candidate)| *candidate == Target::Scrollbar)
        .unwrap()
        .0;
    let _ = input::mouse(
        &mut pager,
        MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: area.x,
            row: area.bottom() - 1,
            modifiers: KeyModifiers::NONE,
        },
    );
    assert!(screen(&mut pager, 120, 14).contains("extra29.rs"));
}

fn phone_review_file() -> File {
    let source = [
        (
            RowKind::Context,
            "use ratatui::widgets::{List, ListItem, Paragraph};",
        ),
        (
            RowKind::Removed,
            "fn render(items: &[String]) -> List<'static> {",
        ),
        (
            RowKind::Added,
            "fn render_items(entries: &[String]) -> List<'static> {",
        ),
        (
            RowKind::Added,
            "    let rows = entries.iter().map(|entry| ListItem::new(entry.clone()));",
        ),
        (
            RowKind::Context,
            "    List::new(rows).highlight_symbol(\"> \").block(Block::bordered())",
        ),
    ];
    File {
        path: "src/view.rs".into(),
        status: ViewerFileStatus::Modified,
        added: 2,
        removed: 1,
        compact: source
            .iter()
            .zip(98..)
            .map(|(&(kind, text), number)| Row {
                kind,
                text: text.into(),
                old_line_number: (kind != RowKind::Added).then_some(number),
                new_line_number: (kind != RowKind::Removed).then_some(number),
                syntax: Vec::new(),
            })
            .collect(),
        full: Vec::new(),
    }
}

#[test]
fn phone_width_shows_a_compact_gutter_and_wraps_code_between_words() {
    use ratatui::style::Color;

    let tinted = [
        "src/view.rs  +2 -1",
        " 98 use ratatui::widgets::{List, ListItem,",
        "  ↪ Paragraph};",
        " 99 fn render(items: &[String]) ->",
        "  ↪ List<'static> {",
        "100 fn render_items(entries: &[String]) ->",
        "  ↪ List<'static> {",
        "101     let rows = entries.iter().map(|",
        "  ↪ entry| ListItem::new(entry.clone()));",
        "102     List::new(rows).highlight_symbol(\">",
        "  ↪  \").block(Block::bordered())",
    ];
    let marked = [
        "src/view.rs  +2 -1",
        " 98   use ratatui::widgets::{List,",
        "  ↪   ListItem, Paragraph};",
        " 99 − fn render(items: &[String]) ->",
        "  ↪ − List<'static> {",
        "100 + fn render_items(entries: &[String])",
        "  ↪ + -> List<'static> {",
        "101 +     let rows = entries.iter().map(|",
        "  ↪ + entry| ListItem::new(entry.clone()));",
        "102       List::new(rows).highlight_symbol",
        "  ↪   (\"> \").block(Block::bordered())",
    ];
    for (colors, expected) in [(true, &tinted[..]), (false, &marked[..])] {
        let mut pager = Pager::new(
            ThemeStyles::new(ViewerTheme::Dark, colors),
            ComparisonSource::Repository,
            TuiKeybindings::default(),
        );
        pager.replace(document(vec![phone_review_file()]));
        let buffer = screen_buffer(&mut pager, 45, 30);
        let content = pager.screen().content;
        let rows = (content.y..content.bottom())
            .map(|row| {
                (content.x..content.right())
                    .map(|column| buffer[(column, row)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect::<Vec<_>>();
        let (shown, blank) = rows.split_at(expected.len());
        assert_eq!(shown, expected);
        assert!(blank.iter().all(String::is_empty));
        if colors {
            let added = content.y + 5;
            assert_eq!(
                buffer[(content.x, added)].bg,
                pager
                    .theme
                    .gutter(RowKind::Added)
                    .bg
                    .unwrap_or(Color::Reset)
            );
            assert_eq!(
                buffer[(content.x + 4, added)].bg,
                pager.theme.row(RowKind::Added).bg.unwrap_or(Color::Reset)
            );
        }
    }
}

#[test]
fn a_multiline_failure_wraps_into_the_status_area_at_phone_width() {
    let mut pager = pager();
    pager.replace(document(files()));
    pager.prepare_frame(45, 30);
    let page_rows = pager.page_rows();
    pager.load_failed(
        "User settings at /config/example/config.toml are invalid. Repair the settings file or back it up and reset it.\n  `tui_keybindings.move_left` is invalid: `ctrl+i`: terminals report `ctrl+i` as `Tab`".into(),
    );
    let buffer = screen_buffer(&mut pager, 45, 30);
    let status = pager.screen().page.status;
    let rows = (status.y..status.bottom())
        .map(|row| {
            (status.x..status.right())
                .map(|column| buffer[(column, row)].symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            " User settings at /config/example/config.toml",
            " are invalid. Repair the settings file or",
            " back it up and reset it.",
            "   `tui_keybindings.move_left` is invalid:",
            " `ctrl+i`: terminals report `ctrl+i` as `Tab`",
        ]
    );
    assert_eq!(pager.page_rows(), page_rows - 4);

    let buffer = screen_buffer(&mut pager, 45, 12);
    let status = pager.screen().page.status;
    assert_eq!(status.height, 3);
    let last = (status.x..status.right())
        .map(|column| buffer[(column, status.bottom() - 1)].symbol())
        .collect::<String>();
    assert!(last.trim_end().ends_with('…'), "{last}");

    pager.status.clear();
    let _ = screen_buffer(&mut pager, 45, 30);
    assert_eq!(pager.screen().page.status.height, 1);
    assert_eq!(pager.page_rows(), page_rows);
}

fn changed_file(path: &str, added: u64, removed: u64) -> File {
    File {
        status: ViewerFileStatus::Modified,
        path: path.into(),
        added,
        removed,
        compact: vec![row(1, &format!("{path} source"))],
        full: Vec::new(),
    }
}

fn sort_fixture() -> Vec<File> {
    vec![
        changed_file("a.rs", 1, 0),
        changed_file("b.rs", 5, 5),
        changed_file("c.rs", 5, 5),
        changed_file("d.rs", 0, 20),
    ]
}

fn file_paths(pager: &Pager) -> Vec<String> {
    pager
        .document()
        .files()
        .map(|(_, file)| file.path.clone())
        .collect()
}

fn sorted_by_changes(pager: &mut Pager) {
    use gtl_models::settings::{DiffFilesSort, TuiPreferences};

    pager.set_preferences(TuiPreferences {
        files_sort: DiffFilesSort::Changes,
        ..pager.preferences()
    });
}

#[test]
fn the_files_sort_preference_orders_files_like_the_viewer_and_keeps_the_reading_position() {
    let mut pager = pager();
    pager.replace(document(sort_fixture()));
    screen(&mut pager, 120, 30);
    for _ in 0..2 {
        press(&mut pager, '}');
    }
    sorted_by_changes(&mut pager);
    assert_eq!(file_paths(&pager), ["d.rs", "b.rs", "c.rs", "a.rs"]);
    assert_eq!(
        pager
            .current_file()
            .map(|file| pager.document().file(file).path.clone()),
        Some("c.rs".to_owned())
    );
    assert!(!screen(&mut pager, 120, 30).contains(" s "));

    pager.replace(document(sort_fixture()));
    assert_eq!(file_paths(&pager), ["d.rs", "b.rs", "c.rs", "a.rs"]);
}

#[test]
fn search_follows_file_reordering_and_empty_refreshes() {
    let mut pager = pager();
    pager.prepare_frame(45, 30);
    pager.replace(document(sort_fixture()));
    pager.set_search("a.rs source".into());
    pager.find_first();
    sorted_by_changes(&mut pager);
    pager.scroll_to_start();
    pager.find_first();
    assert_eq!(pager.search().match_count(), 1);
    assert_eq!(
        pager.document().file(pager.current_file().unwrap()).path,
        "a.rs"
    );

    pager.replace(document(Vec::new()));
    pager.find_first();
    assert_eq!(pager.search().match_count(), 0);
    assert!(pager.status.starts_with("No matches"));

    pager.replace(document(sort_fixture()));
    pager.prepare_frame(120, 30);
    pager.find_first();
    assert_eq!(pager.search().match_count(), 1);
    assert!(screen(&mut pager, 120, 30).contains("a.rs source"));
}

#[test]
fn saved_preferences_restore_the_display_and_toggles_update_them() {
    use gtl_models::settings::{DiffFilesSort, TuiPreferences};

    let saved = TuiPreferences {
        wrap_lines: false,
        full_context: true,
        files_sort: DiffFilesSort::Changes,
    };
    let mut pager = pager().with_preferences(saved);
    pager.replace(document(sort_fixture()));
    assert_eq!(pager.preferences(), saved);
    assert!(!pager.wrap() && pager.full());
    assert_eq!(file_paths(&pager), ["d.rs", "b.rs", "c.rs", "a.rs"]);

    for key in "wcs".chars() {
        press(&mut pager, key);
    }
    assert_eq!(
        pager.preferences(),
        TuiPreferences {
            files_sort: DiffFilesSort::Changes,
            ..TuiPreferences::default()
        }
    );
}
