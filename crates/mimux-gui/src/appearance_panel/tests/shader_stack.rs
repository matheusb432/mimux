//! Keeping shaders by role, the role rows' kept shaders and marks, clearing a role, and reloaded
//! catalogs.

use super::*;

#[test]
fn keeping_shaders_follows_their_roles_and_marks_the_changed_role_rows_unsaved() {
    let mut panel = panel();
    assert_eq!(shaders(&panel), ["trail Comet"]);
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Overlay,
    )));
    panel.command(AppearanceCommand::ChooseShader(card(&panel, "scanlines")));
    panel.command(AppearanceCommand::ChooseShader(card(&panel, "film-grain")));
    assert_eq!(
        shaders(&panel),
        ["trail Comet", "overlay Scanlines+", "overlay Film grain+"]
    );
    assert_eq!(cards(&panel), ["Film grain*", "Scanlines*"]);

    panel.command(AppearanceCommand::ChooseShader(card(&panel, "ink-smear")));
    assert_eq!(strip(&panel).role, ShaderRole::Trail);
    assert_eq!(cards(&panel), ["None", "Comet", "Ink smear*"]);
    assert_eq!(
        shaders(&panel),
        [
            "trail Ink smear+",
            "overlay Scanlines+",
            "overlay Film grain+"
        ]
    );
    panel.command(AppearanceCommand::ShowStripRole(ShaderRole::Overlay));
    panel.command(AppearanceCommand::ChooseShader(card(&panel, "scanlines")));
    assert_eq!(shaders(&panel), ["trail Ink smear+", "overlay Film grain+"]);
    assert_eq!(
        panel.draft().main.shaders,
        Some(stack(&["ink-smear", "film-grain"]))
    );
    let view = panel.view();
    assert_eq!(view.shaders.inherited, "comet.glsl");
    assert!(view.shaders.marks.custom && view.shaders.marks.unsaved);

    panel.command(AppearanceCommand::Inherit(AppearanceField::Shaders));
    assert_eq!(shaders(&panel), ["trail Comet"]);
    assert_eq!(panel.draft().main.shaders, None);
}

#[test]
fn role_rows_show_their_kept_shaders_their_unsaved_changes_and_the_role_the_strip_shows() {
    let mut panel = panel();
    let rows = panel.view().shaders.roles;
    let titles: Vec<_> = rows.iter().map(|row| (row.role, row.title)).collect();
    assert_eq!(
        titles,
        [
            (ShaderRole::Landscape, "Landscape"),
            (ShaderRole::Cursor, "Cursor"),
            (ShaderRole::Trail, "Trail"),
            (ShaderRole::Typing, "Typing"),
            (ShaderRole::Overlay, "Overlays"),
        ]
    );
    assert_eq!(
        rows[2].chosen,
        [ChosenShaderView {
            title: "Comet".to_owned(),
            path: path("comet"),
        }]
    );
    assert!(rows.iter().all(|row| !row.unsaved && !row.open));

    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Trail,
    )));
    panel.command(AppearanceCommand::Right);
    panel.command(AppearanceCommand::Activate);
    let rows = panel.view().shaders.roles;
    let open: Vec<_> = rows
        .iter()
        .filter(|row| row.open)
        .map(|row| row.role)
        .collect();
    assert_eq!(open, [ShaderRole::Trail]);
    let unsaved: Vec<_> = rows
        .iter()
        .filter(|row| row.unsaved)
        .map(|row| row.role)
        .collect();
    assert_eq!(unsaved, [ShaderRole::Trail]);
    assert_eq!(shaders(&panel), ["trail Ink smear+"]);

    panel.command(AppearanceCommand::Save);
    requests(&mut panel, &Ok(()));
    assert!(
        panel
            .view()
            .shaders
            .roles
            .iter()
            .all(|row| !row.unsaved && !row.open)
    );
    assert_eq!(shaders(&panel), ["trail Ink smear"]);
}

#[test]
fn reset_on_a_role_row_clears_that_roles_shaders_and_keeps_the_others() {
    let mut panel = panel();
    keep(&mut panel, "scanlines");
    keep(&mut panel, "film-grain");
    panel.command(AppearanceCommand::Dismiss);
    assert_eq!(
        panel.view().keyboard_row,
        Some(AppearanceRow::ShaderRole(ShaderRole::Overlay))
    );
    panel.command(AppearanceCommand::Reset);
    assert_eq!(shaders(&panel), ["trail Comet"]);
    assert_eq!(panel.draft().main.shaders, Some(stack(&["comet"])));

    panel.command(AppearanceCommand::Up);
    panel.command(AppearanceCommand::Up);
    assert_eq!(
        panel.view().keyboard_row,
        Some(AppearanceRow::ShaderRole(ShaderRole::Trail))
    );
    panel.command(AppearanceCommand::Reset);
    assert_eq!(shaders(&panel), Vec::<String>::new());
    assert_eq!(panel.draft().main.shaders, Some(stack(&[])));
}

#[test]
fn a_reloaded_catalog_keeps_the_highlighted_shader_by_its_file_or_highlights_the_kept_card() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Cursor,
    )));
    panel.command(AppearanceCommand::Right);
    assert_eq!(highlighted(&panel).as_deref(), Some("Pulse"));
    let stale = index(&panel, "pulse");
    let revision = panel.revision();

    // Without `ink-smear`, `pulse` moves to another index.
    panel.set_choices(choices_cataloguing(&[
        ("comet", ShaderRole::Trail),
        ("scanlines", ShaderRole::Overlay),
        ("film-grain", ShaderRole::Overlay),
        ("pulse", ShaderRole::Cursor),
    ]));
    assert_eq!(highlighted(&panel).as_deref(), Some("Pulse"));
    assert_ne!(index(&panel, "pulse"), stale);
    assert!(panel.cursor_motion());
    assert_eq!(panel.revision(), revision);

    // A command built from the longer catalog names no shader of this one.
    panel.command(AppearanceCommand::ChooseShader(StripCard::Shader(stale)));
    assert_eq!(highlighted(&panel).as_deref(), Some("Pulse"));
    assert_eq!(panel.draft().main.shaders, None);

    panel.set_choices(choices_cataloguing(&[("scanlines", ShaderRole::Overlay)]));
    assert_eq!(highlighted(&panel).as_deref(), Some("None"));
    assert!(!panel.cursor_motion());
    assert_eq!(panel.preview_appearance(), *panel.draft());
    assert_eq!(panel.revision(), revision + 1);
    panel.command(AppearanceCommand::ShowStripRole(ShaderRole::Overlay));
    assert_eq!(highlighted(&panel).as_deref(), Some("Scanlines"));
}
