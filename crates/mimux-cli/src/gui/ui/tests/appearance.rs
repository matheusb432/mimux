//! Appearance rows and the shader editor's drafts, previews, and saves.

use super::*;

fn shader_names(appearance: &Appearance) -> Option<Vec<String>> {
    window_shader_names(appearance, DesktopWindow::Main)
}

fn window_shader_names(appearance: &Appearance, window: DesktopWindow) -> Option<Vec<String>> {
    appearance.get(window).shaders.as_ref().map(|stack| {
        stack
            .paths()
            .iter()
            .map(|path| {
                path.as_ref()
                    .file_stem()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    })
}

#[tokio::test]
async fn leaving_the_shader_editor_keeps_selections_and_ends_browsing_previews() {
    let mut picker = picker();
    let stack = picker
        .choices
        .shaders
        .selection_of_paths(&[shaders::tests::shader_path("tail")])
        .stack(&picker.choices.shaders)
        .unwrap();
    let desktop = picker.desktop.as_mut().unwrap();
    desktop.state.appearance.main.shaders = Some(stack.clone());
    desktop.draft.main.shaders = Some(stack);
    picker.section = Section::Appearance;
    let shader_row = Field::ALL
        .iter()
        .position(|field| *field == Field::Shader)
        .unwrap();
    picker.select_row(shader_row);
    picker.apply_command(PickerCommand::Activate).unwrap();
    assert_eq!(picker.screen(), Screen::Shaders);

    assert_eq!(
        press(&mut picker, KeyCode::Char('r'), KeyModifiers::NONE),
        None
    );
    picker.apply_command(PickerCommand::Down).unwrap();
    let draft = &picker.desktop.as_ref().unwrap().draft;
    assert_eq!(shader_names(draft), Some(vec!["tail".to_owned()]));
    assert_eq!(
        shader_names(&picker.preview_appearance().unwrap()),
        Some(vec!["stardust".to_owned()])
    );

    assert!(picker.dismiss());
    assert_eq!(picker.screen(), Screen::Appearance);
    assert_eq!(
        shader_names(&picker.preview_appearance().unwrap()),
        Some(vec!["tail".to_owned()])
    );

    picker.apply_command(PickerCommand::Activate).unwrap();
    for command in [PickerCommand::Down, PickerCommand::Activate] {
        picker.apply_command(command).unwrap();
    }
    assert_eq!(picker.screen(), Screen::Appearance);
    assert_eq!(
        shader_names(&picker.desktop.as_ref().unwrap().draft),
        Some(vec!["tail".to_owned()])
    );
}

#[tokio::test]
async fn selecting_a_shader_changes_the_draft_until_ctrl_s_saves_it_with_the_rest() {
    let mut picker = picker();
    let font_size = Some(FontSize::try_new(18).unwrap());
    picker.desktop.as_mut().unwrap().draft.main.font_size = font_size.clone();
    picker.section = Section::Appearance;
    let shader_row = Field::ALL
        .iter()
        .position(|field| *field == Field::Shader)
        .unwrap();
    picker.select_row(shader_row);
    picker.apply_command(PickerCommand::Activate).unwrap();
    for command in [PickerCommand::Down, PickerCommand::Toggle] {
        picker.apply_command(command).unwrap();
    }
    assert!(picker.pending.is_none());
    let draft = &picker.desktop.as_ref().unwrap().draft;
    assert_eq!(shader_names(draft), Some(vec!["tail".to_owned()]));
    assert_eq!(draft.main.font_size, font_size);
    assert_eq!(picker.screen(), Screen::Shaders);

    let save = press(&mut picker, KeyCode::Char('s'), KeyModifiers::CONTROL).unwrap();
    assert_eq!(save, PickerCommand::Save);
    picker.apply_command(save).unwrap();
    assert!(
        picker
            .pending
            .as_ref()
            .is_some_and(|request| request.kind == RequestKind::Mutation)
    );
    assert_eq!(picker.screen(), Screen::Shaders);
}

#[tokio::test]
async fn appearance_rows_edit_the_window_the_window_row_selects() {
    let mut picker = picker();
    picker.section = Section::Appearance;
    let row = |field| Field::ALL.iter().position(|row| *row == field).unwrap();
    picker.select_row(row(Field::EditedWindow));
    picker.apply_command(PickerCommand::Right).unwrap();
    assert_eq!(picker.edited_window, DesktopWindow::Quake);
    picker.apply_command(PickerCommand::Reset).unwrap();
    assert_eq!(picker.edited_window, DesktopWindow::Quake);

    picker.select_row(row(Field::FontSize));
    picker.apply_command(PickerCommand::Left).unwrap();

    picker.select_row(row(Field::Shader));
    picker.apply_command(PickerCommand::Activate).unwrap();
    for command in [PickerCommand::Down, PickerCommand::Toggle] {
        picker.apply_command(command).unwrap();
    }
    assert!(picker.dismiss());
    picker.select_row(row(Field::Animation));
    picker.apply_command(PickerCommand::Right).unwrap();

    let draft = &picker.desktop.as_ref().unwrap().draft;
    assert_eq!(
        window_shader_names(draft, DesktopWindow::Quake),
        Some(vec!["tail".to_owned()])
    );
    assert!(draft.quake.animate.is_some());
    assert!(draft.quake.font_size.is_some());
    for window in [DesktopWindow::Main, DesktopWindow::Ask] {
        assert_eq!(
            *draft.get(window),
            mimux_models::ghostty::WindowAppearance::default()
        );
    }

    picker.apply_command(PickerCommand::Reset).unwrap();
    let draft = &picker.desktop.as_ref().unwrap().draft;
    assert_eq!(draft.quake.animate, None);
    assert!(draft.quake.shaders.is_some());
}

#[test]
fn an_unedited_draft_follows_appearance_saved_elsewhere() {
    let mut picker = picker();
    let mut saved = state();
    saved.appearance.main.opacity = Some(Opacity::try_new(80).unwrap());
    picker.update(saved.clone());
    assert_eq!(picker.desktop.as_ref().unwrap().draft, saved.appearance);

    picker.desktop.as_mut().unwrap().draft.main.padding = Some(Padding::try_new(6).unwrap());
    let edited = picker.desktop.as_ref().unwrap().draft.clone();
    let mut saved_again = saved;
    saved_again.appearance.main.opacity = Some(Opacity::try_new(90).unwrap());
    picker.update(saved_again);
    assert_eq!(picker.desktop.as_ref().unwrap().draft, edited);
}

#[test]
fn the_wheel_moves_the_shader_editor_highlight() {
    let mut picker = picker();
    picker.section = Section::Appearance;
    let shader_row = Field::ALL
        .iter()
        .position(|field| *field == Field::Shader)
        .unwrap();
    picker.select_row(shader_row);
    picker.apply_command(PickerCommand::Activate).unwrap();
    assert_eq!(picker.screen(), Screen::Shaders);

    let wheel = |kind| MouseEvent {
        kind,
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(
        picker.mouse(wheel(MouseEventKind::ScrollDown)),
        Some(PickerCommand::Down)
    );
    assert_eq!(
        picker.mouse(wheel(MouseEventKind::ScrollUp)),
        Some(PickerCommand::Up)
    );
    assert_eq!(picker.selected_row(), shader_row);
}
