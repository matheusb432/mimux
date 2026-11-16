//! Drafts and their previews: unsaved marks, settling and queued previews, saving, closing and
//! reverting, animation modes, another editor's preview, refused requests, and the tab title.

use super::*;

#[test]
fn custom_marks_follow_the_ghostty_values_and_unsaved_marks_the_saved_choices() {
    let mut panel = panel();
    let view = panel.view();
    assert_eq!(view.theme.value, "Invented Moss");
    assert_eq!(view.theme.inherited, "Invented Dusk");
    assert_eq!(
        view.theme.marks,
        FieldMarks {
            custom: true,
            unsaved: false
        }
    );
    assert_eq!(view.font.value, "Invented Mono");
    assert_eq!(view.font.marks, FieldMarks::default());
    assert!(view.theme_swatch.is_some());
    assert_eq!(view.unsaved, 0);

    panel.command(AppearanceCommand::ChooseFont(font("Fixture Code")));
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: true,
    });
    panel.command(AppearanceCommand::Inherit(AppearanceField::Theme));
    let view = panel.view();
    let custom_unsaved = FieldMarks {
        custom: true,
        unsaved: true,
    };
    assert_eq!(view.font.marks, custom_unsaved);
    assert_eq!((view.size.value, view.size.marks), (14, custom_unsaved));
    assert_eq!(
        view.theme.marks,
        FieldMarks {
            custom: false,
            unsaved: true
        }
    );
    assert_eq!(view.theme.value, "Invented Dusk");
    assert_eq!(view.padding.marks, FieldMarks::default());
    assert_eq!(view.unsaved, 3);
}

#[test]
fn previews_wait_for_the_draft_to_settle_and_go_one_at_a_time() {
    let mut panel = panel();
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: true,
    });
    let first = panel.revision();
    assert_eq!(panel.next_request(), None);
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: true,
    });
    panel.preview_due(first);
    assert_eq!(panel.next_request(), None);

    panel.preview_due(panel.revision());
    let preview = previewed(panel.next_request());
    assert_eq!(preview.main.font_size, Some(size(15)));
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Padding,
        forward: false,
    });
    panel.preview_due(panel.revision());
    assert_eq!(panel.next_request(), None);
    panel.finished(Ok(()));
    let preview = previewed(panel.next_request());
    assert_eq!(preview.main.padding, Some(Padding::try_new(7).unwrap()));

    // A revision already previewed needs no second preview.
    panel.finished(Ok(()));
    panel.preview_due(panel.revision());
    assert_eq!(panel.next_request(), None);
}

#[test]
fn saving_keeps_the_draft_and_clears_the_unsaved_marks() {
    let mut panel = panel();
    panel.command(AppearanceCommand::SetOpacity(Opacity::try_new(80).unwrap()));
    panel.command(AppearanceCommand::Save);
    let draft = panel.draft().clone();
    assert_eq!(
        requests(&mut panel, &Ok(())),
        [EditorRequest::Save(draft.clone())]
    );
    assert_eq!(panel.unsaved(), 0);
    panel.observe(AppearanceState {
        appearance: draft.clone(),
        saved: draft,
        ..state()
    });
    assert_eq!(panel.unsaved(), 0);
    assert_eq!(panel.view().opacity.value, 80);

    // Nothing to save sends nothing.
    panel.command(AppearanceCommand::Save);
    assert_eq!(panel.next_request(), None);
}

#[test]
fn closing_always_releases_the_preview_and_discards_unsaved_changes() {
    let mut panel = panel();
    panel.open();
    assert_eq!(requests(&mut panel, &Ok(())), [EditorRequest::Refresh]);
    panel.close();
    assert_eq!(requests(&mut panel, &Ok(())), [EditorRequest::Revert]);

    panel.open();
    panel.command(AppearanceCommand::ChooseTheme(theme("Invented Tide")));
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::Font));
    panel.close();
    assert_eq!(panel.draft(), &state().appearance);
    assert_eq!(panel.view().expanded, None);
    assert_eq!(
        requests(&mut panel, &Ok(())),
        [EditorRequest::Refresh, EditorRequest::Revert]
    );

    // A preview of a draft equal to the saved choices still ends.
    panel.observe(AppearanceState {
        preview: AppearancePreview::Editor,
        ..state()
    });
    panel.close();
    assert_eq!(requests(&mut panel, &Ok(())), [EditorRequest::Revert]);
}

#[test]
fn a_closed_panel_tries_a_failed_revert_again_a_few_times_while_it_stays_closed() {
    let busy: Result<(), String> = Err("appearance is busy; try again".to_owned());
    let mut panel = panel();
    panel.open();
    requests(&mut panel, &Ok(()));
    panel.close();
    let mut retries = 0;
    while panel.next_request() == Some(EditorRequest::Revert) {
        let Some(delay) = panel.finished(busy.clone()) else {
            break;
        };
        assert_eq!(delay, REVERT_RETRY_DELAY);
        retries += 1;
        panel.retry_revert();
    }
    assert_eq!(retries, REVERT_RETRIES_MAX);
    assert_eq!(panel.next_request(), None);

    // An open panel shows the failure instead, and a retry due once it opened asks nothing.
    panel.open();
    requests(&mut panel, &Ok(()));
    panel.command(AppearanceCommand::Revert);
    assert_eq!(panel.next_request(), Some(EditorRequest::Revert));
    assert_eq!(panel.finished(busy.clone()), None);
    assert_eq!(
        panel.view().notice,
        Some(PanelNotice::Failed(
            "appearance is busy; try again".to_owned()
        ))
    );
    panel.retry_revert();
    assert_eq!(panel.next_request(), None);

    // Each close counts its own failures, and a revert that goes through ends them.
    panel.close();
    assert_eq!(panel.next_request(), Some(EditorRequest::Revert));
    assert_eq!(panel.finished(busy), Some(REVERT_RETRY_DELAY));
    panel.retry_revert();
    assert_eq!(requests(&mut panel, &Ok(())), [EditorRequest::Revert]);
}

#[test]
fn animation_steps_through_ghosttys_three_modes_from_an_inherited_always() {
    let mut panel = AppearancePanel::new(
        AppearanceState {
            inherited: InheritedAppearance {
                animate: CustomShaderAnimation::Always,
                ..state().inherited
            },
            ..state()
        },
        DesktopWindow::Main,
    );
    assert_eq!(panel.view().animation.value, CustomShaderAnimation::Always);
    assert_eq!(panel.view().animation.inherited, "Always");
    let stepped: Vec<_> = (0..3)
        .map(|_| {
            panel.command(AppearanceCommand::Step {
                row: AppearanceRow::Animation,
                forward: true,
            });
            panel.view().animation.value
        })
        .collect();
    assert_eq!(
        stepped,
        [
            CustomShaderAnimation::Disabled,
            CustomShaderAnimation::Focused,
            CustomShaderAnimation::Always,
        ]
    );
    assert_eq!(
        panel.draft().main.animate,
        Some(CustomShaderAnimation::Always)
    );
}

#[test]
fn revert_drops_unsaved_changes_and_waiting_previews() {
    let mut panel = panel();
    panel.command(AppearanceCommand::SetAnimation(
        CustomShaderAnimation::Disabled,
    ));
    panel.preview_due(panel.revision());
    panel.command(AppearanceCommand::Revert);
    assert_eq!(panel.unsaved(), 0);
    assert_eq!(panel.view().animation.value, CustomShaderAnimation::Focused);
    panel.preview_due(panel.revision());
    assert_eq!(requests(&mut panel, &Ok(())), [EditorRequest::Revert]);
}

#[test]
fn another_editors_preview_holds_back_previews_and_shows_why_but_not_the_tab_title() {
    let mut panel = panel();
    panel.observe(AppearanceState {
        appearance: Appearance::default(),
        preview: AppearancePreview::OtherEditor,
        ..state()
    });
    assert_eq!(
        panel.view().notice,
        Some(PanelNotice::OtherEditorPreviewing)
    );
    // The picker's preview is not saved, so the saved choices stay.
    assert_eq!(panel.view().theme.value, "Invented Moss");
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: false,
    });
    panel.preview_due(panel.revision());
    panel.command(AppearanceCommand::SetTabTitle(
        TerminalTabTitleMode::NameAndTerminal,
    ));
    assert_eq!(
        panel.next_request(),
        Some(EditorRequest::TabTitle(
            TerminalTabTitleMode::NameAndTerminal
        ))
    );
    panel.finished(Ok(()));
    assert_eq!(panel.next_request(), None);

    panel.observe(state());
    let sent = requests(&mut panel, &Ok(()));
    assert!(matches!(sent[..], [EditorRequest::Preview(_)]));
}

#[test]
fn a_refused_request_shows_in_the_panel_until_one_succeeds() {
    let mut panel = panel();
    panel.command(AppearanceCommand::Save);
    panel.command(AppearanceCommand::ChooseFont(font("Fixture Code")));
    panel.command(AppearanceCommand::Save);
    requests(&mut panel, &Err("the desktop stopped".to_owned()));
    assert_eq!(
        panel.view().notice,
        Some(PanelNotice::Failed("the desktop stopped".to_owned()))
    );
    assert_eq!(panel.unsaved(), 1);
    panel.command(AppearanceCommand::Save);
    requests(&mut panel, &Ok(()));
    assert_eq!(panel.view().notice, None);
    assert_eq!(panel.unsaved(), 0);
}

#[test]
fn the_tab_title_applies_at_once_outside_the_draft_and_shows_the_asked_mode() {
    let mut panel = panel();
    panel.command(AppearanceCommand::SetTabTitle(
        TerminalTabTitleMode::Terminal,
    ));
    panel.command(AppearanceCommand::SetTabTitle(
        TerminalTabTitleMode::NameAndTerminal,
    ));
    assert_eq!(
        panel.view().tab_title,
        TerminalTabTitleMode::NameAndTerminal
    );
    assert_eq!(panel.unsaved(), 0);
    assert_eq!(
        requests(&mut panel, &Ok(())),
        [EditorRequest::TabTitle(
            TerminalTabTitleMode::NameAndTerminal
        )]
    );
    panel.observe(AppearanceState {
        tab_title_mode: TerminalTabTitleMode::NameAndTerminal,
        ..state()
    });
    assert_eq!(
        panel.view().tab_title,
        TerminalTabTitleMode::NameAndTerminal
    );

    panel.command(AppearanceCommand::SetTabTitle(TerminalTabTitleMode::Name));
    requests(&mut panel, &Err("the server refused".to_owned()));
    assert_eq!(
        panel.view().tab_title,
        TerminalTabTitleMode::NameAndTerminal
    );
}
