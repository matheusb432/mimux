#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

use mimux_gui::{
    appearance_panel::AppearanceRow,
    desktop::appearance::{AppearancePreview, AppearanceState},
};
use mimux_models::{
    TerminalTabTitleMode,
    ghostty::{
        Appearance, InheritedAppearance,
        config::{CustomShaderAnimation, ShaderFrameRate},
        shader_catalog::ShaderRole,
    },
};

use super::*;

/// A panel over a stand-in desktop that never answers, with `strip` over the terminal.
fn panel(strip: &Rc<ShaderStrip>, runtime: &tokio::runtime::Runtime) -> Rc<AppearancePanelWidget> {
    let editor = AppearanceEditor::detached(
        AppearanceState {
            appearance: Appearance::default(),
            saved: Appearance::default(),
            inherited: InheritedAppearance {
                font: None,
                font_size_points: 13,
                theme: None,
                padding_points: 8,
                opacity_percent: 100,
                shaders: Vec::new(),
                animate: CustomShaderAnimation::Focused,
                shader_fps: ShaderFrameRate::default(),
            },
            preview: AppearancePreview::Saved,
            tab_title_mode: TerminalTabTitleMode::default(),
        },
        runtime.handle(),
    );
    AppearancePanelWidget::new(
        &OverlayLayer::new(),
        AppearanceLink {
            editor,
            configuration: PathBuf::from("/nonexistent/mimux-config.toml"),
            shader_files: ShaderFiles::Directory(PathBuf::from("/nonexistent/shaders")),
            runtime: runtime.handle().clone(),
            window: DesktopWindow::Main,
        },
        AppearanceHooks {
            close: Box::new(|| {}),
            cursor_motion: Box::new(|_| {}),
            strip: Some(Rc::clone(strip)),
            pictures: None,
        },
    )
}

#[test]
#[ignore = "requires GTK on a private display"]
fn closing_the_panel_closes_its_shader_strip_and_ignores_the_strips_clicks() {
    gtk4::init().unwrap();
    // Never driven: the panel's reads and requests wait, which this test does not need.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let strip = ShaderStrip::new();
    let panel = panel(&strip, &runtime);
    SlotPanel::opened(&*panel);
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Trail,
    )));
    assert!(strip.is_open());

    SlotPanel::closing(&*panel);
    assert!(!strip.is_open());

    // What a click on the strip's tab sends.
    panel.command(AppearanceCommand::ShowStripRole(ShaderRole::Trail));
    assert_eq!(panel.panel.borrow().view().expanded, None);
}
