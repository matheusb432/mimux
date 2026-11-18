use std::num::NonZeroU32;

use gtl_models::{
    diffs::{CommitId, DiffViewTitle, ExtensionFilter, ExtensionFilterMode, FileExtensions},
    git::{CommitCount, GitHead, GitRange, GitRevision},
    paths::ProjectName,
    recipes::{RecipeLabel, RecipeLabelChanges},
    timestamps::MachineTimestamp,
    viewer::{
        HistoryPage, HistoryPageCount, HistoryPageNumber, HistoryPagePosition, HistoryRenderCount,
        RenderHistoryId, ViewerKeybindingAction, ViewerKeybindingPlatform, ViewerKeybindings,
        ViewerRangeGeneration, ViewerSelectionGeneration, ViewerTabId, ViewerTabPlacement,
        ViewerVersion,
    },
};
use gtl_wire::{
    proto::viewer::{
        ViewerCodecError, decode_edit_settings_request, decode_find_viewer_diff_request,
        decode_find_viewer_diff_response, decode_get_viewer_settings_response,
        decode_get_viewer_shell_response, decode_list_viewer_history_response,
        decode_move_viewer_tab_request, decode_search_viewer_files_request,
        decode_search_viewer_files_response, decode_set_viewer_changes_since_request,
        decode_stream_viewer_rows_response, encode_edit_settings_request,
        encode_find_viewer_diff_request, encode_find_viewer_diff_response,
        encode_get_viewer_settings_response, encode_list_viewer_history_response,
        encode_move_viewer_tab_request, encode_search_viewer_files_request,
        encode_search_viewer_files_response, encode_set_viewer_changes_since_request,
        encode_viewer_shell, encode_viewer_unified_row, encode_viewer_view_identity,
    },
    v1::{
        self, StreamViewerRowsResponse, ViewerCodeLine, ViewerUnifiedRow, ViewerUnifiedRows,
        ViewerViewIdentity, stream_viewer_rows_response, viewer_unified_row,
    },
    viewer::{
        self, EditSettingsRequest, FieldUpdate, FindViewerDiff, MoveViewerTab, SearchViewerFiles,
        SetViewerChangesSince, ViewerActiveState, ViewerCodeSpan, ViewerDiffDensity,
        ViewerDiffFileId, ViewerDiffLayout, ViewerDiffSearchDirection, ViewerDiffSearchMatch,
        ViewerDiffSearchResult, ViewerFeedback, ViewerFileSearchResult, ViewerHistoryEntry,
        ViewerHistoryPage, ViewerPreferences, ViewerRecipeKind, ViewerRowEvent, ViewerShell,
        ViewerSyntaxClass, ViewerTab, ViewerTabState, ViewerTheme, ViewerUnifiedSourceRow,
        ViewerUserSettings,
    },
};

#[test]
fn row_stream_events_carry_identity_sequence_file_and_typed_rows() {
    let identity = ViewerViewIdentity {
        tab_id: 7,
        range_generation: 3,
        selection_generation: 2,
        render_options: None,
    };
    let response = StreamViewerRowsResponse {
        identity: Some(identity),
        sequence: 11,
        event: Some(stream_viewer_rows_response::Event::UnifiedRows(
            ViewerUnifiedRows {
                start_row: 0,
                file_id: "file-4".to_owned(),
                rows: vec![ViewerUnifiedRow {
                    row: Some(viewer_unified_row::Row::Added(
                        gtl_wire::v1::ViewerUnifiedSourceRow {
                            old_line_number: None,
                            new_line_number: Some(42),
                            code: Some(ViewerCodeLine {
                                text: "let answer = 42;".to_owned(),
                                spans: Vec::new(),
                                omitted_character_count: None,
                            }),
                        },
                    )),
                }],
            },
        )),
    };

    assert_eq!(response.identity, Some(identity));
    assert_eq!(response.sequence, 11);
    let batch = match response.event {
        Some(stream_viewer_rows_response::Event::UnifiedRows(batch)) => Some(batch),
        _ => None,
    }
    .unwrap();
    assert_eq!(batch.file_id, "file-4");
    assert!(matches!(
        batch.rows[0].row,
        Some(viewer_unified_row::Row::Added(_))
    ));
}

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn changes_label(changes: RecipeLabelChanges) -> TestResult<RecipeLabel> {
    Ok(RecipeLabel::Changes {
        repository: ProjectName::try_new("git-tools")?,
        changes,
    })
}

/// One label per variant, so each protobuf `oneof` case is exercised.
fn every_recipe_label() -> TestResult<Vec<RecipeLabel>> {
    Ok(vec![
        RecipeLabel::Named {
            name: ProjectName::try_new("Release review")?,
        },
        RecipeLabel::Repository {
            repository: ProjectName::try_new("git-tools")?,
        },
        changes_label(RecipeLabelChanges::Unpushed)?,
        changes_label(RecipeLabelChanges::UnpushedCommits {
            count: CommitCount::new(3),
        })?,
        changes_label(RecipeLabelChanges::WorkingTree {
            base: GitRevision::try_new("HEAD~2")?,
        })?,
        changes_label(RecipeLabelChanges::Commit {
            rev: GitRevision::try_new("HEAD~2")?,
        })?,
        changes_label(RecipeLabelChanges::Range {
            range: GitRange::try_new("v1..v2")?,
        })?,
        changes_label(RecipeLabelChanges::MergeInto {
            base: GitRevision::try_new("main")?,
        })?,
        changes_label(RecipeLabelChanges::Merge {
            branch: GitHead::try_from("feature".to_owned())?,
            upstream: GitRevision::try_new("origin/main")?,
        })?,
        changes_label(RecipeLabelChanges::LastCommits {
            count: NonZeroU32::MIN.saturating_add(4),
        })?,
        RecipeLabel::Compared {
            repository: ProjectName::try_new("git-tools")?,
            base: GitRevision::try_new("origin/main")?,
            head: gtl_models::recipes::RecipeLabelHead::Revision {
                revision: GitRevision::try_new("feature")?,
            },
        },
        RecipeLabel::Compared {
            repository: ProjectName::try_new("git-tools")?,
            base: GitRevision::try_new("a1b2c3")?,
            head: gtl_models::recipes::RecipeLabelHead::WorkingTree,
        },
    ])
}

fn tab(id: u64, label: RecipeLabel) -> TestResult<ViewerTab> {
    Ok(ViewerTab {
        details: Some(gtl_wire::viewer::ViewerTabDetails {
            repository: Some(gtl_models::paths::RepositoryRoot::try_new(
                "//fixture.invalid/repositories/repos/git-tools".into(),
            )?),
            comparison: label.clone(),
            range: Some(gtl_models::diffs::PinnedRange {
                base: gtl_models::diffs::CommitId::try_from("a".repeat(40))?,
                head: gtl_models::diffs::CommitId::try_from("b".repeat(40))?,
            }),
        }),
        custom_name: None,
        pinned: false,
        id: ViewerTabId::try_new(id)?,
        label,
        live: true,
        state: ViewerTabState::Ready,
    })
}

#[test]
fn shell_codec_round_trips_the_process_neutral_contract() -> TestResult {
    let labels = every_recipe_label()?;
    let shell = ViewerShell {
        version: ViewerVersion::new(4),
        focus_request_version: Some(ViewerVersion::new(3)),
        tabs: labels
            .iter()
            .cloned()
            .zip(7..)
            .map(|(label, id)| tab(id, label))
            .collect::<TestResult<_>>()?,
        active: ViewerActiveState::Empty,
        preferences: ViewerPreferences {
            copy_with_line_context: true,
            diff_files_sort: gtl_models::settings::DiffFilesSort::Changes,
            accessibility: gtl_models::settings::ViewerAccessibility::default(),
            language: gtl_models::settings::ViewerLanguage::PtBr,
            date_format: gtl_models::settings::ViewerDateFormat::Relative,
            tour_visibility: gtl_models::settings::ViewerTourVisibility::default(),
            sidebars: gtl_models::viewer::ViewerSidebarVisibility::default(),
            theme: ViewerTheme::Dark,
            render_options: gtl_wire::viewer::ViewerRenderOptions {
                wrap_lines: true,
                layout: ViewerDiffLayout::Split,
                density: ViewerDiffDensity::Full,
            },
            keybindings: ViewerKeybindings::try_from_overrides(
                ViewerKeybindingPlatform::Linux,
                |action| match action {
                    ViewerKeybindingAction::SearchFiles => Some("alt+p".parse().unwrap()),
                    ViewerKeybindingAction::SearchTextInAllFiles => {
                        Some("ctrl+shift+f".parse().unwrap())
                    }
                    ViewerKeybindingAction::PushDiff => Some("alt+enter".parse().unwrap()),
                    ViewerKeybindingAction::ToggleFilesSidebar
                    | ViewerKeybindingAction::ToggleCommitsSidebar => {
                        Some(ViewerKeybindings::default()[action])
                    }
                    _ => None,
                },
            )
            .unwrap(),
        },
        feedback: Some(ViewerFeedback::SnapshotRecipesSkipped { labels }),
    };

    let encoded = encode_viewer_shell(shell.clone())?;
    let decoded = decode_get_viewer_shell_response(v1::GetViewerShellResponse {
        shell: Some(encoded),
    })?;

    assert_eq!(decoded, shell);
    Ok(())
}

fn encoded_pending_shell() -> TestResult<v1::ViewerShell> {
    let shell = ViewerShell {
        version: ViewerVersion::new(1),
        focus_request_version: None,
        tabs: vec![tab(
            7,
            changes_label(RecipeLabelChanges::LastCommits {
                count: NonZeroU32::MIN,
            })?,
        )?],
        active: ViewerActiveState::Empty,
        preferences: ViewerPreferences {
            copy_with_line_context: false,
            diff_files_sort: gtl_models::settings::DiffFilesSort::Path,
            accessibility: gtl_models::settings::ViewerAccessibility::default(),
            language: gtl_models::settings::ViewerLanguage::default(),
            date_format: gtl_models::settings::ViewerDateFormat::default(),
            tour_visibility: gtl_models::settings::ViewerTourVisibility::default(),
            sidebars: gtl_models::viewer::ViewerSidebarVisibility::default(),
            theme: ViewerTheme::Dark,
            render_options: gtl_wire::viewer::ViewerRenderOptions {
                wrap_lines: false,
                layout: ViewerDiffLayout::Unified,
                density: ViewerDiffDensity::Compact,
            },
            keybindings: ViewerKeybindings::default(),
        },
        feedback: None,
    };
    Ok(encode_viewer_shell(shell)?)
}

#[test]
fn shell_push_keybinding_defaults_when_absent_and_rejects_invalid_overrides() -> TestResult {
    let encoded = encoded_pending_shell()?;
    let decode = |push_diff| {
        let mut shell = encoded.clone();
        shell
            .preferences
            .as_mut()
            .unwrap()
            .keybindings
            .as_mut()
            .unwrap()
            .push_diff = push_diff;
        decode_get_viewer_shell_response(v1::GetViewerShellResponse { shell: Some(shell) })
    };
    let shell = decode(None)?;
    assert_eq!(
        shell.preferences.keybindings[ViewerKeybindingAction::PushDiff].to_string(),
        "ctrl+enter"
    );
    for value in ["", "cmd+enter", "ctrl+p"] {
        assert_eq!(
            decode(Some(value.to_owned())),
            Err(ViewerCodecError::InvalidMessage)
        );
    }
    Ok(())
}

#[test]
fn tab_details_decoding_rejects_invalid_sources_and_ranges() -> TestResult {
    let encoded = encoded_pending_shell()?;
    let decode_with_details = |details: v1::ViewerTabDetails| {
        let mut shell = encoded.clone();
        shell.tabs[0].details = Some(details);
        decode_get_viewer_shell_response(v1::GetViewerShellResponse { shell: Some(shell) })
    };
    let details = encoded.tabs[0]
        .details
        .clone()
        .ok_or("missing fixture details")?;
    let mut invalid = details.clone();
    invalid.repository = Some("relative/repo".to_owned());
    assert_eq!(
        decode_with_details(invalid),
        Err(ViewerCodecError::InvalidMessage)
    );
    let mut invalid = details.clone();
    invalid.comparison = None;
    assert_eq!(
        decode_with_details(invalid),
        Err(ViewerCodecError::InvalidMessage)
    );
    let mut invalid = details;
    invalid.range = Some(v1::ViewerTabRange {
        base: "invalid".to_owned(),
        head: "b".repeat(40),
    });
    assert_eq!(
        decode_with_details(invalid),
        Err(ViewerCodecError::InvalidMessage)
    );
    Ok(())
}

#[test]
fn shell_decoding_rejects_missing_or_invalid_recipe_label_parts() -> TestResult {
    let encoded = encoded_pending_shell()?;
    let mut empty_feedback = encoded.clone();
    empty_feedback.feedback = Some(v1::ViewerFeedback {
        kind: v1::ViewerFeedbackKind::SnapshotRecipesSkipped as i32,
        recipe_labels: Vec::new(),
    });
    assert_eq!(
        decode_get_viewer_shell_response(v1::GetViewerShellResponse {
            shell: Some(empty_feedback),
        }),
        Err(ViewerCodecError::InvalidMessage),
        "skipped feedback names at least one snapshot"
    );
    let decode_with_label = |label: Option<v1::ViewerRecipeLabel>| {
        let mut shell = encoded.clone();
        shell.tabs[0].recipe_label = label;
        decode_get_viewer_shell_response(v1::GetViewerShellResponse { shell: Some(shell) })
    };
    let changes = |changes| v1::ViewerRecipeLabel {
        label: Some(v1::viewer_recipe_label::Label::Changes(
            v1::ViewerRecipeChangesLabel {
                repository: "git-tools".to_owned(),
                changes,
            },
        )),
    };

    assert!(decode_with_label(encoded.tabs[0].recipe_label.clone()).is_ok());
    for label in [
        None,
        Some(v1::ViewerRecipeLabel { label: None }),
        Some(v1::ViewerRecipeLabel {
            label: Some(v1::viewer_recipe_label::Label::Name(String::new())),
        }),
        Some(changes(None)),
        Some(changes(Some(
            v1::viewer_recipe_changes_label::Changes::LastCommitCount(0),
        ))),
        Some(changes(Some(
            v1::viewer_recipe_changes_label::Changes::Merge(v1::ViewerRecipeMergeLabel {
                branch: "feature".to_owned(),
                upstream: " ".to_owned(),
            }),
        ))),
    ] {
        assert_eq!(
            decode_with_label(label.clone()),
            Err(ViewerCodecError::InvalidMessage),
            "{label:?}"
        );
    }
    Ok(())
}

fn raw_active_view() -> TestResult<v1::ViewerActiveView> {
    Ok(v1::ViewerActiveView {
        modified_files: false,
        source: v1::ViewerViewSource::Repository as i32,
        row_source: v1::ViewerRowSourceState::Ready as i32,
        identity: Some(encode_viewer_view_identity(viewer_identity()?)),
        content_id: Some(vec![42; 32]),
        view_title: Some(v1::ViewerDiffViewTitle {
            title: Some(v1::viewer_diff_view_title::Title::Diff(v1::Empty {})),
        }),
        commit_count: 17,
        command: Some(v1::ViewerCommandLine::default()),
        commit_selection: Some(v1::ViewerCommitSelection {
            state: v1::ViewerCommitSelectionState::None as i32,
            ..Default::default()
        }),
        footer: Some(v1::ViewerFooter::default()),
        ..Default::default()
    })
}

fn encoded_ready_shell(active: v1::ViewerActiveView) -> TestResult<v1::ViewerShell> {
    let shell = ViewerShell {
        version: ViewerVersion::new(1),
        focus_request_version: None,
        tabs: Vec::new(),
        active: ViewerActiveState::Empty,
        preferences: ViewerPreferences {
            copy_with_line_context: true,
            diff_files_sort: gtl_models::settings::DiffFilesSort::Changes,
            accessibility: gtl_models::settings::ViewerAccessibility::default(),
            language: gtl_models::settings::ViewerLanguage::PtBr,
            date_format: gtl_models::settings::ViewerDateFormat::Relative,
            tour_visibility: gtl_models::settings::ViewerTourVisibility::default(),
            sidebars: gtl_models::viewer::ViewerSidebarVisibility::default(),
            theme: ViewerTheme::Dark,
            render_options: viewer_identity()?.render_options,
            keybindings: ViewerKeybindings::default(),
        },
        feedback: None,
    };
    let mut encoded = encode_viewer_shell(shell)?;
    encoded.active = Some(v1::ViewerActiveState {
        state: Some(v1::viewer_active_state::State::Ready(Box::new(
            v1::ViewerReadyState { view: Some(active) },
        ))),
    });
    Ok(encoded)
}

#[test]
fn active_view_titles_round_trip_and_reject_invalid_parts() -> TestResult {
    use v1::viewer_diff_view_title::Title;

    let decode_title =
        |title: Option<Title>| -> TestResult<Result<DiffViewTitle, ViewerCodecError>> {
            let shell = encoded_ready_shell(v1::ViewerActiveView {
                view_title: Some(v1::ViewerDiffViewTitle { title }),
                ..raw_active_view()?
            })?;
            Ok(
                decode_get_viewer_shell_response(v1::GetViewerShellResponse { shell: Some(shell) })
                    .map(|shell| match shell.active {
                        ViewerActiveState::Ready { view } => Some(view.title),
                        _ => None,
                    })
                    .and_then(|title| title.ok_or(ViewerCodecError::InvalidMessage)),
            )
        };
    let commit_id = "abcdef0123456789abcdef0123456789abcdef01";

    assert_eq!(
        decode_title(Some(Title::Diff(v1::Empty {})))?,
        Ok(DiffViewTitle::Diff)
    );
    assert_eq!(
        decode_title(Some(Title::MergeDiff(v1::Empty {})))?,
        Ok(DiffViewTitle::MergeDiff)
    );
    assert_eq!(
        decode_title(Some(Title::CommitId(commit_id.to_owned())))?,
        Ok(DiffViewTitle::Commit {
            id: CommitId::try_from(commit_id)?,
        })
    );
    assert_eq!(
        decode_title(Some(Title::Name("Release review".to_owned())))?,
        Ok(DiffViewTitle::Named {
            name: ProjectName::try_new("Release review")?,
        })
    );
    for title in [
        None,
        Some(Title::CommitId("abc1234".to_owned())),
        Some(Title::Name(String::new())),
    ] {
        assert_eq!(
            decode_title(title.clone())?,
            Err(ViewerCodecError::InvalidMessage),
            "{title:?}"
        );
    }
    Ok(())
}

#[test]
fn file_review_metadata_round_trips_and_rejects_another_file_or_repository() -> TestResult {
    let root = if cfg!(windows) { "C:/repo" } else { "/repo" };
    let mut active = raw_active_view()?;
    active.files.push(v1::ViewerFileSummary {
        review_comments: Vec::new(),
        id: "file-0".into(),
        path: "src/a.rs".into(),
        absolute_path: Some(format!("{root}/src/a.rs")),
        status: v1::ViewerFileStatus::Modified as i32,
        review: Some(v1::DiffFileReview {
            reference: Some(v1::DiffFileReviewReference {
                scope: Some(v1::diff_file_review_reference::Scope::RepositoryRoot(
                    root.into(),
                )),
                file_path: "src/a.rs".into(),
                content_id: vec![3; 32],
            }),
            reviewed: true,
        }),
        ..Default::default()
    });
    let encoded = encoded_ready_shell(active.clone())?;
    let decoded = decode_get_viewer_shell_response(v1::GetViewerShellResponse {
        shell: Some(encoded.clone()),
    })?;
    assert_eq!(encode_viewer_shell(decoded)?, encoded);
    for (repository, path) in [
        (format!("{root}/other"), "src/a.rs"),
        (root.into(), "src/b.rs"),
    ] {
        let mut invalid = active.clone();
        invalid.files[0].review = Some(v1::DiffFileReview {
            reference: Some(v1::DiffFileReviewReference {
                scope: Some(v1::diff_file_review_reference::Scope::RepositoryRoot(
                    repository,
                )),
                file_path: path.into(),
                content_id: vec![3; 32],
            }),
            reviewed: true,
        });
        assert_eq!(
            decode_get_viewer_shell_response(v1::GetViewerShellResponse {
                shell: Some(encoded_ready_shell(invalid)?),
            }),
            Err(ViewerCodecError::InvalidMessage)
        );
    }
    Ok(())
}

#[test]
fn ready_shell_metadata_survives_protobuf_and_rejects_invalid_content_ids()
-> Result<(), Box<dyn std::error::Error>> {
    use prost::Message as _;
    let active = raw_active_view()?;
    let encoded = encoded_ready_shell(active.clone())?;
    let bytes = encoded.encode_to_vec();
    let decoded = decode_get_viewer_shell_response(v1::GetViewerShellResponse {
        shell: Some(v1::ViewerShell::decode(bytes.as_slice()).unwrap()),
    })
    .unwrap();
    let ViewerActiveState::Ready { view } = &decoded.active else {
        return Err("expected a ready view".into());
    };
    assert_eq!(
        view.content_id,
        viewer::ViewerRowContentId::from_digest([42; 32])
    );
    assert_eq!(view.commit_count, 17);
    assert_eq!(
        view.commits,
        Vec::<gtl_wire::viewer::ViewerCommitSummary>::new()
    );
    assert_eq!(encode_viewer_shell(decoded).unwrap(), encoded);
    for content_id in [None, Some(vec![]), Some(vec![42; 31]), Some(vec![42; 33])] {
        let mut invalid = encoded.clone();
        invalid.active = Some(v1::ViewerActiveState {
            state: Some(v1::viewer_active_state::State::Ready(Box::new(
                v1::ViewerReadyState {
                    view: Some(v1::ViewerActiveView {
                        modified_files: false,
                        row_source: v1::ViewerRowSourceState::Ready as i32,
                        content_id,
                        ..active.clone()
                    }),
                },
            ))),
        });
        assert_eq!(
            decode_get_viewer_shell_response(v1::GetViewerShellResponse {
                shell: Some(invalid)
            }),
            Err(ViewerCodecError::InvalidMessage)
        );
    }
    Ok(())
}

#[test]
fn shell_codec_rejects_invalid_or_conflicting_keybindings() {
    for (search_files, search_text_in_all_files) in [("Shift+P", "Ctrl+F"), ("Ctrl+F", "ctrl+f")] {
        let response = v1::GetViewerShellResponse {
            shell: Some(v1::ViewerShell {
                version: 1,
                focus_request_version: None,
                tabs: Vec::new(),
                active: Some(v1::ViewerActiveState {
                    state: Some(v1::viewer_active_state::State::Empty(v1::Empty {})),
                }),
                preferences: Some(v1::ViewerPreferences {
                    copy_with_line_context: Some(true),
                    diff_files_sort: v1::DiffFilesSort::Path as i32,
                    language: v1::ViewerLanguage::EnUs as i32,
                    date_format: v1::ViewerDateFormat::Iso as i32,
                    tour_visibility: Some(v1::ViewerTourVisibility::HideWhenSeen as i32),
                    accessibility: Some(v1::ViewerAccessibility {
                        ui_scale_percent: 100,
                        reduce_motion: false,
                    }),
                    sidebars: Some(v1::ViewerSidebarVisibility {
                        files: true,
                        commits: true,
                    }),
                    theme: v1::ViewerTheme::Dark as i32,
                    render_options: Some(v1::ViewerRenderOptions {
                        wrap_lines: false,
                        layout: v1::ViewerDiffLayout::Unified as i32,
                        density: v1::ViewerDiffDensity::Compact as i32,
                    }),
                    keybindings: Some(v1::ViewerKeybindings {
                        toggle_file_reviewed: None,
                        next_comment: None,
                        previous_comment: None,
                        next_tab: None,
                        previous_tab: None,
                        close_tab: None,
                        pin_tab: None,
                        close_other_tabs: None,
                        push_diff: None,
                        toggle_files_sidebar: "ctrl+b".to_owned(),
                        toggle_commits_sidebar: "ctrl+alt+b".to_owned(),
                        platform: v1::ViewerKeybindingPlatform::Linux as i32,
                        search_files: search_files.to_owned(),
                        search_text_in_all_files: search_text_in_all_files.to_owned(),
                    }),
                }),
                feedback: None,
            }),
        };

        assert_eq!(
            decode_get_viewer_shell_response(response),
            Err(ViewerCodecError::InvalidMessage)
        );
    }
}

#[test]
fn streamed_row_codec_round_trips_utf8_span_boundaries() {
    let identity = viewer::ViewerViewIdentity {
        tab_id: ViewerTabId::try_new(7).unwrap(),
        range_generation: ViewerRangeGeneration::new(3),
        selection_generation: ViewerSelectionGeneration::new(2),
        render_options: gtl_wire::viewer::ViewerRenderOptions {
            wrap_lines: false,
            layout: ViewerDiffLayout::Unified,
            density: ViewerDiffDensity::Compact,
        },
    };
    let file = ViewerDiffFileId::for_index(0);
    let row = viewer::ViewerUnifiedRow::Added(ViewerUnifiedSourceRow {
        old_line_number: None,
        new_line_number: Some(42),
        code: viewer::ViewerCodeLine {
            text: "let café = 42;".into(),
            spans: vec![
                ViewerCodeSpan {
                    byte_start: 0,
                    byte_end: 3,
                    syntax_class: Some(ViewerSyntaxClass::Keyword),
                    changed: false,
                },
                ViewerCodeSpan {
                    byte_start: 3,
                    byte_end: 15,
                    syntax_class: None,
                    changed: true,
                },
            ],
            omitted_character_count: None,
        },
    });
    let encoded = encode_viewer_unified_row(row.clone()).unwrap();
    let decoded = decode_stream_viewer_rows_response(v1::StreamViewerRowsResponse {
        identity: Some(encode_viewer_view_identity(identity)),
        sequence: 9,
        event: Some(stream_viewer_rows_response::Event::UnifiedRows(
            v1::ViewerUnifiedRows {
                start_row: 0,
                file_id: file.as_str().to_owned(),
                rows: vec![encoded],
            },
        )),
    })
    .unwrap();

    assert_eq!(decoded.identity, identity);
    assert_eq!(decoded.sequence, 9);
    assert_eq!(
        decoded.event,
        ViewerRowEvent::UnifiedRows {
            start_row: 0,
            file,
            rows: vec![row],
        }
    );
}

#[test]
fn viewer_file_search_codec_round_trips_identity_query_and_matches()
-> Result<(), Box<dyn std::error::Error>> {
    let identity = viewer_identity()?;
    let request = SearchViewerFiles {
        identity,
        query: "src/render".into(),
    };
    let result = ViewerFileSearchResult {
        identity,
        files: vec![
            ViewerDiffFileId::for_index(2),
            ViewerDiffFileId::for_index(7),
        ],
    };

    assert_eq!(
        decode_search_viewer_files_request(encode_search_viewer_files_request(request.clone()))
            .unwrap(),
        request
    );
    assert_eq!(
        decode_search_viewer_files_response(encode_search_viewer_files_response(result.clone()))
            .unwrap(),
        result
    );
    Ok(())
}

#[test]
fn viewer_diff_search_codec_round_trips_scope_direction_anchor_and_result()
-> Result<(), Box<dyn std::error::Error>> {
    let identity = viewer_identity()?;
    let found = ViewerDiffSearchMatch {
        file: ViewerDiffFileId::for_index(3),
        row_index: 42,
    };
    let files = vec![
        ViewerDiffFileId::for_index(3),
        ViewerDiffFileId::for_index(1),
    ];
    let request = FindViewerDiff {
        identity,
        files: files.clone(),
        query: "needle".into(),
        direction: ViewerDiffSearchDirection::Backward,
        anchor: Some(found.clone()),
    };
    let result = ViewerDiffSearchResult {
        identity,
        total_matches: 9,
        active_match: Some(found),
        wrapped: true,
        matched_files: files,
    };

    assert_eq!(
        decode_find_viewer_diff_request(encode_find_viewer_diff_request(request.clone())).unwrap(),
        request
    );
    assert_eq!(
        decode_find_viewer_diff_response(encode_find_viewer_diff_response(&result)).unwrap(),
        result
    );
    Ok(())
}

#[test]
fn changes_since_request_round_trips_and_names_malformed_times()
-> Result<(), Box<dyn std::error::Error>> {
    let request = SetViewerChangesSince {
        tab_id: ViewerTabId::try_new(7)?,
        changes_since: Some(MachineTimestamp::try_from("2026-09-27T17:00:00-03:00")?),
    };
    let cleared = SetViewerChangesSince {
        changes_since: None,
        ..request.clone()
    };
    for request in [request.clone(), cleared] {
        assert_eq!(
            decode_set_viewer_changes_since_request(encode_set_viewer_changes_since_request(
                request.clone()
            ))?,
            request
        );
    }

    let mut malformed = encode_set_viewer_changes_since_request(request);
    malformed.changes_since = Some("yesterday".to_owned());
    assert_eq!(
        decode_set_viewer_changes_since_request(malformed)
            .unwrap_err()
            .field(),
        Some("changes_since")
    );
    Ok(())
}

fn viewer_identity() -> Result<viewer::ViewerViewIdentity, Box<dyn std::error::Error>> {
    Ok(viewer::ViewerViewIdentity {
        tab_id: ViewerTabId::try_new(7)?,
        range_generation: ViewerRangeGeneration::new(3),
        selection_generation: ViewerSelectionGeneration::new(2),
        render_options: viewer::ViewerRenderOptions {
            wrap_lines: false,
            layout: ViewerDiffLayout::Unified,
            density: ViewerDiffDensity::Compact,
        },
    })
}

#[test]
fn streamed_row_codec_rejects_invalid_handwritten_span_ranges() {
    for spans in [
        vec![ViewerCodeSpan {
            byte_start: 1,
            byte_end: 5,
            syntax_class: None,
            changed: false,
        }],
        vec![ViewerCodeSpan {
            byte_start: 0,
            byte_end: 4,
            syntax_class: None,
            changed: false,
        }],
    ] {
        let row = viewer::ViewerUnifiedRow::Added(ViewerUnifiedSourceRow {
            old_line_number: None,
            new_line_number: Some(1),
            code: viewer::ViewerCodeLine {
                text: "café".into(),
                spans,
                omitted_character_count: None,
            },
        });

        assert_eq!(
            encode_viewer_unified_row(row),
            Err(ViewerCodecError::Unrepresentable)
        );
    }
}

#[test]
fn missing_required_shell_is_an_invalid_message() {
    assert_eq!(
        decode_get_viewer_shell_response(v1::GetViewerShellResponse { shell: None }),
        Err(ViewerCodecError::InvalidMessage)
    );
}

#[test]
fn move_tab_codec_preserves_identity_and_rejects_unspecified_placement() {
    let request = MoveViewerTab {
        tab_id: ViewerTabId::try_new(3).unwrap(),
        target_tab_id: ViewerTabId::try_new(7).unwrap(),
        placement: ViewerTabPlacement::After,
    };
    let encoded = encode_move_viewer_tab_request(request);

    assert_eq!(encoded.tab_id, 3);
    assert_eq!(encoded.target_tab_id, 7);
    assert_eq!(encoded.placement, v1::ViewerTabPlacement::After as i32);
    assert_eq!(decode_move_viewer_tab_request(encoded), Ok(request));
    assert_eq!(
        decode_move_viewer_tab_request(v1::MoveViewerTabRequest {
            tab_id: 3,
            target_tab_id: 7,
            placement: v1::ViewerTabPlacement::Unspecified as i32,
        }),
        Err(ViewerCodecError::InvalidMessage)
    );
}

#[test]
fn history_page_codec_round_trips_navigation_and_identity() {
    let page = ViewerHistoryPage {
        projects: Vec::new(),
        entries: vec![ViewerHistoryEntry {
            id: RenderHistoryId::try_new(11).unwrap(),
            label: changes_label(RecipeLabelChanges::UnpushedCommits {
                count: CommitCount::new(2),
            })
            .unwrap(),
            repository_name: ProjectName::try_new("git-tools").unwrap(),
            kind: ViewerRecipeKind::Diff,
            range_label: "origin/main..HEAD".into(),
            rendered_at: MachineTimestamp::try_from("2026-08-25T12:00:00Z").unwrap(),
        }],
        total_count: HistoryRenderCount::new(4),
        position: HistoryPagePosition::Page(
            HistoryPage::new(
                HistoryPageNumber::try_new(2).unwrap(),
                HistoryPageCount::try_new(4).unwrap(),
            )
            .unwrap(),
        ),
        has_newer: true,
        has_older: true,
    };

    let encoded = encode_list_viewer_history_response(page.clone()).unwrap();
    let decoded = decode_list_viewer_history_response(encoded).unwrap();

    assert_eq!(decoded, page);
}

fn effective_settings() -> TestResult<ViewerUserSettings> {
    use gtl_models::tui_keybindings::{TuiChords, TuiKeybindingAction, TuiKeybindings};

    let tui_keybindings = TuiKeybindings::try_from_overrides([
        (
            TuiKeybindingAction::MoveDown,
            TuiChords::parse_all(["x", "alt+Down"])?,
        ),
        (TuiKeybindingAction::Push, TuiChords::default()),
    ])?;
    Ok(ViewerUserSettings {
        keybindings: gtl_models::viewer::ViewerKeybindings::default(),
        tui_keybindings,
        tui_preferences: gtl_models::settings::TuiPreferences {
            wrap_lines: false,
            full_context: true,
            files_sort: gtl_models::settings::DiffFilesSort::Changes,
        },
        accessibility: gtl_models::settings::ViewerAccessibility {
            ui_scale_percent: gtl_models::settings::ViewerScalePercent::try_new(200)?,
            reduce_motion: true,
        },
        language: gtl_models::settings::ViewerLanguage::PtBr,
        date_format: gtl_models::settings::ViewerDateFormat::MonthFirst,
        tour_visibility: gtl_models::settings::ViewerTourVisibility::default(),
        revision: gtl_models::settings::UserSettingsRevision::from_digest([0x22; 32]),
        focus_window_on_diff: true,
        copy_with_line_context: false,
        diff_files_sort: gtl_models::settings::DiffFilesSort::Changes,
        sidebars: gtl_models::viewer::ViewerSidebarVisibility {
            files: false,
            commits: true,
        },
        projects_sort: gtl_models::settings::ProjectsSort::BranchDescending,
        projects_page_size: gtl_models::settings::ProjectsPageSize::default(),
        configuration_path: Some("/home/dev/.config/git-tools.toml".into()),
        configured_theme: Some(ViewerTheme::Carbon),
        effective_theme: ViewerTheme::Carbon,
        render_options: gtl_wire::viewer::ViewerRenderOptions {
            wrap_lines: false,
            layout: ViewerDiffLayout::Split,
            density: ViewerDiffDensity::Full,
        },
        viewer_push_no_confirmation_projects: Vec::new(),
        push_confirmation: gtl_models::settings::PushConfirmationPreferences::default(),
    })
}

#[test]
fn settings_codec_round_trips_effective_values() -> TestResult {
    let settings = effective_settings()?;

    for focus_window_on_diff in [true, false] {
        let settings = ViewerUserSettings {
            keybindings: gtl_models::viewer::ViewerKeybindings::default(),
            focus_window_on_diff,
            push_confirmation: gtl_models::settings::PushConfirmationPreferences {
                viewer_required: focus_window_on_diff,
                tui_required: !focus_window_on_diff,
                ..settings.push_confirmation
            },
            ..settings.clone()
        };
        let mut encoded = encode_get_viewer_settings_response(settings.clone());
        let decoded = decode_get_viewer_settings_response(encoded.clone()).unwrap();
        assert_eq!(decoded, settings);
        encoded.focus_window_on_diff = None;
        assert!(decode_get_viewer_settings_response(encoded).is_err());
    }

    let mut missing_copy_setting = encode_get_viewer_settings_response(settings.clone());
    missing_copy_setting.copy_with_line_context = None;
    assert!(decode_get_viewer_settings_response(missing_copy_setting).is_err());

    let mut missing_viewer_push_setting = encode_get_viewer_settings_response(settings.clone());
    missing_viewer_push_setting.viewer_push_confirmation_required = None;
    assert!(decode_get_viewer_settings_response(missing_viewer_push_setting).is_err());

    let mut missing_tui_push_setting = encode_get_viewer_settings_response(settings.clone());
    missing_tui_push_setting.tui_push_confirmation_required = None;
    assert!(decode_get_viewer_settings_response(missing_tui_push_setting).is_err());

    let mut unspecified_files_sort = encode_get_viewer_settings_response(settings.clone());
    unspecified_files_sort.diff_files_sort = v1::DiffFilesSort::Unspecified as i32;
    assert!(decode_get_viewer_settings_response(unspecified_files_sort).is_err());

    let mut missing_tui_keybindings = encode_get_viewer_settings_response(settings.clone());
    missing_tui_keybindings.tui_keybindings = None;
    assert!(decode_get_viewer_settings_response(missing_tui_keybindings).is_err());

    let mut conflicting_tui_keybindings = encode_get_viewer_settings_response(settings.clone());
    let bindings = &mut conflicting_tui_keybindings
        .tui_keybindings
        .as_mut()
        .unwrap()
        .bindings;
    let search = bindings
        .iter_mut()
        .find(|binding| binding.action == "search")
        .unwrap();
    search.chords = vec!["w".into()];
    assert!(decode_get_viewer_settings_response(conflicting_tui_keybindings.clone()).is_err());
    conflicting_tui_keybindings
        .tui_keybindings
        .as_mut()
        .unwrap()
        .bindings
        .retain(|binding| binding.action != "search");
    assert!(decode_get_viewer_settings_response(conflicting_tui_keybindings).is_err());

    let mut malformed_revision = encode_get_viewer_settings_response(settings);
    malformed_revision.revision = "AA".repeat(32);
    assert!(decode_get_viewer_settings_response(malformed_revision).is_err());
    Ok(())
}

#[test]
fn settings_codec_requires_complete_tui_preferences() -> TestResult {
    let settings = effective_settings()?;
    let encoded = encode_get_viewer_settings_response(settings.clone());
    assert_eq!(
        decode_get_viewer_settings_response(encoded.clone())
            .unwrap()
            .tui_preferences,
        settings.tui_preferences
    );

    let mut missing_preferences = encoded.clone();
    missing_preferences.tui_preferences = None;
    assert!(decode_get_viewer_settings_response(missing_preferences).is_err());

    let mut unspecified_files_sort = encoded;
    unspecified_files_sort
        .tui_preferences
        .as_mut()
        .unwrap()
        .files_sort = v1::DiffFilesSort::Unspecified as i32;
    assert!(decode_get_viewer_settings_response(unspecified_files_sort).is_err());
    Ok(())
}

#[test]
fn edit_settings_codec_preserves_unchanged_clear_false_and_empty_updates() {
    let request = EditSettingsRequest {
        keybindings: FieldUpdate::Unchanged,
        ui_scale_percent: FieldUpdate::Update(
            gtl_models::settings::ViewerScalePercent::try_new(300).unwrap(),
        ),
        reduce_motion: FieldUpdate::Update(true),
        language: FieldUpdate::Update(gtl_models::settings::ViewerLanguage::PtBr),
        date_format: FieldUpdate::Clear,
        tour_visibility: FieldUpdate::Clear,
        expected_revision: Some(gtl_models::settings::UserSettingsRevision::from_digest(
            [0x33; 32],
        )),
        focus_window_on_diff: FieldUpdate::Update(false),
        copy_with_line_context: FieldUpdate::Update(false),
        diff_files_sort: FieldUpdate::Update(gtl_models::settings::DiffFilesSort::Changes),
        files_sidebar_visible: FieldUpdate::Update(false),
        commits_sidebar_visible: FieldUpdate::Clear,
        wrap_lines: FieldUpdate::Update(true),
        projects_sort: FieldUpdate::Update(gtl_models::settings::ProjectsSort::NameDescending),
        projects_page_size: FieldUpdate::Update(
            gtl_models::settings::ProjectsPageSize::try_new(30).unwrap(),
        ),
        theme: FieldUpdate::Clear,
        layout: FieldUpdate::Unchanged,
        density: FieldUpdate::Update(ViewerDiffDensity::Compact),
        viewer_push_no_confirmation_projects: FieldUpdate::Unchanged,
        push_confirmation_required: FieldUpdate::Update(false),
        viewer_push_confirmation_required: FieldUpdate::Update(false),
        tui_push_confirmation_required: FieldUpdate::Update(false),
        tui_wrap_lines: FieldUpdate::Update(true),
        tui_full_context: FieldUpdate::Unchanged,
        tui_files_sort: FieldUpdate::Update(gtl_models::settings::DiffFilesSort::Changes),
    };

    for wrap_lines in [
        FieldUpdate::Unchanged,
        FieldUpdate::Clear,
        FieldUpdate::Update(false),
        FieldUpdate::Update(true),
    ] {
        let request = EditSettingsRequest {
            reduce_motion: wrap_lines.clone(),
            focus_window_on_diff: wrap_lines.clone(),
            files_sidebar_visible: wrap_lines.clone(),
            commits_sidebar_visible: wrap_lines.clone(),
            copy_with_line_context: wrap_lines.clone(),
            viewer_push_confirmation_required: wrap_lines.clone(),
            tui_push_confirmation_required: wrap_lines.clone(),
            tui_wrap_lines: wrap_lines.clone(),
            tui_full_context: wrap_lines.clone(),
            wrap_lines,
            ..request.clone()
        };
        assert_eq!(
            decode_edit_settings_request(encode_edit_settings_request(&request)).unwrap(),
            request
        );
    }

    for diff_files_sort in [
        FieldUpdate::Unchanged,
        FieldUpdate::Clear,
        FieldUpdate::Update(gtl_models::settings::DiffFilesSort::Path),
    ] {
        let request = EditSettingsRequest {
            tui_files_sort: diff_files_sort.clone(),
            diff_files_sort,
            ..request.clone()
        };
        assert_eq!(
            decode_edit_settings_request(encode_edit_settings_request(&request)).unwrap(),
            request
        );
    }

    for date_format in gtl_models::settings::ViewerDateFormat::ALL {
        let request = EditSettingsRequest {
            date_format: FieldUpdate::Update(*date_format),
            ..request.clone()
        };
        assert_eq!(
            decode_edit_settings_request(encode_edit_settings_request(&request)).unwrap(),
            request
        );
    }

    let mut malformed_revision = encode_edit_settings_request(&request);
    malformed_revision.expected_revision = Some("not-a-revision".to_owned());
    assert_eq!(
        decode_edit_settings_request(malformed_revision),
        Err(ViewerCodecError::InvalidField {
            field: "expected_revision"
        })
    );
}

#[test]
fn project_contracts_preserve_status_and_reject_invalid_open_requests() {
    use gtl_models::paths::RepositoryRoot;
    use gtl_wire::{
        proto::viewer::projects,
        viewer::projects::{OpenViewerProject, ViewerProject, ViewerProjectPage},
    };
    let project = ViewerProject {
        favorite: true,
        comparison_branch: gtl_models::projects::comparison::ComparisonBranch::default(),
        id: "ALP".try_into().unwrap(),
        path: RepositoryRoot::try_new("//fixture.invalid/repositories/repos/alpha".into()).unwrap(),
        name: ProjectName::try_new("Alpha").unwrap(),
        status: gtl_models::projects::catalogue::ProjectStatus::Paused,
    };
    let response = v1::ListViewerProjectsResponse {
        projects: vec![projects::encode_project(&project)],
        total: 1,
        count_before: 0,
        scoped: false,
    };
    assert_eq!(
        projects::decode_projects(response).unwrap(),
        ViewerProjectPage::try_new(vec![project.clone()], 1, 0).unwrap()
    );
    let request = OpenViewerProject {
        path: project.path.clone(),
    };
    assert_eq!(
        projects::decode_open(projects::encode_open(&request)).unwrap(),
        request
    );
    assert!(
        projects::decode_open(v1::OpenViewerProjectRequest {
            path: "relative".into(),
        })
        .is_err()
    );
    assert!(
        projects::decode_projects(v1::ListViewerProjectsResponse {
            projects: vec![v1::ViewerProject {
                favorite: false,
                comparison_branch: "main".to_owned(),
                id: "invalid".into(),
                name: "Alpha".into(),
                path: "//fixture.invalid/repositories/repos/alpha".into(),
                project_status: v1::ProjectStatus::Active.into(),
            }],
            total: 1,
            count_before: 0,
            scoped: false,
        })
        .is_err()
    );
    assert!(projects::decode_open_response(v1::OpenViewerProjectResponse { tab_id: 0 }).is_err());
}

#[test]
fn project_statuses_round_trip_through_grpc_and_desktop_json() {
    use gtl_models::repository::{
        PathCount,
        status::{RepositoryStatus, StatusChanges, StatusHead, StatusUpstream},
    };
    use gtl_wire::{
        proto::viewer::projects,
        viewer::projects::{ViewerProjectBranchComparison, ViewerProjectStatus},
    };
    for status in [
        RepositoryStatus::Absent,
        RepositoryStatus::Present {
            head: StatusHead::Unavailable,
            changes: StatusChanges::Unavailable,
        },
        RepositoryStatus::Present {
            head: StatusHead::Detached,
            changes: StatusChanges::Clean,
        },
        RepositoryStatus::Present {
            head: StatusHead::Branch {
                name: "main".try_into().unwrap(),
                upstream: StatusUpstream::Missing,
            },
            changes: StatusChanges::from_counts(PathCount::new(2), PathCount::new(3)),
        },
        RepositoryStatus::Present {
            head: StatusHead::Branch {
                name: "feature".try_into().unwrap(),
                upstream: StatusUpstream::Tracking {
                    reference: "origin/main".try_into().unwrap(),
                    ahead: gtl_models::git::CommitCount::new(4),
                },
            },
            changes: StatusChanges::Clean,
        },
    ] {
        let project = ViewerProjectStatus {
            comparison_branch: gtl_models::projects::comparison::ComparisonBranch::default(),
            branch_comparison: ViewerProjectBranchComparison::Upstream,
            project_id: "ALP".try_into().unwrap(),
            status,
        };
        let decoded =
            projects::decode_project_status(projects::encode_project_status(project.clone()))
                .unwrap();
        assert_eq!(decoded, project);
        assert_eq!(
            serde_json::from_str::<ViewerProjectStatus>(&serde_json::to_string(&project).unwrap())
                .unwrap(),
            project
        );
    }
}

#[test]
fn project_page_bounds_survive_grpc_and_desktop_json() {
    use gtl_models::projects::{catalogue::ProjectStatusFilter, scope::ProjectScopeFilter};
    use gtl_wire::{
        proto::viewer::projects,
        viewer::projects::{
            ListViewerProjects, ViewerProjectPage, ViewerProjectsCursor, ViewerProjectsPageSize,
        },
    };
    for (cursor, status, scope) in [
        (
            ViewerProjectsCursor::First,
            ProjectStatusFilter::Active,
            ProjectScopeFilter::DefaultScope,
        ),
        (
            ViewerProjectsCursor::After("GTL".try_into().unwrap()),
            ProjectStatusFilter::Paused,
            ProjectScopeFilter::All,
        ),
        (
            ViewerProjectsCursor::Before("GTL".try_into().unwrap()),
            ProjectStatusFilter::All,
            ProjectScopeFilter::DefaultScope,
        ),
        (
            ViewerProjectsCursor::Last,
            ProjectStatusFilter::Active,
            ProjectScopeFilter::All,
        ),
    ] {
        let request = ListViewerProjects {
            sort: Some(gtl_models::settings::ProjectsSort::ChangesAscending),
            cursor,
            page_size: ViewerProjectsPageSize::try_new(100).unwrap(),
            status,
            scope,
        };
        assert_eq!(
            projects::decode_list(projects::encode_list(request.clone())).unwrap(),
            request
        );
        assert_eq!(
            serde_json::from_str::<ListViewerProjects>(&serde_json::to_string(&request).unwrap())
                .unwrap(),
            request
        );
    }
    let mut unfiltered = projects::encode_list(ListViewerProjects::default());
    unfiltered.status = v1::ProjectStatusFilter::Unspecified.into();
    assert!(projects::decode_list(unfiltered).is_err());
    let mut unscoped = projects::encode_list(ListViewerProjects::default());
    unscoped.scope_filter = v1::ProjectScopeFilter::Unspecified.into();
    assert!(projects::decode_list(unscoped).is_err());
    let scoped = ViewerProjectPage::try_new(vec![], 0, 0)
        .unwrap()
        .with_scoped(true);
    assert!(
        projects::decode_projects(projects::encode_page(&scoped))
            .unwrap()
            .scoped()
    );
    for size in [0, 101, u32::MAX] {
        assert!(ViewerProjectsPageSize::try_new(size).is_err());
        assert!(serde_json::from_value::<ViewerProjectsPageSize>(serde_json::json!(size)).is_err());
    }
    assert!(
        serde_json::from_value::<ListViewerProjects>(
            serde_json::json!({"cursor": {"After": "invalid"}, "page_size": 15})
        )
        .is_err()
    );
    assert!(ViewerProjectPage::try_new(vec![], 0, 1).is_none());
    assert!(
        serde_json::from_value::<ViewerProjectPage>(
            serde_json::json!({"projects": [], "total": 0, "count_before": 1})
        )
        .is_err()
    );
    assert!(
        projects::decode_project_status(v1::GetViewerProjectStatusResponse::default()).is_err()
    );
}

#[test]
fn file_filter_requests_round_trip_modes_and_normalize_the_client_boundary() {
    use gtl_wire::{proto::viewer::file_filters, viewer::file_filters::SetViewerFileFilters};
    for mode in [ExtensionFilterMode::Hide, ExtensionFilterMode::Only] {
        let request = SetViewerFileFilters {
            tab_id: gtl_models::viewer::ViewerTabId::try_new(7).unwrap(),
            filter: ExtensionFilter::new(mode, FileExtensions::new(["lock"])),
        };
        assert_eq!(
            file_filters::decode_set(file_filters::encode_set(request.clone())).unwrap(),
            request
        );
    }
    let decoded = file_filters::decode_set(v1::SetViewerFileFiltersRequest {
        tab_id: 7,
        filter: Some(v1::ViewerExtensionFilter {
            mode: v1::ViewerExtensionFilterMode::Only as i32,
            extensions: vec![" .MD ".into(), "lock".into(), "md".into()],
        }),
    })
    .unwrap();
    assert_eq!(
        decoded.filter,
        ExtensionFilter::new(
            ExtensionFilterMode::Only,
            FileExtensions::new(["lock", "md"])
        )
    );
    for invalid in [
        None,
        Some(v1::ViewerExtensionFilter {
            mode: v1::ViewerExtensionFilterMode::Unspecified as i32,
            extensions: Vec::new(),
        }),
        Some(v1::ViewerExtensionFilter {
            mode: v1::ViewerExtensionFilterMode::Hide as i32,
            extensions: vec!["a/b".into()],
        }),
    ] {
        assert!(
            file_filters::decode_set(v1::SetViewerFileFiltersRequest {
                tab_id: 7,
                filter: invalid,
            })
            .is_err()
        );
    }
}

#[test]
fn tour_visibility_round_trips_settings_and_patches_and_rejects_invalid_selections() -> TestResult {
    use gtl_models::settings::ViewerTourVisibility;

    for mode in [
        ViewerTourVisibility::HideWhenSeen,
        ViewerTourVisibility::AlwaysShow,
        ViewerTourVisibility::AlwaysHide,
    ] {
        let settings = ViewerUserSettings {
            tour_visibility: mode,
            ..effective_settings()?
        };
        let encoded = encode_get_viewer_settings_response(settings.clone());
        assert_eq!(
            decode_get_viewer_settings_response(encoded).unwrap(),
            settings
        );
        let mut shell = decode_get_viewer_shell_response(v1::GetViewerShellResponse {
            shell: Some(encoded_pending_shell()?),
        })?;
        shell.preferences.tour_visibility = mode;
        let decoded = decode_get_viewer_shell_response(v1::GetViewerShellResponse {
            shell: Some(encode_viewer_shell(shell)?),
        })?;
        assert_eq!(decoded.preferences.tour_visibility, mode);
        let request = EditSettingsRequest {
            tour_visibility: FieldUpdate::Update(mode),
            ..Default::default()
        };
        assert_eq!(
            decode_edit_settings_request(encode_edit_settings_request(&request)).unwrap(),
            request
        );
    }
    for update in [FieldUpdate::Unchanged, FieldUpdate::Clear] {
        let request = EditSettingsRequest {
            tour_visibility: update,
            ..Default::default()
        };
        assert_eq!(
            decode_edit_settings_request(encode_edit_settings_request(&request)).unwrap(),
            request
        );
    }
    for operation in [
        None,
        Some(v1::viewer_tour_visibility_field_update::Operation::Update(
            0,
        )),
        Some(v1::viewer_tour_visibility_field_update::Operation::Update(
            99,
        )),
    ] {
        assert!(
            decode_edit_settings_request(v1::EditSettingsRequest {
                tour_visibility: Some(v1::ViewerTourVisibilityFieldUpdate { operation }),
                ..Default::default()
            })
            .is_err()
        );
    }
    let mut encoded = encode_get_viewer_settings_response(effective_settings()?);
    encoded.tour_visibility = None;
    assert_eq!(
        decode_get_viewer_settings_response(encoded.clone())
            .unwrap()
            .tour_visibility,
        ViewerTourVisibility::HideWhenSeen
    );
    for invalid in [0, 99] {
        encoded.tour_visibility = Some(invalid);
        assert!(decode_get_viewer_settings_response(encoded.clone()).is_err());
    }
    Ok(())
}

#[test]
fn accessibility_patch_preserves_clear_and_rejects_invalid_scale() {
    for update in [
        FieldUpdate::Unchanged,
        FieldUpdate::Clear,
        FieldUpdate::Update(gtl_models::settings::ViewerScalePercent::try_new(125).unwrap()),
    ] {
        let request = EditSettingsRequest {
            ui_scale_percent: update,
            ..Default::default()
        };
        assert_eq!(
            decode_edit_settings_request(encode_edit_settings_request(&request)).unwrap(),
            request
        );
    }
    for value in [0, 99, 126, 301, u32::MAX] {
        let request = v1::EditSettingsRequest {
            ui_scale_percent: Some(v1::ViewerScaleFieldUpdate {
                operation: Some(v1::viewer_scale_field_update::Operation::Update(value)),
            }),
            ..Default::default()
        };
        assert_eq!(
            decode_edit_settings_request(request),
            Err(ViewerCodecError::InvalidField {
                field: "ui_scale_percent"
            })
        );
    }
}

#[test]
fn keybindings_patch_preserves_tristate_and_rejects_conflicting_input() {
    for keybindings in [
        FieldUpdate::Unchanged,
        FieldUpdate::Clear,
        FieldUpdate::Update(ViewerKeybindings::default()),
    ] {
        let request = EditSettingsRequest {
            keybindings,
            ..Default::default()
        };
        assert_eq!(
            decode_edit_settings_request(encode_edit_settings_request(&request)).unwrap(),
            request
        );
    }
    let mut request = encode_edit_settings_request(&EditSettingsRequest {
        keybindings: FieldUpdate::Update(ViewerKeybindings::default()),
        ..Default::default()
    });
    if let Some(v1::viewer_keybindings_field_update::Operation::Update(bindings)) = request
        .keybindings
        .as_mut()
        .and_then(|update| update.operation.as_mut())
    {
        bindings.close_tab = Some(bindings.search_files.clone());
    }
    assert_eq!(
        decode_edit_settings_request(request),
        Err(ViewerCodecError::InvalidField {
            field: "keybindings"
        })
    );
}
