//! Profile rows and the profile project editor.

use super::*;

#[test]
fn profiles_offer_enter_for_projects_and_space_for_activation() {
    let mut picker = picker();
    picker.section = Section::Profiles;
    assert_eq!(
        press(&mut picker, KeyCode::Enter, KeyModifiers::NONE),
        Some(PickerCommand::Activate)
    );
    assert_eq!(
        press(&mut picker, KeyCode::Char(' '), KeyModifiers::NONE),
        Some(PickerCommand::Toggle)
    );
    assert_eq!(picker.click(Target::Row(0)), Some(PickerCommand::Activate));
    assert_eq!(
        picker.click(Target::SelectProfile(1)),
        Some(PickerCommand::Toggle)
    );
    assert_eq!(picker.selected_row(), 1);
}

#[tokio::test]
async fn the_project_editor_filters_reorders_and_discards_its_draft() {
    let mut picker = picker();
    picker.section = Section::Profiles;
    picker.projects_editor = Some(profile_projects::tests::editor());
    assert_eq!(picker.screen(), Screen::ProfileProjects);

    type_text(&mut picker, "web");
    assert_eq!(picker.query, "");
    let add = press(&mut picker, KeyCode::Enter, KeyModifiers::NONE).unwrap();
    picker.apply_command(add).unwrap();
    assert_eq!(
        press(&mut picker, KeyCode::Esc, KeyModifiers::NONE),
        Some(PickerCommand::Cancel)
    );
    assert!(picker.dismiss());
    let editor = picker.projects_editor.as_ref().unwrap();
    assert_eq!(editor.filter(), "");
    assert_eq!(editor.member_count(), 4);
    assert_eq!(editor.selected_entry().unwrap().project_id.as_ref(), "WEB");

    let reorder = press(&mut picker, KeyCode::Up, KeyModifiers::SHIFT).unwrap();
    picker.apply_command(reorder).unwrap();
    let editor = picker.projects_editor.as_ref().unwrap();
    assert_eq!(editor.selected_row(), 2);

    let mut terminal = Terminal::new(TestBackend::new(84, 24)).unwrap();
    terminal.draw(|frame| picker.render(frame)).unwrap();
    let targets: Vec<Target> = picker.targets.iter().map(|(_, target)| *target).collect();
    for target in [
        Target::ProjectRow(3),
        Target::ToggleProject(3),
        Target::Command(PickerCommand::Save),
    ] {
        assert!(targets.contains(&target), "{target:?}");
    }

    assert!(picker.dismiss());
    assert!(picker.projects_editor.is_none());
    assert!(matches!(picker.notice, Some(Notice::Hint(_))));
    assert_eq!(picker.screen(), Screen::Profiles);
}
