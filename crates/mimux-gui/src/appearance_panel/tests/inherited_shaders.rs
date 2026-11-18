//! Shaders the Ghostty configuration runs outside the catalog, and how stacks the panel changes
//! keep them.

use super::*;

fn outside_path(name: &str) -> ShaderPath {
    ShaderPath::try_new(PathBuf::from(format!("/elsewhere/{name}.glsl"))).unwrap()
}

/// A panel over a Ghostty configuration that runs `shaders`, with no stack chosen.
fn panel_inheriting(shaders: Vec<CustomShader>) -> AppearancePanel {
    let mut panel = AppearancePanel::new(
        AppearanceState {
            inherited: InheritedAppearance {
                shaders,
                ..state().inherited
            },
            ..state()
        },
        DesktopWindow::Main,
    );
    panel.set_choices(choices());
    panel
}

fn main_stack(panel: &AppearancePanel) -> Option<Vec<ShaderPath>> {
    let stack = panel.draft().main.shaders.as_ref()?;
    Some(stack.paths().to_vec())
}

#[test]
fn shaders_outside_the_catalog_keep_running_after_the_catalogs() {
    let outside = ShaderPath::try_new(PathBuf::from("/elsewhere/vignette.glsl")).unwrap();
    let mut appearance = Appearance::default();
    appearance.main.shaders =
        Some(ShaderStack::try_new(vec![outside.clone(), path("comet")]).unwrap());
    let mut panel = AppearancePanel::new(
        AppearanceState {
            appearance: appearance.clone(),
            saved: appearance,
            ..state()
        },
        DesktopWindow::Main,
    );
    panel.set_choices(choices());
    assert_eq!(shaders(&panel), ["trail Comet", "? vignette"]);
    keep(&mut panel, "pulse");
    assert_eq!(
        panel.draft().main.shaders,
        Some(ShaderStack::try_new(vec![path("comet"), path("pulse"), outside.clone()]).unwrap())
    );
    assert_eq!(
        shaders(&panel),
        ["cursor Pulse+", "trail Comet", "? vignette"]
    );
    panel.command(AppearanceCommand::Reset);
    assert_eq!(
        panel.draft().main.shaders,
        Some(ShaderStack::try_new(vec![path("comet"), outside]).unwrap())
    );
    panel.command(AppearanceCommand::RemoveShader(0));
    assert_eq!(panel.draft().main.shaders, Some(stack(&["comet"])));
}

#[test]
fn an_inherited_shader_outside_the_catalog_stays_in_a_stack_the_panel_changes() {
    let outside = outside_path("vignette");
    let mut panel = panel_inheriting(vec![required(outside.clone()), required(path("comet"))]);
    assert_eq!(shaders(&panel), ["trail Comet", "? vignette"]);
    keep(&mut panel, "scanlines");
    assert_eq!(
        main_stack(&panel),
        Some(vec![path("comet"), path("scanlines"), outside])
    );
}

#[test]
fn an_optional_inherited_shader_outside_the_catalog_leaves_a_stack_the_panel_changes() {
    let optional = |path| CustomShader {
        path,
        optional: true,
    };
    let mut panel = panel_inheriting(vec![
        optional(outside_path("vignette")),
        optional(path("comet")),
        required(outside_path("bloom")),
    ]);
    assert_eq!(shaders(&panel), ["trail Comet", "? vignette", "? bloom"]);
    keep(&mut panel, "scanlines");
    assert_eq!(
        main_stack(&panel),
        Some(vec![
            path("comet"),
            path("scanlines"),
            outside_path("bloom")
        ])
    );
}

#[test]
fn a_shader_the_configuration_lists_twice_runs_once_in_a_stack_the_panel_changes() {
    let twice = |path: ShaderPath| [required(path.clone()), required(path)];
    let inherited: Vec<_> = [
        twice(outside_path("vignette")),
        twice(path("scanlines")),
        twice(path("comet")),
    ]
    .concat();

    let mut added = panel_inheriting(inherited.clone());
    keep(&mut added, "pulse");
    assert_eq!(
        main_stack(&added),
        Some(vec![
            path("comet"),
            path("scanlines"),
            path("pulse"),
            outside_path("vignette"),
        ])
    );

    let mut removed = panel_inheriting(inherited);
    removed.command(AppearanceCommand::RemoveShader(1));
    assert_eq!(
        main_stack(&removed),
        Some(vec![
            outside_path("vignette"),
            path("scanlines"),
            path("comet")
        ])
    );
}

#[test]
fn inherited_shaders_outside_the_catalog_fill_what_room_the_catalogs_leave() {
    let outside: Vec<_> = (0..ShaderStack::LENGTH_MAX + 4)
        .map(|number| outside_path(&format!("invented-{number}")))
        .collect();
    let inherited = || outside.iter().cloned().map(required).collect();

    let mut added = panel_inheriting(inherited());
    keep(&mut added, "comet");
    let mut kept = vec![path("comet")];
    kept.extend_from_slice(&outside[..ShaderStack::LENGTH_MAX - 1]);
    assert_eq!(main_stack(&added), Some(kept));

    let mut removed = panel_inheriting(inherited());
    let last = outside.len() - 1;
    // From the Window row past the Shaders heading and the role rows to the first shader.
    for _ in 0..2 + STRIP_ROLES.len() {
        removed.command(AppearanceCommand::Down);
    }
    for _ in 0..last {
        removed.command(AppearanceCommand::Down);
    }
    assert_eq!(
        removed.view().keyboard_row,
        Some(AppearanceRow::OutsideShader(last))
    );
    removed.command(AppearanceCommand::Reset);
    assert_eq!(
        main_stack(&removed),
        Some(outside[..ShaderStack::LENGTH_MAX].to_vec())
    );
    assert_eq!(
        removed.view().keyboard_row,
        Some(AppearanceRow::OutsideShader(ShaderStack::LENGTH_MAX - 1))
    );
}
