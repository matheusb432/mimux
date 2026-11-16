//! The Settings tab's picker, its stops and reopening, and which windows offer it.

use super::*;
use crate::window_shell::side_panel::SidePanelSide;

#[test]
fn the_settings_tab_runs_the_picker_after_the_session_tabs_and_out_of_the_desktops_sight() {
    let mut window = window(Some(PICKER_STAYS), WindowSessions::ProfileTabs);
    window.update(&[], &["alpha", "beta"], &["alpha", "beta"]);
    let picker = window.shell.tabs().picker().unwrap();
    window.render(|reply| RenderRequest::CloseTab(picker.get(), reply));
    assert!(window.shell.open_settings());
    assert_eq!(window.row(), ["alpha", "beta", "*Settings"]);
    let config = window.directory.path().join("config.toml");
    assert_eq!(
        window.recorded("call"),
        [
            "--port",
            "7681",
            "ghostty",
            "settings",
            "--section",
            "appearance",
            config.to_str().unwrap(),
            "xterm-256color",
        ]
    );
    assert_eq!(window.desktop_keys(), ["1:alpha", "1:beta"]);
    let settings = window.settings();
    assert_eq!(window.shell.tabs().find(settings.get()), None);

    window.shell.select(window.session("alpha"));
    assert!(window.shell.open_settings());
    assert_eq!(window.settings(), settings);
    assert_eq!(window.row(), ["alpha", "beta", "*Settings"]);
    window.update(&[], &["gamma"], &["gamma", "beta", "alpha"]);
    assert_eq!(window.row(), ["gamma", "beta", "alpha", "*Settings"]);
    assert_eq!(window.recorded("pids").len(), 1);
    assert_eq!(window.closes_reported(), 0);
}

#[test]
fn the_desktops_pickers_and_batches_leave_the_settings_tab_alone() {
    let mut window = window(Some(PICKER_STAYS), WindowSessions::ProfileTabs);
    assert!(window.shell.open_settings());
    assert_eq!(window.row(), ["*Settings"]);
    assert!(!window.shell.palette_shown());
    assert_eq!(window.desktop_keys(), [""]);

    window.update(&[], &["alpha"], &["alpha"]);
    let startup_picker = window.shell.tabs().picker().unwrap();
    window.render(|reply| RenderRequest::CloseTab(startup_picker.get(), reply));
    assert_eq!(window.row(), ["alpha", "*Settings"]);
    assert_eq!(window.desktop_keys(), ["1:alpha"]);

    window.shell.request_picker();
    assert_eq!(window.events.try_recv().ok(), Some(ShellEvent::NewTab));
    window.render(RenderRequest::CreatePickerTab);
    assert!(window.shell.palette_shown());
    assert_eq!(window.row(), ["alpha", "*Settings"]);
    window.shell.palette_command(PaletteCommand::Dismiss);
    assert!(!window.shell.palette_shown());
    assert_eq!(window.row(), ["alpha", "*Settings"]);

    // The last session tab leaves; the desktop keeps a picker in its place.
    window.render(RenderRequest::CreatePickerTab);
    let alpha = window.session("alpha");
    window.update(&[alpha], &[], &[]);
    assert_eq!(window.desktop_keys(), ["settings"]);
    assert!(window.shell.palette_shown());
    window.shell.palette_command(PaletteCommand::Dismiss);
    assert!(!window.shell.palette_shown());
    assert_eq!(window.row(), ["*Settings"]);
    assert_eq!(window.desktop_keys(), ["settings"]);
    assert_eq!(window.closes_reported(), 0);
}

#[test]
fn the_settings_tab_closes_once_its_picker_quits() {
    let mut window = window(Some("exit 0"), WindowSessions::ProfileTabs);
    window.update(&[], &["alpha"], &["alpha"]);
    assert!(window.shell.open_settings());
    window.until_finished();
    assert_eq!(window.row(), ["*alpha"]);
    assert_eq!(window.closes_reported(), 0);
}

#[test]
fn a_failing_picker_stays_stopped_with_its_output_and_reopens() {
    let mut window = window(
        Some("printf 'invented failure'\nexit 3"),
        WindowSessions::ProfileTabs,
    );
    assert!(window.shell.open_settings());
    window.until_finished();
    let settings = window.settings();
    assert_eq!(window.row(), ["*Settings!"]);
    assert_eq!(
        window.shell.stop(settings),
        Some(&TabStop::SettingsFailed(
            "the settings picker exited with status 3".to_owned()
        ))
    );
    let shows_output = window
        .shell
        .terminal(settings)
        .unwrap()
        .frame()
        .with_frame(|frame| {
            frame
                .rows()
                .iter()
                .any(|row| row.text().contains("invented failure"))
        });
    assert!(shows_output);

    window.shell.reopen(settings);
    assert_ne!(window.settings(), settings);
    window.until_finished();
    assert_eq!(window.recorded("pids").len(), 2);
}

#[test]
fn a_missing_mimux_leaves_the_settings_tab_stopped_until_it_is_installed() {
    let mut window = window(None, WindowSessions::ProfileTabs);
    assert!(window.shell.open_settings());
    let settings = window.settings();
    assert_eq!(window.row(), ["*Settings!"]);
    assert_eq!(
        window.shell.stop(settings),
        Some(&TabStop::SettingsFailed(
            "no `mimux` executable is beside mimux-gui or on PATH".to_owned()
        ))
    );

    install_mimux(window.directory.path(), PICKER_STAYS);
    window.shell.reopen(settings);
    assert_eq!(window.row(), ["*Settings"]);
    assert_eq!(window.recorded("pids").len(), 1);
}

#[test]
fn a_window_keeping_its_own_sessions_offers_the_appearance_panel_but_no_settings_tab() {
    let mut window = window(Some(PICKER_STAYS), WindowSessions::Own);
    assert!(!window.shell.open_settings());
    assert_eq!(window.row(), Vec::<String>::new());
    assert!(!window.directory.path().join("call").exists());
    assert_eq!(
        window.shell.palette_context().settings,
        SettingsOffer::Unavailable
    );
    assert_eq!(
        window.shell.palette_context().appearance,
        AppearanceOffer::Closed
    );

    window
        .shell
        .apply_palette_effect(Some(PaletteEffect::ToggleAppearance));
    assert_eq!(
        window.shell.side_panel(SidePanelSide::End),
        Some(SidePanel::Appearance)
    );
    assert_eq!(
        window.shell.palette_context().appearance,
        AppearanceOffer::Open
    );
}

#[test]
fn the_palettes_settings_row_opens_the_settings_tab_and_then_switches_to_it() {
    let mut window = window(Some(PICKER_STAYS), WindowSessions::ProfileTabs);
    window.update(&[], &["alpha"], &["alpha"]);
    window.shell.request_picker();
    window.render(RenderRequest::CreatePickerTab);
    assert!(window.shell.palette_shown());
    assert_eq!(
        window.shell.palette_context().settings,
        SettingsOffer::Closed
    );

    window
        .shell
        .apply_palette_effect(Some(PaletteEffect::OpenSettings));
    assert!(!window.shell.palette_shown());
    assert_eq!(window.row(), ["alpha", "*Settings"]);
    assert_eq!(window.shell.side_panel(SidePanelSide::End), None);
    assert_eq!(window.shell.palette_context().settings, SettingsOffer::Open);
}
