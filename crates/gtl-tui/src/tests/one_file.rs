use ratatui::{
    buffer::Buffer,
    crossterm::event::{MouseButton, MouseEvent, MouseEventKind},
};

use super::*;
use crate::{pager::ShownFile, screen::Target};

/// Three files whose rows name their file, each with one hunk and one `needle`.
fn three_files() -> Vec<File> {
    ["src/alpha.rs", "src/beta.rs", "src/gamma.rs"]
        .into_iter()
        .zip([3, 40, 5])
        .map(|(path, rows)| {
            let name = path.trim_start_matches("src/").trim_end_matches(".rs");
            let mut compact = vec![Row {
                kind: RowKind::Hunk,
                text: format!("@@ {name} @@"),
                old_line_number: None,
                new_line_number: None,
                syntax: Vec::new(),
            }];
            compact.extend((1..=rows).map(|number| {
                row(
                    number,
                    &if number == 2 {
                        format!("{name} needle")
                    } else {
                        format!("{name} line {number}")
                    },
                )
            }));
            File {
                path: path.into(),
                status: ViewerFileStatus::Modified,
                added: u64::from(rows),
                removed: 1,
                compact,
                full: Vec::new(),
            }
        })
        .collect()
}

fn showing(path: &str) -> Pager {
    let mut pager = pager().with_file(path.into());
    pager.replace(document(three_files()));
    pager.prepare_frame(45, 12);
    pager
}

fn shown_path(pager: &Pager) -> Option<String> {
    pager
        .shown_file()
        .map(|ShownFile { file, .. }| pager.document().file(file).path.clone())
}

fn content_text(pager: &mut Pager, width: u16, height: u16) -> String {
    let buffer: Buffer = screen_buffer(pager, width, height);
    let content = pager.screen().content;
    (content.y..content.bottom())
        .map(|row| {
            (content.x..content.right())
                .map(|column| buffer[(column, row)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn one_file_mode_lays_out_and_clamps_every_motion_to_its_file() {
    let mut pager = showing("src/beta.rs");
    assert_eq!(pager.layout().len(), 1 + 1 + 40);
    let top = content_text(&mut pager, 45, 12);
    assert!(top.contains("src/beta.rs  +40 -1"), "{top}");
    assert!(!top.contains("alpha"), "{top}");

    press(&mut pager, 'G');
    let end = content_text(&mut pager, 45, 12);
    assert!(end.contains("beta line 40"), "{end}");
    assert!(!end.contains("gamma"), "{end}");
    let bottom = pager.offset();
    for _ in 0..3 {
        press(&mut pager, ' ');
        press(&mut pager, 'j');
    }
    let _ = input::handle(
        &mut pager,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
    );
    assert_eq!(pager.offset(), pager.layout().screen_rows() - 1);
    let past = content_text(&mut pager, 45, 12);
    assert!(past.starts_with("40 beta line 40"), "{past}");
    assert!(!past.contains("gamma"), "{past}");

    press(&mut pager, 'g');
    assert_eq!(pager.offset(), 0);
    for _ in 0..3 {
        press(&mut pager, 'b');
        press(&mut pager, 'k');
    }
    assert_eq!(pager.offset(), 0);
    assert!(!content_text(&mut pager, 45, 12).contains("alpha"));

    let scrollbar = pager
        .targets()
        .iter()
        .find(|(_, target)| *target == Target::Scrollbar)
        .map(|(area, _)| *area)
        .unwrap();
    let _ = input::mouse(
        &mut pager,
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: scrollbar.x,
            row: scrollbar.bottom() - 1,
            modifiers: KeyModifiers::NONE,
        },
    );
    assert_eq!(pager.offset(), bottom);
    let summary = screen(&mut pager, 45, 12);
    assert!(
        summary.contains(" file 2/3 +40 −1 · hunks · 100%"),
        "{summary}"
    );
}

#[test]
fn one_file_mode_bounds_hunks_search_and_copy_to_its_file() {
    let mut pager = showing("src/beta.rs");
    press(&mut pager, 'G');
    press(&mut pager, '(');
    assert_eq!(pager.offset(), 1, "the file's own hunk");
    press(&mut pager, '(');
    assert_eq!(pager.offset(), 1, "no hunk before the file's");
    press(&mut pager, ')');
    assert_eq!(pager.offset(), 1, "no hunk after the file's");

    pager.set_search("needle".into());
    pager.find_first();
    assert_eq!(pager.status, "Match 1/1: needle");
    press(&mut pager, 'n');
    assert_eq!(pager.status, "Match 1/1: needle");
    assert!(content_text(&mut pager, 45, 12).contains("beta needle"));

    pager.scroll_to_start();
    let content = pager.screen().content;
    let drag = |pager: &mut Pager, kind, row| {
        input::mouse(
            pager,
            MouseEvent {
                kind,
                column: content.x,
                row,
                modifiers: KeyModifiers::NONE,
            },
        )
    };
    let _ = drag(
        &mut pager,
        MouseEventKind::Down(MouseButton::Left),
        content.y,
    );
    for _ in 0..80 {
        let _ = drag(
            &mut pager,
            MouseEventKind::Drag(MouseButton::Left),
            content.bottom(),
        );
    }
    let _ = drag(
        &mut pager,
        MouseEventKind::Up(MouseButton::Left),
        content.bottom() - 1,
    );
    let copied = pager.selection.unwrap().text(&pager).unwrap();
    assert!(copied.starts_with("src/beta.rs"), "{copied}");
    assert!(copied.contains("beta line 39"), "{copied}");
    assert!(
        !copied.contains("alpha") && !copied.contains("gamma"),
        "{copied}"
    );
}

#[test]
fn braces_step_to_neighbouring_files_and_stay_in_one_file_mode() {
    let mut pager = showing("src/alpha.rs");
    press(&mut pager, 'j');
    press(&mut pager, '}');
    assert_eq!(shown_path(&pager).as_deref(), Some("src/beta.rs"));
    assert_eq!(pager.offset(), 0, "a stepped-to file opens at its start");
    assert_eq!(pager.layout().len(), 42);
    press(&mut pager, '}');
    assert_eq!(shown_path(&pager).as_deref(), Some("src/gamma.rs"));
    press(&mut pager, '}');
    assert_eq!(shown_path(&pager).as_deref(), Some("src/gamma.rs"));
    assert_eq!(pager.status, "This is the last file");
    press(&mut pager, '{');
    press(&mut pager, '{');
    assert_eq!(shown_path(&pager).as_deref(), Some("src/alpha.rs"));
    press(&mut pager, '{');
    assert_eq!(pager.status, "This is the first file");

    pager.set_search("needle".into());
    pager.find_first();
    press(&mut pager, '}');
    pager.find_first();
    assert_eq!(pager.status, "Match 1/1: needle");
    assert!(content_text(&mut pager, 45, 12).contains("beta needle"));
}

#[test]
fn braces_in_the_continuous_diff_jump_between_files() {
    let mut pager = pager();
    pager.replace(document(three_files()));
    pager.prepare_frame(45, 12);
    assert!(pager.shown_file().is_none());
    press(&mut pager, '}');
    assert_eq!(pager.current_file(), Some(FileIndex::new(1)));
    press(&mut pager, '}');
    assert_eq!(pager.current_file(), Some(FileIndex::new(2)));
    press(&mut pager, '{');
    assert_eq!(pager.current_file(), Some(FileIndex::new(1)));
    assert!(pager.shown_file().is_none());
}

#[test]
fn a_file_the_diff_does_not_list_falls_back_to_every_file() {
    let mut pager = pager().with_file("src/removed.rs".into());
    assert_eq!(
        pager.row_anchor().map(|anchor| anchor.path),
        Some("src/removed.rs".to_owned()),
        "the first read opens at the file"
    );
    pager.replace(document(three_files()));
    assert!(pager.shown_file().is_none());
    assert_eq!(
        pager.status,
        "src/removed.rs has no changes here; showing every file"
    );
    assert_eq!(pager.layout().len(), 3 + 4 + 41 + 6);
}

#[test]
fn one_file_mode_names_the_file_and_its_place_at_desktop_and_phone_widths() {
    let mut pager = showing("src/beta.rs");
    let desktop = screen(&mut pager, 120, 30);
    assert!(
        desktop.contains(" gtl  DIFF  M src/beta.rs +40 −1"),
        "{desktop}"
    );
    assert!(
        desktop.contains("File 2/3 · Repository · HEAD"),
        "{desktop}"
    );
    assert!(desktop.contains(" { } File "), "{desktop}");
    assert!(desktop.contains(" / Find "), "{desktop}");
    for retired in ["FILES", "COMMITS", " Wrap ", " Refresh ", " Help "] {
        assert!(!desktop.contains(retired), "{retired} is still shown");
    }

    let phone = screen(&mut pager, 45, 30);
    assert!(
        phone.contains(" gtl  DIFF  M src/beta.rs +40 −1"),
        "{phone}"
    );
    assert!(phone.contains(" ‹ File › "), "{phone}");
    assert!(phone.contains(" file 2/3 +40 −1"), "{phone}");

    let mut every = super::pager();
    every.replace(document(three_files()));
    let continuous = screen(&mut every, 45, 30);
    assert!(
        continuous.contains(" gtl  DIFF  Repository · HEAD"),
        "{continuous}"
    );
    assert!(continuous.contains(" 3 files +48 −3"), "{continuous}");
}
