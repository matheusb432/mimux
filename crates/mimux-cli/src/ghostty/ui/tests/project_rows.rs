//! Each project's rows: host offers, remote rows and their reachability, and projects outside the
//! profile.

use super::*;

#[test]
fn each_project_shows_one_host_offer_that_arrows_move_between_hosts() {
    let mut picker = picker();
    let mut state = state();
    let offer = |host: &str, session: &str| SessionEntry {
        host: Some(host.to_owned()),
        host_offer: true,
        ..entry(session, "Mux", false)
    };
    state
        .catalog
        .sessions
        .splice(3..3, [offer("notebook", "mux-3"), offer("rig", "mux")]);
    state.offline_hosts.push(OfflineHost {
        host: "rig".to_owned(),
        reason: "cannot reach rig".to_owned(),
    });
    picker.update(state);
    assert_eq!(picker.session_matches().len(), 7);
    picker.select_row(3);
    let text = row_text(&mut picker, 3);
    assert!(text.contains("+ ◀ notebook ▶ mux-3"), "{text}");
    assert!(text.contains("↵ start"), "{text}");

    let right = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
    picker.apply_command(right).unwrap();
    assert_eq!(picker.selected_row(), 3);
    let text = row_text(&mut picker, 3);
    assert!(text.contains("+ ◀ rig ▶ mux"), "{text}");
    assert!(text.contains("◌ offline"), "{text}");
    picker.apply_command(PickerCommand::Activate).unwrap();
    assert!(
        picker.notice
            == Some(Notice::Failure(
                "rig is unreachable: cannot reach rig".to_owned()
            ))
    );

    picker.set_query("rig".to_owned());
    assert_eq!(picker.session_matches().len(), 1);
    assert!(row_text(&mut picker, 0).contains("+ rig: mux"));
    picker.set_query(String::new());
    let left = press(&mut picker, KeyCode::Left, KeyModifiers::NONE).unwrap();
    picker.select_row(3);
    picker.apply_command(left).unwrap();
    assert!(row_text(&mut picker, 3).contains("notebook ▶ mux-3"));
}

#[test]
fn remote_rows_carry_their_host_and_reflect_its_reachability() {
    let mut picker = picker();
    let mut state = state();
    state.catalog.sessions.extend([
        SessionEntry {
            host: Some("notebook".to_owned()),
            ..entry("mux-4", "Mux", true)
        },
        SessionEntry {
            host: Some("notebook".to_owned()),
            ..entry("gtl", "Gateway", true)
        },
        SessionEntry {
            host: Some("notebook".to_owned()),
            ..entry("mux-5", "Mux", false)
        },
    ]);
    state.remote_tabs.push(RemoteSessionEntry {
        host: "notebook".to_owned(),
        session: "gtl".to_owned(),
    });
    picker.update(state.clone());
    picker.set_query("notebook".to_owned());
    assert_eq!(picker.session_matches().len(), 3);
    let text = row_text(&mut picker, 0);
    assert!(text.contains("notebook: gtl"), "{text}");
    assert!(text.contains("↵ switch"), "{text}");
    let text = row_text(&mut picker, 1);
    assert!(text.contains("notebook: mux-4"), "{text}");
    assert!(text.contains("▸ running"), "{text}");
    picker.set_query("mux-5".to_owned());
    assert!(row_text(&mut picker, 0).contains("↵ start"));

    state.offline_hosts.push(OfflineHost {
        host: "notebook".to_owned(),
        reason: "cannot reach notebook".to_owned(),
    });
    picker.update(state);
    assert!(row_text(&mut picker, 0).contains("↵ attach"));
    picker.set_query("notebook".to_owned());
    assert!(row_text(&mut picker, 1).contains("◌ offline"));
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| picker.render(frame)).unwrap();
    let screen: String = terminal
        .backend()
        .buffer()
        .content()
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect();
    assert!(
        screen.contains("notebook is unreachable: cannot reach notebook"),
        "{screen}"
    );

    let kill = press(&mut picker, KeyCode::Char('k'), KeyModifiers::CONTROL).unwrap();
    picker.apply_command(kill).unwrap();
    assert_eq!(
        picker
            .kill_pending
            .as_ref()
            .and_then(|entry| entry.host.as_deref()),
        Some("notebook")
    );
}

#[test]
fn outside_projects_are_searchable_dimmed_and_offer_to_add_and_open() {
    let mut picker = picker();
    let mut state = state();
    state.catalog.sessions[3].in_profile = false;
    picker.update(state);
    picker.set_query("gtl".to_owned());
    assert!(!picker.selected_session().unwrap().in_profile);
    let mut terminal = Terminal::new(TestBackend::new(100, 24)).unwrap();
    terminal.draw(|frame| picker.render(frame)).unwrap();
    let area = picker
        .targets
        .iter()
        .find_map(|(area, target)| (*target == Target::Row(0)).then_some(*area))
        .unwrap();
    let buffer = terminal.backend().buffer();
    assert!(area.positions().any(|position| {
        buffer[position].symbol() == "g"
            && buffer[position]
                .modifier
                .contains(ratatui::style::Modifier::DIM)
    }));
    let text: String = area
        .positions()
        .map(|position| buffer[position].symbol())
        .collect();
    assert!(text.contains("add & open"), "{text}");
}
