#![allow(clippy::unwrap_used, reason = "test fixtures and assertions")]

use mimux_models::{
    FileSearchQuery, ProfileName, ProjectId, ProjectName, SessionName, TerminalActionLabel,
    TerminalActionLabelError, TerminalActionText, TerminalActionTextError, ViewableFileExtension,
    connections::{ConfiguredServerPort, ConnectionLabel, HttpsConnectionOrigin},
    files::{AbsoluteDirectoryPath, AbsoluteFilePath, AbsolutePath},
    project::session_selection::ProjectTerminalSessionSelection,
    terminal_activity::TerminalActivitySessionName,
    terminal_controls::TerminalControlsTitle,
    terminal_keybar::TerminalKeybarTitle,
    terminal_layout::TerminalLayoutTitle,
};

fn absolute_fixture() -> &'static str {
    if cfg!(windows) {
        "C:/projects/work"
    } else {
        "/projects/work"
    }
}

fn reuses_buffer<T>(
    raw: &str,
    expected: &str,
    construct: impl FnOnce(String) -> T,
    read: impl Fn(&T) -> &str,
) {
    let raw_value = raw.to_owned();
    let pointer = raw_value.as_ptr();
    let value = construct(raw_value);
    assert_eq!(read(&value), expected);
    assert_eq!(read(&value).as_ptr(), pointer);
}

#[test]
fn owned_text_construction_and_normalization_keep_the_supplied_buffer() {
    reuses_buffer(
        "  Mimux  ",
        "Mimux",
        |v| ProjectName::try_new(v).unwrap(),
        |v| v.as_ref(),
    );
    reuses_buffer(
        "ß",
        "SS",
        |v| ProjectId::try_new(v).unwrap(),
        |v| v.as_ref(),
    );
    reuses_buffer(
        "  mux  ",
        "MUX",
        |v| ProjectId::try_new(v).unwrap(),
        |v| v.as_ref(),
    );
    reuses_buffer(
        "  Work  ",
        "Work",
        |v| ProfileName::try_new(v).unwrap(),
        ProfileName::as_str,
    );
    reuses_buffer(
        "  Terminal  ",
        "Terminal",
        |v| TerminalActionLabel::try_new(v).unwrap(),
        |v| v.as_ref(),
    );
    reuses_buffer(
        "  Controls  ",
        "Controls",
        |v| TerminalControlsTitle::try_new(v).unwrap(),
        |v| v.as_ref(),
    );
    reuses_buffer(
        "  Keys  ",
        "Keys",
        |v| TerminalKeybarTitle::try_new(v).unwrap(),
        |v| v.as_ref(),
    );
    reuses_buffer(
        "  Layout  ",
        "Layout",
        |v| TerminalLayoutTitle::try_new(v).unwrap(),
        |v| v.as_ref(),
    );
    reuses_buffer(
        "  My device  ",
        "My device",
        |v| ConnectionLabel::parse(v).unwrap(),
        ConnectionLabel::as_str,
    );
    reuses_buffer(
        "  .D.TS  ",
        "d.ts",
        |v| ViewableFileExtension::try_new(v).unwrap(),
        ViewableFileExtension::as_str,
    );
    reuses_buffer(
        "  café\t\u{2003}résumé  ",
        "café résumé",
        |v| FileSearchQuery::try_new(v).unwrap(),
        FileSearchQuery::as_str,
    );
    reuses_buffer(
        "work-1",
        "work-1",
        |v| SessionName::try_new(v).unwrap(),
        |v| v.as_ref(),
    );
    reuses_buffer(
        "  café.work  ",
        "caf__work",
        |v| SessionName::normalize(v).unwrap(),
        |v| v.as_ref(),
    );
    reuses_buffer(
        absolute_fixture(),
        absolute_fixture(),
        |v| AbsoluteFilePath::try_new(v).unwrap(),
        |v| v.as_path().to_str().unwrap(),
    );
    reuses_buffer(
        absolute_fixture(),
        absolute_fixture(),
        |v| AbsoluteDirectoryPath::try_new(v).unwrap(),
        |v| v.as_path().to_str().unwrap(),
    );
}

#[test]
fn resolving_project_appearance_keeps_the_owned_icon_and_tab_title() {
    use mimux_models::{
        Project, ProjectAppearance, ProjectColor, ProjectIcon, ProjectMuxSessionName, ProjectPath,
        ProjectStatus, project::terminal_tab_title::ProjectTerminalTabTitle,
    };

    let appearance_color = ProjectColor::from_rgb(17, 34, 51);
    let configured_color = ProjectColor::from_rgb(68, 85, 102);
    for configured in [None, Some(configured_color)] {
        for overridden in [false, true] {
            let mut raw_icon = String::with_capacity(128);
            raw_icon.push_str("database");
            let pointer = raw_icon.as_ptr();
            let icon = ProjectIcon::try_new(raw_icon).unwrap();
            let appearance = if overridden {
                ProjectAppearance::with_color_override(icon, appearance_color)
            } else {
                ProjectAppearance::with_inherited_color(icon, appearance_color)
            }
            .with_terminal_tab_title(ProjectTerminalTabTitle::IconProjectName);

            let project = Project::new_with_appearance(
                ProjectId::try_new("MUX".to_owned()).unwrap(),
                ProjectName::try_new("Mimux".to_owned()).unwrap(),
                ProjectMuxSessionName::try_new("mimux".to_owned()).unwrap(),
                ProjectPath::try_new(absolute_fixture().into()).unwrap(),
                configured,
                appearance,
                ProjectStatus::Active,
            );

            assert_eq!(project.appearance().icon().as_str(), "database");
            assert_eq!(project.appearance().icon().as_str().as_ptr(), pointer);
            assert_eq!(
                project.appearance().terminal_tab_title(),
                ProjectTerminalTabTitle::IconProjectName
            );
            assert_eq!(
                project.appearance().color_override(),
                overridden.then_some(appearance_color)
            );
            assert_eq!(
                project.appearance().color(),
                if overridden {
                    appearance_color
                } else {
                    configured.unwrap_or_default()
                }
            );
        }
    }
}

#[test]
fn absolute_path_construction_moves_the_path_buffer() {
    let raw = std::path::PathBuf::from(absolute_fixture());
    let pointer = raw.as_os_str().as_encoded_bytes().as_ptr();
    let path = AbsolutePath::try_new(raw).unwrap();
    assert_eq!(
        path.as_path().as_os_str().as_encoded_bytes().as_ptr(),
        pointer
    );
    for raw in ["", "relative", "C:relative"] {
        assert!(AbsoluteFilePath::try_new(raw.to_owned()).is_err());
        assert!(AbsoluteDirectoryPath::try_new(raw.to_owned()).is_err());
        assert!(AbsolutePath::try_new(raw.into()).is_err());
    }
    #[cfg(not(windows))]
    for raw in ["C:/projects/work", r"\\host\share"] {
        assert!(AbsoluteFilePath::try_new(raw.to_owned()).is_err());
        assert!(AbsoluteDirectoryPath::try_new(raw.to_owned()).is_err());
        assert!(AbsolutePath::try_new(raw.into()).is_err());
    }
}

#[test]
fn identities_are_strict_and_activity_limits_are_specific_to_activity() {
    for raw in ["", " work", "work ", "work.other", "work:1", "café"] {
        assert!(SessionName::try_new(raw.to_owned()).is_err(), "{raw}");
    }
    let name = SessionName::try_new("x".repeat(257)).unwrap();
    assert!(TerminalActivitySessionName::try_from(name).is_err());
    assert!(TerminalActivitySessionName::try_new("x".repeat(256)).is_ok());
}

#[test]
fn configured_ports_and_secure_origins_reject_invalid_primitives() {
    assert!(ConfiguredServerPort::try_new(0).is_err());
    for value in [1, 7681, u16::MAX] {
        assert_eq!(ConfiguredServerPort::try_new(value).unwrap().get(), value);
    }
    assert_eq!(
        std::mem::size_of::<ConfiguredServerPort>(),
        std::mem::size_of::<u16>()
    );
    assert!(HttpsConnectionOrigin::try_new("http://host.example").is_err());
    assert_eq!(
        HttpsConnectionOrigin::try_new("https://host.example")
            .unwrap()
            .as_str(),
        "https://host.example"
    );
}

#[test]
fn labels_validate_the_trimmed_value_and_text_keeps_its_content() {
    assert!(TerminalActionLabel::try_new(format!("  {}  ", "x".repeat(64))).is_ok());
    assert_eq!(
        TerminalActionLabel::try_new("x".repeat(65)),
        Err(TerminalActionLabelError::TooLong)
    );
    assert_eq!(
        TerminalActionText::try_new(String::new()),
        Err(TerminalActionTextError::Empty)
    );
    assert_eq!(
        TerminalActionText::try_new("x".repeat(513)),
        Err(TerminalActionTextError::TooLong)
    );
    assert_eq!(
        TerminalActionText::try_new("echo\n".to_owned()),
        Err(TerminalActionTextError::ControlCharacter)
    );
}

#[test]
fn project_selections_cannot_be_empty_or_repeat_an_identity() {
    assert!(ProjectTerminalSessionSelection::try_new(Vec::new()).is_err());
    let name = SessionName::try_new("work".to_owned()).unwrap();
    assert!(ProjectTerminalSessionSelection::try_new(vec![name.clone(), name.clone()]).is_err());
    assert_eq!(
        ProjectTerminalSessionSelection::try_new(vec![name.clone()])
            .unwrap()
            .as_slice(),
        [name]
    );
}

#[test]
fn menus_validate_local_entries_and_move_their_collection() {
    use mimux_models::{
        CmdPaletteMenu, CmdPaletteMenuId, CmdPaletteMenuTarget, TerminalActionIcon,
        TerminalActionId,
    };
    let menu = |entries| {
        CmdPaletteMenu::try_new(
            CmdPaletteMenuId::try_new(1).unwrap(),
            TerminalActionLabel::try_new("Main".to_owned()).unwrap(),
            TerminalActionIcon::try_new("terminal".to_owned()).unwrap(),
            entries,
        )
    };
    let target = CmdPaletteMenuTarget::Action(TerminalActionId::try_new(1).unwrap());
    assert!(menu(Vec::new()).is_err());
    assert!(menu(vec![target, target]).is_err());
    let entries = (1..=7)
        .map(|id| CmdPaletteMenuTarget::Action(TerminalActionId::try_new(id).unwrap()))
        .collect::<Vec<_>>();
    assert!(menu(entries).is_err());
    let entries = vec![target];
    let pointer = entries.as_ptr();
    assert_eq!(menu(entries).unwrap().entries().as_ptr(), pointer);
}

#[test]
fn control_catalogs_reject_duplicate_records_and_excess_counts() {
    use mimux_models::terminal_controls::{
        TERMINAL_CONTROL_APPEARANCES_MAX, TerminalControlAppearance,
        TerminalControlAppearanceCatalog, TerminalControlAppearanceRevision,
        TerminalControlOpacityBehavior, TerminalControlTarget, TerminalControlVariants,
        TerminalControlWidget, TerminalControls, TerminalControlsCatalog, TerminalControlsId,
        TerminalControlsRevision,
    };
    let controls = |id| {
        TerminalControls::new(
            TerminalControlsId::try_new(id).unwrap(),
            TerminalControlsTitle::try_new("Controls".to_owned()).unwrap(),
            TerminalControlsRevision::try_new(1).unwrap(),
            TerminalControlVariants::default(),
        )
    };
    assert!(TerminalControlsCatalog::try_new(vec![controls(1), controls(1)]).is_err());
    assert!(TerminalControlsCatalog::try_new((1..=257).map(controls).collect()).is_err());
    let appearance = TerminalControlAppearance::new(
        TerminalControlTarget::Widget(TerminalControlWidget::CommandMenu),
        TerminalControlOpacityBehavior::Translucent,
        TerminalControlAppearanceRevision::try_new(1).unwrap(),
    );
    assert!(TerminalControlAppearanceCatalog::try_new(vec![appearance, appearance]).is_err());
    assert!(
        TerminalControlAppearanceCatalog::try_new(vec![
            appearance;
            TERMINAL_CONTROL_APPEARANCES_MAX + 1
        ])
        .is_err()
    );
}
