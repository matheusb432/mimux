//! Adding shaders by role, highlighted shaders previewing in their role's place, reloaded catalogs,
//! and another window's cursor shader preview.

use super::*;

#[test]
fn adding_shaders_follows_their_roles_and_marks_unsaved_additions() {
    let mut panel = panel();
    assert_eq!(stack(&panel), ["trail comet"]);
    panel.command(AppearanceCommand::AddShader(index(&panel, "scanlines")));
    panel.command(AppearanceCommand::AddShader(index(&panel, "film-grain")));
    assert_eq!(
        stack(&panel),
        ["trail comet", "overlay scanlines+", "overlay film-grain+"]
    );
    panel.command(AppearanceCommand::AddShader(index(&panel, "ink-smear")));
    assert_eq!(
        stack(&panel),
        [
            "trail ink-smear+",
            "overlay scanlines+",
            "overlay film-grain+"
        ]
    );
    panel.command(AppearanceCommand::AddShader(index(&panel, "scanlines")));
    assert_eq!(stack(&panel), ["trail ink-smear+", "overlay film-grain+"]);
    let view = panel.view();
    assert_eq!(view.shaders.inherited, "comet.glsl");
    assert!(view.shaders.marks.custom && view.shaders.marks.unsaved);
    let catalog = shader_catalog(&panel);
    let in_stack: Vec<(ShaderRole, Vec<(&str, bool)>)> = catalog
        .roles
        .iter()
        .map(|role| {
            (
                role.role,
                role.shaders
                    .iter()
                    .map(|shader| (shader.name.as_str(), shader.in_stack))
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        in_stack,
        [
            (
                ShaderRole::Trail,
                vec![("comet", false), ("ink-smear", true)]
            ),
            (
                ShaderRole::Overlay,
                vec![("scanlines", false), ("film-grain", true)]
            ),
            (ShaderRole::Cursor, vec![("pulse", false)]),
        ]
    );

    panel.command(AppearanceCommand::Inherit(AppearanceField::Shaders));
    assert_eq!(stack(&panel), ["trail comet"]);
    assert_eq!(panel.draft().main.shaders, None);
}

#[test]
fn a_highlighted_trail_or_cursor_shader_previews_in_its_roles_place_and_moves_the_cursor() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    assert!(!panel.cursor_motion());
    let before = panel.revision();
    panel.command(AppearanceCommand::Down);
    panel.command(AppearanceCommand::Down);
    assert!(panel.cursor_motion());
    assert!(panel.revision() > before);
    assert_eq!(panel.draft().main.shaders, None);
    assert_eq!(
        panel.preview_appearance().main.shaders,
        Some(ShaderStack::try_new(vec![path("ink-smear")]).unwrap())
    );

    // An overlay previews nothing until it joins the stack.
    let before = panel.revision();
    panel.command(AppearanceCommand::Down);
    assert!(!panel.cursor_motion());
    assert_eq!(panel.revision(), before + 1);
    assert_eq!(panel.preview_appearance(), *panel.draft());
    panel.command(AppearanceCommand::Activate);
    assert_eq!(stack(&panel), ["trail comet", "overlay scanlines+"]);

    panel.command(AppearanceCommand::HighlightShader(index(&panel, "pulse")));
    assert!(panel.cursor_motion());
    panel.command(AppearanceCommand::Dismiss);
    assert!(!panel.cursor_motion());
    assert_eq!(panel.preview_appearance(), *panel.draft());
}

#[test]
fn a_reloaded_catalog_keeps_the_highlighted_shader_by_its_file_or_drops_the_highlight() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    let stale = index(&panel, "pulse");
    panel.command(AppearanceCommand::HighlightShader(stale));
    let revision = panel.revision();

    // Without `ink-smear`, `pulse` moves to another index.
    panel.set_choices(choices_cataloguing(&[
        ("comet", ShaderRole::Trail),
        ("scanlines", ShaderRole::Overlay),
        ("film-grain", ShaderRole::Overlay),
        ("pulse", ShaderRole::Cursor),
    ]));
    assert_eq!(highlighted(&panel).as_deref(), Some("pulse"));
    assert_ne!(index(&panel, "pulse"), stale);
    assert!(panel.cursor_motion());
    assert_eq!(panel.revision(), revision);

    // A command built from the longer catalog names no shader of this one.
    panel.command(AppearanceCommand::AddShader(stale));
    panel.command(AppearanceCommand::HighlightShader(stale));
    assert_eq!(highlighted(&panel).as_deref(), Some("pulse"));
    assert_eq!(stack(&panel), ["trail comet"]);

    panel.set_choices(choices_cataloguing(&[("scanlines", ShaderRole::Overlay)]));
    assert_eq!(highlighted(&panel), None);
    assert!(!panel.cursor_motion());
    assert_eq!(panel.preview_appearance(), *panel.draft());
    assert_eq!(panel.revision(), revision + 1);
    panel.command(AppearanceCommand::Down);
    assert_eq!(highlighted(&panel).as_deref(), Some("scanlines"));
}

#[test]
fn a_cursor_shader_previewed_for_another_window_leaves_this_windows_cursor_still() {
    let mut panel = panel();
    panel.command(AppearanceCommand::SetEditedWindow(DesktopWindow::Quake));
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    panel.command(AppearanceCommand::HighlightShader(index(&panel, "pulse")));
    assert_eq!(
        panel.preview_appearance().quake.shaders,
        Some(ShaderStack::try_new(vec![path("comet"), path("pulse")]).unwrap())
    );
    assert!(!panel.cursor_motion());

    panel.command(AppearanceCommand::SetEditedWindow(DesktopWindow::Main));
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    panel.command(AppearanceCommand::HighlightShader(index(&panel, "pulse")));
    assert!(panel.cursor_motion());
}
