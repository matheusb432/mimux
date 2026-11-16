//! The palette's profile requests and the sessions its pickers list.

use mimux_models::ProfileId;

use super::*;

#[test]
fn the_palette_asks_the_desktop_for_a_listed_profile_by_its_id() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    std::iter::from_fn(|| window.events.try_recv().ok()).for_each(drop);
    let profile = ProfileId::try_new(2).unwrap();

    window
        .shell
        .apply_palette_effect(Some(PaletteEffect::SelectProfile(profile)));

    assert_eq!(
        window.events.try_recv().ok(),
        Some(ShellEvent::SelectProfile(RequestedProfile::Id(profile)))
    );
}

#[test]
fn the_new_tab_picker_lists_sessions_without_a_tab_and_the_picker_lists_every_session() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    window.update(&[], &["alpha"], &["alpha"]);
    let startup_picker = window.shell.tabs().picker().unwrap();
    window.render(|reply| RenderRequest::CloseTab(startup_picker.get(), reply));
    assert!(!window.shell.palette_shown());
    let row = |name: &str, live: bool| TerminalCatalogSession {
        project: project_id("ALP"),
        project_name: ProjectName::try_new("Alpha".to_owned()).unwrap(),
        session: local(name),
        appearance: ProjectAppearance::default(),
        live,
        in_profile: true,
        host_offer: false,
    };
    window.shell.handle(ShellCommand::Catalog(TerminalCatalog {
        profiles: Vec::new(),
        sessions: vec![row("alpha", true), row("alpha-1", false)],
        remote_hosts: Vec::new(),
    }));
    let titles = |window: &Window| {
        let view = window.shell.palette_view().unwrap();
        let titles: Vec<String> = view
            .rows
            .iter()
            .filter(|row| row.section != PaletteSection::Commands)
            .map(|row| row.title.text.clone())
            .collect();
        (
            titles,
            view.selected_row().map(|row| row.title.text.clone()),
        )
    };

    while window.events.try_recv().is_ok() {}
    window.shell.request_new_tab_picker();
    assert_eq!(window.events.try_recv().ok(), Some(ShellEvent::NewTab));
    window.render(RenderRequest::CreatePickerTab);
    assert_eq!(
        titles(&window),
        (
            vec!["New alpha-1".to_owned()],
            Some("New alpha-1".to_owned())
        )
    );
    window.shell.palette_command(PaletteCommand::Dismiss);
    assert!(!window.shell.palette_shown());

    window.shell.request_picker();
    window.render(RenderRequest::CreatePickerTab);
    assert_eq!(
        titles(&window),
        (
            vec!["alpha".to_owned(), "New alpha-1".to_owned()],
            Some("alpha".to_owned())
        )
    );
    window.shell.request_new_tab_picker();
    assert_eq!(titles(&window).0, ["New alpha-1"]);
}
