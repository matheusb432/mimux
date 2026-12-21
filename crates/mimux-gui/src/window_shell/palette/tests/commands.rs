//! The window's command rows on the Sessions page.

use super::*;

#[test]
fn the_settings_row_follows_the_sessions_and_opens_the_settings_tab() {
    let mut fixture = Fixture::new();
    let rows = fixture.labeled_rows();
    assert_eq!(
        rows[rows.len() - 4..],
        [
            "Commands: Settings -> Open settings",
            "Commands: Appearance -> Show appearance",
            "Commands: Hosts -> Inspect hosts",
            "Commands: New project… -> Create",
        ]
    );
    assert_eq!(fixture.selected().as_deref(), Some("alpha"));

    fixture.search("sett");
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Settings -> Open settings"]
    );
    let view = fixture.view();
    assert_eq!(view.rows[0].title.positions, [0, 1, 2, 3]);
    assert_eq!(
        view.rows[0].detail.text,
        "Appearance, sessions, and profiles"
    );
    assert_eq!(fixture.selected().as_deref(), Some("Settings"));
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::OpenSettings)
    );

    fixture.settings = SettingsOffer::Open;
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Settings -> Switch to tab"]
    );
    fixture.search("zzz");
    assert_eq!(fixture.labeled_rows(), Vec::<String>::new());
    fixture.search("");
    fixture.settings = SettingsOffer::Unavailable;
    assert!(
        fixture
            .labeled_rows()
            .iter()
            .all(|row| !row.starts_with("Commands: Settings"))
    );
}

#[test]
fn the_appearance_row_toggles_the_appearance_panel() {
    let mut fixture = Fixture::new();
    fixture.search("appear");
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Appearance -> Show appearance"]
    );
    assert_eq!(fixture.view().rows[0].title.positions, [0, 1, 2, 3, 4, 5]);
    assert_eq!(fixture.selected().as_deref(), Some("Appearance"));
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::ToggleAppearance)
    );

    fixture.appearance = AppearanceOffer::Open;
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Appearance -> Hide appearance"]
    );
}

#[test]
fn the_upload_row_precedes_settings_and_picks_files_or_says_why_it_cannot() {
    let mut fixture = Fixture::new();
    fixture.upload = UploadOffer::Available("Pastes their paths into notes".to_owned());
    let rows = fixture.labeled_rows();
    assert_eq!(
        rows[rows.len() - 5..],
        [
            "Commands: Upload files… -> Choose files",
            "Commands: Settings -> Open settings",
            "Commands: Appearance -> Show appearance",
            "Commands: Hosts -> Inspect hosts",
            "Commands: New project… -> Create",
        ]
    );

    fixture.search("upl");
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Upload files… -> Choose files"]
    );
    let view = fixture.view();
    assert_eq!(view.rows[0].title.positions, [0, 1, 2]);
    assert_eq!(view.rows[0].detail.text, "Pastes their paths into notes");
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::PickUploads)
    );

    fixture.search("files…");
    assert_eq!(
        fixture.view().rows[0].title.positions,
        [7, 8, 9, 10, 11, 12]
    );

    let reason = "notes is stopped. Reopen it, then drop the files again.";
    fixture.upload = UploadOffer::Refused(reason.to_owned());
    fixture.search("upload");
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Upload files… -> Unavailable"]
    );
    assert!(fixture.view().rows[0].dimmed);
    assert_eq!(fixture.command(PaletteCommand::Activate), None);
    assert_eq!(
        fixture.view().notice,
        Some(Notice::Failure(reason.to_owned()))
    );

    fixture.upload = UploadOffer::Unavailable;
    assert_eq!(fixture.labeled_rows(), Vec::<String>::new());
}

#[test]
fn the_new_project_row_opens_the_card_that_creates_one() {
    let mut fixture = Fixture::new();
    fixture.search("new pro");
    fixture.command(PaletteCommand::Last);
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::EditCatalog(CatalogEditorTarget::NewProject))
    );
}

#[test]
fn without_projects_the_palette_offers_to_create_one_first() {
    let mut fixture = Fixture::without_projects();
    assert_eq!(
        fixture.labeled_rows(),
        [
            "Commands: New project… -> Create",
            "Commands: Settings -> Open settings",
            "Commands: Appearance -> Show appearance",
        ]
    );
    let view = fixture.view();
    assert_eq!(
        view.notice,
        Some(Notice::Hint(
            "No projects yet. Add a folder to open terminals in it.".to_owned()
        ))
    );
    assert_eq!(view.empty, None);
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::EditCatalog(CatalogEditorTarget::NewProject))
    );

    fixture.search("zzz");
    let view = fixture.view();
    assert_eq!(view.empty.as_deref(), Some("No session matches “zzz”."));
    assert_eq!(fixture.command(PaletteCommand::Activate), None);
    assert_eq!(
        fixture.view().notice,
        None,
        "the empty text already says it"
    );
}

#[test]
fn the_task_row_opens_the_task_picker_in_a_window_that_has_one() {
    let mut fixture = Fixture::new();
    fixture.search("agent");
    assert_eq!(fixture.labeled_rows(), Vec::<String>::new());

    fixture.task_picker = true;
    assert_eq!(
        fixture.labeled_rows(),
        ["Commands: Start an agent on a task… -> Choose task"]
    );
    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::OpenTaskPicker)
    );
}
