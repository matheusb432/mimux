//! The window row: whose values the panel edits, and opening on the shown window's shaders again.

use super::*;

#[test]
fn values_belong_to_the_window_the_window_row_selects_starting_with_the_panels_own() {
    let mut panel = AppearancePanel::new(state(), DesktopWindow::Quake);
    panel.set_choices(choices());
    assert_eq!(panel.view().edited_window.value, DesktopWindow::Quake);
    keep(&mut panel, "scanlines");
    panel.command(AppearanceCommand::SetAnimation(
        CustomShaderAnimation::Disabled,
    ));
    assert_eq!(shaders(&panel), ["trail Comet", "overlay Scanlines+"]);
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: false,
    });
    let quake = panel.draft().quake.clone();
    assert_eq!(quake.animate, Some(CustomShaderAnimation::Disabled));
    assert_eq!(
        quake.shaders,
        Some(ShaderStack::try_new(vec![path("comet"), path("scanlines")]).unwrap())
    );
    assert_eq!(quake.font_size, Some(size(12)));
    assert_eq!(panel.draft().main, state().saved.main);
    assert_eq!(panel.unsaved(), 3);

    // Moving to another window closes the strip, so its highlight stops previewing there.
    panel.command(AppearanceCommand::ShowStripRole(ShaderRole::Trail));
    panel.command(AppearanceCommand::Right);
    assert_eq!(highlighted(&panel).as_deref(), Some("Ink smear"));
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::EditedWindow,
        forward: true,
    });
    let view = panel.view();
    assert_eq!(view.edited_window.value, DesktopWindow::Ask);
    assert_eq!(view.edited_window.unsaved, [DesktopWindow::Quake]);
    assert_eq!(view.expanded, None);
    assert!(!view.shaders.marks.custom && !view.animation.marks.custom);
    assert!(!view.size.marks.custom);
    assert_eq!(view.size.value, 13);
    assert_eq!(shaders(&panel), ["trail Comet"]);
    assert_eq!(panel.preview_appearance(), *panel.draft());

    panel.command(AppearanceCommand::SetShaderFps(ShaderFrameRate::Uncapped));
    assert_eq!(
        panel.draft().ask.shader_fps,
        Some(ShaderFrameRate::Uncapped)
    );
    assert_eq!(panel.unsaved(), 4);
    panel.command(AppearanceCommand::Inherit(AppearanceField::ShaderFps));
    assert_eq!(panel.draft().ask, state().saved.ask);
    assert_eq!(panel.draft().quake, quake);

    panel.command(AppearanceCommand::SetEditedWindow(DesktopWindow::Main));
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::EditedWindow,
        forward: false,
    });
    assert_eq!(panel.edited_window(), DesktopWindow::Ask);
}

#[test]
fn opening_edits_the_shown_windows_shaders_from_the_first_row_again() {
    let mut panel = AppearancePanel::new(state(), DesktopWindow::Quake);
    panel.set_choices(choices());
    panel.open();
    assert_eq!(panel.edited_window(), DesktopWindow::Quake);
    panel.command(AppearanceCommand::SetEditedWindow(DesktopWindow::Main));
    panel.command(AppearanceCommand::Down);
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::Shaders));
    panel.close();

    panel.open();
    assert_eq!(panel.edited_window(), DesktopWindow::Quake);
    panel.command(AppearanceCommand::Up);
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::EditedWindow));
}
