use std::{fs, path::Path};

use gtl_application::{
    ports::{
        UserSettingsEditor as _, UserSettingsLoadError, UserSettingsReader as _,
        UserSettingsRecovery as _,
    },
    settings::{UserSettingsFieldUpdate, UserSettingsPatch},
};
use gtl_infra::user_config::TomlSettingsStore;
use gtl_models::{
    failure::{Failure, PublicFailure as _, SettingsFailure},
    settings::{DiffFilesSort, TuiPreferences},
    timestamps::MachineTimestamp,
    tui_keybindings::TuiKeybindingAction,
    viewer::Theme,
};

#[test]
fn viewer_push_confirmation_persists_independently_of_cli_and_clear_restores_default()
-> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("config.toml");
    for cli_confirmation in [true, false] {
        fs::write(
            &path,
            format!(
                "# keep this\nviewer_push_no_confirmation_projects = ['review-project']\n[push]\nconfirm = {cli_confirmation}\n"
            ),
        )?;
        let mut store = TomlSettingsStore::new(Some(path.clone()));
        let cached = store.clone();
        assert!(cached.load()?.viewer_push_confirmation_required());
        for viewer_confirmation in [true, false] {
            store.edit(UserSettingsPatch {
                viewer_push_confirmation_required: UserSettingsFieldUpdate::Update(
                    viewer_confirmation,
                ),
                ..Default::default()
            })?;
            for loaded in [
                cached.load()?,
                TomlSettingsStore::new(Some(path.clone())).load()?,
            ] {
                assert_eq!(
                    loaded.viewer_push_confirmation_required(),
                    viewer_confirmation
                );
                assert_eq!(loaded.push_confirmation_required(), cli_confirmation);
                assert_eq!(loaded.viewer_push_no_confirmation_projects().len(), 1);
            }
            assert!(fs::read_to_string(&path)?.contains("# keep this"));
        }
        store.edit(UserSettingsPatch {
            viewer_push_confirmation_required: UserSettingsFieldUpdate::Clear,
            ..Default::default()
        })?;
        let loaded = cached.load()?;
        assert!(loaded.viewer_push_confirmation_required());
        assert_eq!(loaded.push_confirmation_required(), cli_confirmation);
    }
    fs::write(&path, "[viewer_push]\nconfirm = 'false'\n")?;
    assert!(matches!(
        TomlSettingsStore::new(Some(path)).load(),
        Err(UserSettingsLoadError::InvalidConfiguration(_))
    ));
    Ok(())
}

#[test]
fn tui_push_confirmation_defaults_on_and_persists_independently_of_cli_and_viewer()
-> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("config.toml");
    fs::write(
        &path,
        "# keep this\nviewer_push_no_confirmation_projects = ['review-project']\n[push]\nconfirm = false\n[viewer_push]\nconfirm = false\n",
    )?;
    let mut store = TomlSettingsStore::new(Some(path.clone()));
    let cached = store.clone();
    assert!(cached.load()?.tui_push_confirmation_required());
    for tui_confirmation in [false, true] {
        store.edit(UserSettingsPatch {
            tui_push_confirmation_required: UserSettingsFieldUpdate::Update(tui_confirmation),
            ..Default::default()
        })?;
        for loaded in [
            cached.load()?,
            TomlSettingsStore::new(Some(path.clone())).load()?,
        ] {
            assert_eq!(loaded.tui_push_confirmation_required(), tui_confirmation);
            assert!(!loaded.push_confirmation_required());
            assert!(!loaded.viewer_push_confirmation_required());
            assert_eq!(loaded.viewer_push_no_confirmation_projects().len(), 1);
        }
        assert!(fs::read_to_string(&path)?.contains("# keep this"));
    }
    store.edit(UserSettingsPatch {
        push_confirmation_required: UserSettingsFieldUpdate::Update(true),
        viewer_push_confirmation_required: UserSettingsFieldUpdate::Update(true),
        tui_push_confirmation_required: UserSettingsFieldUpdate::Update(false),
        ..Default::default()
    })?;
    let loaded = cached.load()?;
    assert!(loaded.push_confirmation_required());
    assert!(loaded.viewer_push_confirmation_required());
    assert!(!loaded.tui_push_confirmation_required());
    store.edit(UserSettingsPatch {
        tui_push_confirmation_required: UserSettingsFieldUpdate::Clear,
        ..Default::default()
    })?;
    assert!(cached.load()?.tui_push_confirmation_required());

    fs::write(&path, "[tui_push]\nconfirm = false\n")?;
    let loaded = TomlSettingsStore::new(Some(path.clone())).load()?;
    assert!(!loaded.tui_push_confirmation_required());
    assert!(loaded.push_confirmation_required());
    assert!(loaded.viewer_push_confirmation_required());
    for invalid in [
        "[tui_push]\nconfirm = 'false'\n",
        "[tui_push]\nconfirm = 0\n",
        "[tui_push]\nconfirmation = false\n",
    ] {
        fs::write(&path, invalid)?;
        assert!(
            matches!(
                TomlSettingsStore::new(Some(path.clone())).load(),
                Err(UserSettingsLoadError::InvalidConfiguration(_))
            ),
            "accepted {invalid}"
        );
    }
    Ok(())
}

#[test]
fn tui_preferences_persist_apart_from_the_viewer_and_reject_invalid_values() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("config.toml");
    fs::write(
        &path,
        "# keep this\nwrap_lines = false\nfiles_sidebar_visible = true\ndiff_files_sort = 'path'\n",
    )?;
    let mut store = TomlSettingsStore::new(Some(path.clone()));
    let cached = store.clone();
    assert_eq!(cached.load()?.tui_preferences(), TuiPreferences::default());
    let saved = TuiPreferences {
        wrap_lines: false,
        full_context: true,
        files_sort: DiffFilesSort::Changes,
    };
    store.edit(UserSettingsPatch {
        tui_wrap_lines: UserSettingsFieldUpdate::Update(saved.wrap_lines),
        tui_full_context: UserSettingsFieldUpdate::Update(saved.full_context),
        tui_files_sort: UserSettingsFieldUpdate::Update(saved.files_sort),
        ..Default::default()
    })?;
    for loaded in [
        cached.load()?,
        TomlSettingsStore::new(Some(path.clone())).load()?,
    ] {
        assert_eq!(loaded.tui_preferences(), saved);
        assert!(!loaded.viewer_render_options().wrap_lines());
        assert!(loaded.sidebar_visibility().files);
        assert_eq!(loaded.diff_files_sort(), DiffFilesSort::Path);
    }
    let written = fs::read_to_string(&path)?;
    assert!(written.contains("# keep this"));
    assert!(written.contains("[tui]\nwrap_lines = false\n"), "{written}");
    assert!(written.contains("files_sort = \"changes\""));

    store.edit(UserSettingsPatch {
        tui_wrap_lines: UserSettingsFieldUpdate::Clear,
        tui_files_sort: UserSettingsFieldUpdate::Clear,
        ..Default::default()
    })?;
    assert_eq!(
        cached.load()?.tui_preferences(),
        TuiPreferences {
            wrap_lines: true,
            files_sort: DiffFilesSort::Path,
            ..saved
        }
    );
    for invalid in [
        "[tui]\nwrap_lines = 'false'\n",
        "[tui]\nfiles_sort = 'size'\n",
        "[tui]\nfiles_sidebar_visible = false\n",
        "[tui]\nfiles_panel_visible = false\n",
    ] {
        fs::write(&path, invalid)?;
        assert!(
            matches!(
                TomlSettingsStore::new(Some(path.clone())).load(),
                Err(UserSettingsLoadError::InvalidConfiguration(_))
            ),
            "accepted {invalid}"
        );
    }
    Ok(())
}

#[test]
fn tui_keybindings_load_survive_other_edits_and_report_the_invalid_key() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("config.toml");
    let table = "[tui_keybindings]\n# pager keys\nmove_down = [\"J\", \"Down\"]\nmove_up = \"w\"\ntoggle_wrap = \"W\"\npush = []\n";
    fs::write(&path, table)?;
    let mut store = TomlSettingsStore::new(Some(path.clone()));
    let loaded = store.load()?;
    let bindings = loaded.tui_keybindings();
    for (action, chords) in [
        (TuiKeybindingAction::MoveDown, "J, Down"),
        (TuiKeybindingAction::MoveUp, "w"),
        (TuiKeybindingAction::ToggleWrap, "W"),
        (TuiKeybindingAction::Push, ""),
        (TuiKeybindingAction::Quit, "q, Esc"),
    ] {
        assert_eq!(bindings[action].to_string(), chords, "{action}");
    }
    store.edit(UserSettingsPatch {
        theme: UserSettingsFieldUpdate::Update(Theme::Carbon),
        tui_push_confirmation_required: UserSettingsFieldUpdate::Update(false),
        ..Default::default()
    })?;
    let reloaded = TomlSettingsStore::new(Some(path.clone())).load()?;
    assert_eq!(reloaded.tui_keybindings(), bindings);
    assert_eq!(reloaded.theme(), Some(Theme::Carbon));
    assert!(fs::read_to_string(&path)?.contains(table));

    for (document, message) in [
        (
            "[tui_keybindings]\nsearch = \"w\"\n",
            "`tui_keybindings.search` and `tui_keybindings.toggle_wrap` both bind `w` in the diff",
        ),
        (
            "[tui_keybindings]\ntoggle_files = \"f\"\n",
            "`tui_keybindings.toggle_files` is not a terminal UI action",
        ),
        (
            "[tui_keybindings]\nquit = \"ctrl+c\"\n",
            "`tui_keybindings.quit` is invalid: `ctrl+c`: ctrl+c always quits",
        ),
        (
            "[tui_keybindings]\nmove_up = [\"k\", 1]\n",
            "`tui_keybindings.move_up` must be a key chord or a list of key chords",
        ),
        (
            "[tui_keybindings]\nteleport = \"t\"\n",
            "`tui_keybindings.teleport` is not a terminal UI action",
        ),
    ] {
        fs::write(&path, document)?;
        let error = TomlSettingsStore::new(Some(path.clone()))
            .load()
            .err()
            .ok_or_else(|| anyhow::anyhow!("accepted {document}"))?;
        assert!(matches!(
            error,
            UserSettingsLoadError::InvalidConfiguration(_)
        ));
        assert!(format!("{error:#}").contains(message), "{error:#}");
    }
    Ok(())
}

#[test]
fn invalid_viewer_keybinding_diagnostic_states_its_cause_once() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("config.toml");
    fs::write(&path, "[keybindings]\npush_diff = \"x\"\n")?;
    let Err(UserSettingsLoadError::InvalidConfiguration(error)) =
        TomlSettingsStore::new(Some(path.clone())).load()
    else {
        anyhow::bail!("accepted an unmodified chord");
    };
    let Failure::Settings(SettingsFailure::Invalid { diagnostic, .. }) = error.failure() else {
        anyhow::bail!("reported {:?}", error.failure());
    };
    assert_eq!(
        diagnostic.as_str(),
        "`keybindings.push_diff` is invalid: keyboard chord must include ctrl, control, alt, or meta"
    );
    Ok(())
}

#[test]
fn viewer_push_confirmation_is_opted_out_per_project_and_preserves_cli_preferences()
-> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("config.toml");
    fs::write(&path, "# keep this\n[push]\nconfirm = false\n")?;
    let mut store = TomlSettingsStore::new(Some(path.clone()));
    assert!(
        store
            .load()?
            .viewer_push_no_confirmation_projects()
            .is_empty()
    );
    let project = gtl_models::paths::ProjectName::try_new("review-project")?;
    store.edit(UserSettingsPatch {
        viewer_push_no_confirmation_projects: UserSettingsFieldUpdate::Update(
            [project.clone()].into(),
        ),
        ..Default::default()
    })?;
    let loaded = TomlSettingsStore::new(Some(path.clone())).load()?;
    assert!(
        loaded
            .viewer_push_no_confirmation_projects()
            .contains(&project)
    );
    assert!(
        !loaded
            .viewer_push_no_confirmation_projects()
            .contains(&gtl_models::paths::ProjectName::try_new("another-project")?)
    );
    assert!(!loaded.push_confirmation_required());
    assert!(fs::read_to_string(&path)?.contains("# keep this"));
    store.edit(UserSettingsPatch {
        viewer_push_no_confirmation_projects: UserSettingsFieldUpdate::Clear,
        ..Default::default()
    })?;
    assert!(
        store
            .load()?
            .viewer_push_no_confirmation_projects()
            .is_empty()
    );
    assert!(!store.load()?.push_confirmation_required());
    fs::write(path, "viewer_push_no_confirmation_projects = [42]\n")?;
    assert!(matches!(
        store.load(),
        Err(UserSettingsLoadError::InvalidConfiguration(_))
    ));
    Ok(())
}

#[test]
fn project_sort_persists_through_cached_reads_edits_and_clear() -> anyhow::Result<()> {
    use gtl_models::settings::ProjectsSort;
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("config.toml");
    fs::write(&path, "# keep this\ntheme = \"dark\"\n")?;
    let mut store = TomlSettingsStore::new(Some(path.clone()));
    let cached = store.clone();
    assert_eq!(cached.load_viewer_settings()?.1.sort, ProjectsSort::Changes);
    for sort in [
        ProjectsSort::Name,
        ProjectsSort::Branch,
        ProjectsSort::Changes,
        ProjectsSort::ChangesAscending,
        ProjectsSort::NameDescending,
        ProjectsSort::BranchDescending,
    ] {
        store.edit(UserSettingsPatch {
            projects_sort: UserSettingsFieldUpdate::Update(sort),
            ..Default::default()
        })?;
        assert_eq!(cached.load_viewer_settings()?.1.sort, sort);
        assert_eq!(
            TomlSettingsStore::new(Some(path.clone()))
                .load_viewer_settings()?
                .1
                .sort,
            sort
        );
        let document = fs::read_to_string(&path)?;
        assert!(document.contains(&format!("projects_sort = \"{sort}\"")));
        assert!(document.contains("# keep this"));
        assert_eq!(cached.load()?.theme(), Some(Theme::Dark));
    }
    store.edit(UserSettingsPatch {
        projects_sort: UserSettingsFieldUpdate::Clear,
        ..Default::default()
    })?;
    assert_eq!(cached.load_viewer_settings()?.1.sort, ProjectsSort::Changes);
    assert!(!fs::read_to_string(&path)?.contains("projects_sort"));
    fs::write(&path, "projects_sort = \"size\"\n")?;
    assert!(matches!(
        cached.load(),
        Err(UserSettingsLoadError::InvalidConfiguration(_))
    ));
    Ok(())
}

fn write_settings(path: &Path, theme: &str, page_size: u32) -> std::io::Result<()> {
    // Preserve byte length when the cache test changes a theme without changing mtime.
    let theme = format!("\"{theme}\"");
    fs::write(
        path,
        format!("theme = {theme:10}\nprojects_page_size = {page_size}\n"),
    )
}

fn assert_settings(
    store: &TomlSettingsStore,
    theme: Theme,
    page_size: u32,
) -> Result<(), UserSettingsLoadError> {
    let settings = store.load()?;
    let (viewer_settings, projects) = store.clone().load_viewer_settings()?;
    assert_eq!(settings.theme(), Some(theme));
    assert_eq!(viewer_settings, settings);
    assert_eq!(projects.page_size.into_inner(), page_size);
    Ok(())
}

#[test]
fn clones_reload_equal_length_edits_with_unchanged_modification_time() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    write_settings(&path, "dark", 30).unwrap();
    let store = TomlSettingsStore::new(Some(path.clone()));
    let reader = store.clone();
    assert_settings(&store, Theme::Dark, 30).unwrap();
    let metadata = fs::metadata(&path).unwrap();

    write_settings(&path, "graphite", 10).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(metadata.modified().unwrap()))
        .unwrap();
    let changed_metadata = fs::metadata(&path).unwrap();
    assert_eq!(changed_metadata.len(), metadata.len());
    assert_eq!(
        changed_metadata.modified().unwrap(),
        metadata.modified().unwrap()
    );
    assert_settings(&reader, Theme::Graphite, 10).unwrap();
    assert_settings(&store, Theme::Graphite, 10).unwrap();
}

#[test]
fn reads_follow_file_creation_deletion_and_recreation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    let store = TomlSettingsStore::new(Some(path.clone()));
    let reader = store.clone();
    let defaults = TomlSettingsStore::new(None).load_viewer_settings().unwrap();
    assert_eq!(store.load_viewer_settings().unwrap(), defaults);

    write_settings(&path, "glacier", 30).unwrap();
    assert_settings(&reader, Theme::Glacier, 30).unwrap();
    fs::remove_file(&path).unwrap();
    assert_eq!(reader.load().unwrap(), defaults.0);
    assert_eq!(store.load_viewer_settings().unwrap(), defaults);
    write_settings(&path, "graphite", 10).unwrap();
    assert_settings(&store, Theme::Graphite, 10).unwrap();
}

#[test]
fn cached_settings_do_not_hide_current_errors_and_reads_recover_after_repair() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    write_settings(&path, "dark", 30).unwrap();
    let store = TomlSettingsStore::new(Some(path.clone()));
    let reader = store.clone();
    assert_settings(&store, Theme::Dark, 30).unwrap();

    for invalid in [b"theme = {{{".as_slice(), b"theme = 7", b"\xff\xfe"] {
        fs::write(&path, invalid).unwrap();
        assert!(matches!(
            reader.load(),
            Err(UserSettingsLoadError::InvalidConfiguration(error)) if error.path() == path
        ));
        assert!(matches!(
            store.load_viewer_settings(),
            Err(UserSettingsLoadError::InvalidConfiguration(error)) if error.path() == path
        ));
        write_settings(&path, "dark", 30).unwrap();
        assert_settings(&store, Theme::Dark, 30).unwrap();
    }

    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(matches!(
        reader.load(),
        Err(UserSettingsLoadError::Adapter(_))
    ));
    assert!(matches!(
        store.load_viewer_settings(),
        Err(UserSettingsLoadError::Adapter(_))
    ));
    fs::remove_dir(&path).unwrap();
    write_settings(&path, "glacier", 10).unwrap();
    assert_settings(&reader, Theme::Glacier, 10).unwrap();
}

#[test]
fn editing_a_clone_preserves_external_changes_and_refreshes_both_read_paths() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    write_settings(&path, "dark", 30).unwrap();
    let store = TomlSettingsStore::new(Some(path.clone()));
    let mut editor = store.clone();
    assert_settings(&store, Theme::Dark, 30).unwrap();

    write_settings(&path, "glacier", 10).unwrap();
    editor
        .edit(UserSettingsPatch {
            theme: UserSettingsFieldUpdate::Update(Theme::Graphite),
            ..Default::default()
        })
        .unwrap();
    assert_settings(&store, Theme::Graphite, 10).unwrap();
    assert_settings(&editor, Theme::Graphite, 10).unwrap();
}

#[test]
fn recovery_inspects_current_bytes_and_reset_refreshes_cached_settings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    write_settings(&path, "dark", 30).unwrap();
    let store = TomlSettingsStore::new(Some(path.clone()));
    let mut recovery = store.clone();
    assert_settings(&store, Theme::Dark, 30).unwrap();

    let invalid = b"theme = 7";
    fs::write(&path, invalid).unwrap();
    let inspection = recovery.inspect().unwrap();
    assert!(inspection.diagnostic.is_some());
    let timestamp = MachineTimestamp::try_from("2026-09-13T12:00:00Z").unwrap();
    let backup = recovery
        .reset_invalid(&inspection.revision, &timestamp)
        .unwrap();
    assert_eq!(fs::read(backup).unwrap(), invalid);
    let defaults = TomlSettingsStore::new(None).load_viewer_settings().unwrap();
    assert_eq!(store.load().unwrap(), defaults.0);
    assert_eq!(recovery.load_viewer_settings().unwrap(), defaults);
}

#[cfg(unix)]
#[test]
fn reads_follow_atomic_replacement_and_symbolic_link_retargeting() {
    use std::{io::Write as _, os::unix::fs::symlink};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("config.toml");
    let target = directory.path().join("managed.toml");
    let target_other = directory.path().join("other.toml");
    write_settings(&target, "dark", 30).unwrap();
    write_settings(&target_other, "glacier", 10).unwrap();
    symlink(&target, &path).unwrap();
    let store = TomlSettingsStore::new(Some(path.clone()));
    assert_settings(&store, Theme::Dark, 30).unwrap();

    let mut replacement = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
    replacement
        .write_all(b"theme = \"graphite\"\nprojects_page_size = 15\n")
        .unwrap();
    replacement.persist(&target).unwrap();
    assert_settings(&store, Theme::Graphite, 15).unwrap();
    symlink(&target_other, directory.path().join("config-new.toml")).unwrap();
    fs::rename(directory.path().join("config-new.toml"), &path).unwrap();
    assert_settings(&store, Theme::Glacier, 10).unwrap();
    assert!(fs::symlink_metadata(path).unwrap().file_type().is_symlink());
}
