//! The session list: search, selection, catalog refreshes, navigation keys, and killing sessions.

use mimux_client::desktop_bus::DesktopRequestError;

use super::*;

#[test]
fn search_cursor_stays_in_the_field_with_wide_and_combining_text() {
    for width in [38, 45, 100] {
        for query in [
            "界".repeat(64),
            "🦀".repeat(64),
            "e\u{301}".repeat(32),
            "a".repeat(64),
        ] {
            let mut picker = picker();
            type_text(&mut picker, &query);
            let mut terminal = Terminal::new(TestBackend::new(width, 18)).unwrap();
            terminal.draw(|frame| picker.render(frame)).unwrap();
            let cursor = terminal.get_cursor_position().unwrap();
            let search = picker
                .targets
                .iter()
                .find_map(|(area, target)| matches!(target, Target::Search).then_some(*area))
                .unwrap();
            assert!(
                search.contains(cursor),
                "{width} columns: {query:?}, cursor {cursor:?}, field {search:?}"
            );
            assert_eq!(terminal.backend().buffer()[cursor].symbol(), " ");
        }
    }
}

#[test]
fn typing_searches_even_with_keys_bound_to_commands() {
    let mut picker = picker();
    type_text(&mut picker, "gtl-1");
    assert_eq!(selected_session(&picker), Some("gtl-1"));

    press(&mut picker, KeyCode::Backspace, KeyModifiers::NONE);
    press(&mut picker, KeyCode::Backspace, KeyModifiers::NONE);
    type_text(&mut picker, "q");
    assert_eq!(picker.query, "gtlq");
    assert_eq!(selected_session(&picker), None);
    assert_eq!(
        press(&mut picker, KeyCode::Enter, KeyModifiers::NONE),
        Some(PickerCommand::Activate)
    );
}

#[test]
fn unchanged_desktop_snapshots_do_not_request_another_frame() {
    let mut picker = picker();
    assert!(!picker.update(state()));

    let mut changed = state();
    changed.message = "Reconnecting".to_owned();
    changed.connected = false;
    assert!(picker.update(changed.clone()));
    assert!(!picker.update(changed));

    assert!(picker.disconnect());
    assert!(!picker.disconnect());
    assert!(picker.update(state()));
}

#[test]
fn catalog_refresh_updates_filtered_choices_and_clamps_the_selected_row() {
    let mut picker = picker();
    type_text(&mut picker, "gtl");
    picker.select_row(2);
    assert_eq!(selected_session(&picker), Some("gtl-2"));

    let mut changed = state();
    changed
        .catalog
        .sessions
        .retain(|entry| entry.session != "gtl-2");
    picker.update(changed);
    assert_eq!(selected_session(&picker), Some("gtl-1"));

    let mut changed = state();
    changed.catalog.sessions = vec![entry("notes", "Gateway gtl", false)];
    picker.update(changed);
    assert_eq!(selected_session(&picker), Some("notes"));

    picker.disconnect();
    assert_eq!(selected_session(&picker), None);
    picker.update(state());
    assert_eq!(selected_session(&picker), Some("gtl"));
    assert_eq!(picker.query, "gtl");
}

#[tokio::test]
async fn arrows_climb_to_the_section_tabs_and_typing_returns_to_the_search() {
    let mut picker = picker();
    for command in [PickerCommand::Down, PickerCommand::Up, PickerCommand::Up] {
        picker.apply_command(command).unwrap();
    }
    assert_eq!(picker.screen(), Screen::Tabs);

    let right = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
    picker.apply_command(right).unwrap();
    assert_eq!(picker.section, Section::Profiles);
    let down = press(&mut picker, KeyCode::Down, KeyModifiers::NONE).unwrap();
    picker.apply_command(down).unwrap();
    assert_eq!(picker.screen(), Screen::Profiles);

    picker.section = Section::Sessions;
    picker.focus = Focus::Tabs;
    type_text(&mut picker, "m");
    assert_eq!(picker.screen(), Screen::Sessions);
    assert_eq!(picker.query, "m");
}

#[test]
fn escape_closes_the_confirmation_then_clears_the_search_then_quits() {
    let mut picker = picker();
    type_text(&mut picker, "gtl");
    picker.kill_pending = Some(entry("gtl", "Gateway", true));
    assert_eq!(
        press(&mut picker, KeyCode::Esc, KeyModifiers::NONE),
        Some(PickerCommand::Cancel)
    );

    assert!(picker.dismiss());
    assert_eq!(picker.query, "gtl");
    assert!(picker.dismiss());
    assert_eq!(picker.query, "");
    assert!(!picker.dismiss());
}

#[tokio::test]
async fn killing_requires_a_running_session_and_confirmation() {
    let mut picker = picker();
    type_text(&mut picker, "mux-1");
    let kill = press(&mut picker, KeyCode::Char('k'), KeyModifiers::CONTROL).unwrap();
    picker.apply_command(kill).unwrap();
    assert_eq!(picker.kill_pending, None);
    assert!(matches!(picker.notice, Some(Notice::Hint(_))));

    picker.set_query("gtl-1".to_owned());
    picker.apply_command(kill).unwrap();
    assert_eq!(
        picker
            .kill_pending
            .as_ref()
            .map(|entry| entry.session.as_str()),
        Some("gtl-1")
    );
    assert_eq!(picker.screen(), Screen::ConfirmKill);
    assert_eq!(
        press(&mut picker, KeyCode::Char('q'), KeyModifiers::NONE),
        None
    );
    assert_eq!(
        press(&mut picker, KeyCode::Enter, KeyModifiers::NONE),
        Some(PickerCommand::Confirm)
    );

    let mut terminal = Terminal::new(TestBackend::new(84, 24)).unwrap();
    terminal.draw(|frame| picker.render(frame)).unwrap();
    let commands: Vec<Target> = picker.targets.iter().map(|(_, target)| *target).collect();
    assert_eq!(
        commands,
        [
            Target::Command(PickerCommand::Cancel),
            Target::Command(PickerCommand::Confirm)
        ]
    );
}

#[test]
fn the_selected_session_stays_selected_when_rows_above_it_change() {
    let mut picker = picker();
    type_text(&mut picker, "gtl");
    picker.select_row(1);
    assert_eq!(selected_session(&picker), Some("gtl-1"));

    let mut changed = state();
    changed
        .catalog
        .sessions
        .retain(|entry| entry.session != "gtl");
    picker.update(changed);
    assert_eq!(selected_session(&picker), Some("gtl-1"));
}

#[test]
fn a_refresh_failure_clears_once_the_desktop_answers_again() {
    let mut picker = picker();
    assert!(picker.finish_refresh(Err(DesktopRequestError::TimedOut)));
    assert!(matches!(picker.notice, Some(Notice::Failure(_))));

    let mut changed = state();
    changed.message = "Reconnecting".to_owned();
    assert!(picker.finish_refresh(Ok(changed)));
    assert!(picker.notice.is_none());
}
