//! Answers that arrive late: saved state from elsewhere, opening during a peer's preview, saves
//! that finish after a close, revert, or discard, and releasing temporary shader previews.

use super::*;

#[test]
fn a_saved_state_from_elsewhere_replaces_a_draft_without_unsaved_changes_only() {
    let mut panel = panel();
    let elsewhere = Appearance {
        main: WindowAppearance {
            font_size: Some(size(20)),
            ..WindowAppearance::default()
        },
        ..Appearance::default()
    };
    panel.observe(AppearanceState {
        appearance: elsewhere.clone(),
        saved: elsewhere.clone(),
        ..state()
    });
    assert_eq!(panel.draft(), &elsewhere);

    panel.command(AppearanceCommand::ChooseFont(font("Fixture Code")));
    panel.observe(AppearanceState {
        appearance: Appearance::default(),
        saved: Appearance::default(),
        ..state()
    });
    assert_eq!(panel.draft().main.font, Some(font("Fixture Code")));
    assert_eq!(panel.draft().main.font_size, Some(size(20)));
    assert_eq!(panel.unsaved(), 2);
}

#[test]
fn opening_during_a_peer_preview_uses_the_persisted_choices_as_its_baseline() {
    let peer = AppearanceState {
        appearance: Appearance::uniform(WindowAppearance {
            font_size: Some(size(24)),
            ..WindowAppearance::default()
        }),
        preview: AppearancePreview::OtherEditor,
        ..state()
    };
    let mut panel = AppearancePanel::new(peer, DesktopWindow::Main);
    assert_eq!(panel.draft(), &state().saved);
    assert_eq!(panel.unsaved(), 0);
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: true,
    });
    assert_eq!(panel.draft().main.font_size, Some(size(14)));
}

#[test]
fn a_save_finishing_after_close_or_revert_advances_the_discarded_draft() {
    for (close, observe_first) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut panel = panel();
        panel.command(AppearanceCommand::ChooseFont(font("Fixture Code")));
        panel.command(AppearanceCommand::Save);
        let saved = panel.draft().clone();
        assert_eq!(
            panel.next_request(),
            Some(EditorRequest::Save(saved.clone()))
        );
        if close {
            panel.close();
        } else {
            panel.command(AppearanceCommand::Revert);
        }
        let published = AppearanceState {
            appearance: saved.clone(),
            saved: saved.clone(),
            ..state()
        };
        if observe_first {
            panel.observe(published.clone());
        }
        panel.finished(Ok(()));
        panel.observe(published);
        panel.open();
        assert_eq!(panel.draft(), &saved);
        assert_eq!(panel.unsaved(), 0);
    }
}

#[test]
fn a_save_finishing_after_discard_preserves_a_subsequent_edit() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ChooseFont(font("Fixture Code")));
    panel.command(AppearanceCommand::Save);
    let saved = panel.draft().clone();
    assert_eq!(
        panel.next_request(),
        Some(EditorRequest::Save(saved.clone()))
    );
    panel.close();
    panel.open();
    panel.command(AppearanceCommand::ChooseFont(font("Invented Mono Light")));
    panel.finished(Ok(()));
    panel.observe(AppearanceState {
        appearance: saved.clone(),
        saved,
        ..state()
    });
    assert_eq!(panel.draft().main.font, Some(font("Invented Mono Light")));
    assert_eq!(panel.unsaved(), 1);
}

#[test]
fn closing_releases_a_temporary_shader_preview_before_its_answer_or_publication() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    panel.command(AppearanceCommand::HighlightShader(index(
        &panel,
        "ink-smear",
    )));
    let revision = panel.revision();
    panel.preview_due(revision);
    let appearance = previewed(panel.next_request());
    assert_ne!(appearance, state().saved);
    assert_eq!(panel.draft(), &state().saved);
    panel.close();
    assert_eq!(panel.next_request(), None);
    panel.finished(Ok(()));
    panel.observe(AppearanceState {
        appearance,
        preview: AppearancePreview::Editor,
        ..state()
    });
    panel.preview_due(revision);
    assert_eq!(panel.next_request(), Some(EditorRequest::Revert));
    panel.finished(Ok(()));
    panel.observe(state());
    assert_eq!(panel.next_request(), None);
    assert_eq!(panel.draft(), &state().saved);
}

#[test]
fn a_closed_panels_preview_release_waits_for_a_peer_owner() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    panel.command(AppearanceCommand::HighlightShader(index(
        &panel,
        "ink-smear",
    )));
    panel.preview_due(panel.revision());
    previewed(panel.next_request());
    panel.close();
    panel.finished(Err("another editor owns the preview".to_owned()));
    panel.observe(AppearanceState {
        preview: AppearancePreview::OtherEditor,
        ..state()
    });
    assert_eq!(panel.next_request(), None);
    panel.observe(state());
    assert_eq!(panel.next_request(), Some(EditorRequest::Revert));
}

#[test]
fn closing_releases_a_temporary_shader_after_its_reply_before_state_publication() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    panel.command(AppearanceCommand::HighlightShader(index(
        &panel,
        "ink-smear",
    )));
    panel.preview_due(panel.revision());
    let appearance = previewed(panel.next_request());
    panel.finished(Ok(()));
    assert_eq!(panel.draft(), &state().saved);
    panel.close();
    panel.observe(AppearanceState {
        appearance,
        preview: AppearancePreview::Editor,
        ..state()
    });
    assert_eq!(panel.next_request(), Some(EditorRequest::Revert));
    panel.finished(Ok(()));
    panel.observe(state());
    assert_eq!(panel.next_request(), None);
    assert_eq!(panel.unsaved(), 0);
}
