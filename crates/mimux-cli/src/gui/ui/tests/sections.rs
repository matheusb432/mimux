//! The section tabs and the Pet, Ask, and Usage sections.

use anyhow::Context as _;

use super::*;
use crate::gui::ui::usage::UsageFeed;

#[test]
fn tab_gaps_and_underlines_are_clickable_and_hover_changes_only_the_target() {
    for (width, height) in [(38, 12), (45, 24), (100, 32)] {
        let mut picker = picker();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| picker.render(frame)).unwrap();
        let tabs: Vec<_> = picker
            .targets
            .iter()
            .copied()
            .filter(|(_, target)| matches!(target, Target::Section(_)))
            .collect();
        let buffer = terminal.backend().buffer();
        let titles: String = (0..width)
            .map(|x| buffer[(x, tabs[0].0.y)].symbol().to_owned())
            .collect();
        for section in Section::ALL {
            assert!(
                titles.contains(section.title())
                    || (section == Section::Appearance && titles.contains("Look")),
                "{titles:?} at {width}"
            );
        }
        for pair in tabs.windows(2) {
            assert_eq!(pair[0].0.right(), pair[1].0.x);
        }
        for (area, target) in tabs {
            let before = terminal.backend().buffer().clone();
            let position = Position::new(area.right() - 1, area.bottom() - 1);
            let mouse = MouseEvent {
                kind: MouseEventKind::Moved,
                column: position.x,
                row: position.y,
                modifiers: KeyModifiers::NONE,
            };
            assert_eq!(picker.mouse(mouse), None);
            assert_eq!(picker.hovered_target(), Some((area, target)));
            terminal.draw(|frame| picker.render(frame)).unwrap();
            assert_ne!(
                terminal.backend().buffer()[position].bg,
                before[position].bg
            );
            assert_eq!(
                terminal.backend().buffer()[(width - 1, 0)],
                before[(width - 1, 0)]
            );
            picker.mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                ..mouse
            });
            assert_eq!(Target::Section(picker.section), target);
        }
    }
}

#[test]
fn pet_settings_follow_the_pet_and_send_keyboard_and_mouse_changes() -> anyhow::Result<()> {
    use std::os::unix::net::UnixDatagram;

    use mimux_client::local_server::pet_control;
    use mimux_wire::pet::{
        Attachment, DeskRequest, DeskSettings, FloorChoice, PetLook, Scale, WalkingChoice,
        WidgetScale, WidgetStyle,
    };

    let directory = tempfile::tempdir()?;
    let socket = UnixDatagram::bind(directory.path().join(pet_control::SOCKET_FILE_NAME))?;
    socket.set_read_timeout(Some(Duration::from_secs(1)))?;
    let settings = DeskSettings {
        is_pet_visible: true,
        is_usage_visible: true,
        scale: Scale::One,
        look: PetLook::VioletRadioBot,
        usage_style: WidgetStyle::Card,
        usage_attachment: Attachment::Free,
        is_usage_five_hour_shown: false,
        usage_scale: WidgetScale::ONE,
        floor: FloorChoice::ScreenBottom,
        walking: WalkingChoice::DefaultWidth,
    };
    let path = directory.path().join(pet_control::SETTINGS_FILE_NAME);
    std::fs::write(&path, serde_json::to_vec(&settings)?)?;
    let mut picker = picker();
    picker.pet = PetSection::new(Some(directory.path().to_owned()));
    picker.section = Section::Usage;
    let show = press(&mut picker, KeyCode::Char('5'), KeyModifiers::NONE).unwrap();
    picker.apply_command(show)?;
    assert_eq!(picker.section, Section::Pet);
    assert!(row_text(&mut picker, 0).contains("Shown"));
    picker.select_row(1);
    let change = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
    picker.apply_command(change)?;
    let mut bytes = [0; 1024];
    let count = socket.recv(&mut bytes)?;
    assert_eq!(
        serde_json::from_slice::<DeskRequest>(&bytes[..count])?,
        DeskRequest::SetScale {
            scale: Scale::OneAndHalf
        }
    );

    picker.select_row(2);
    assert!(row_text(&mut picker, 2).contains("Pet look"));
    assert_pet_choices_fit(&mut picker)?;
    for (key, look) in [
        (KeyCode::Left, PetLook::CoralOwl),
        (KeyCode::Right, PetLook::VioletRadioBot),
        (KeyCode::Right, PetLook::MintSprout),
    ] {
        let change = press(&mut picker, key, KeyModifiers::NONE).unwrap();
        picker.apply_command(change)?;
        let count = socket.recv(&mut bytes)?;
        assert_eq!(
            serde_json::from_slice::<DeskRequest>(&bytes[..count])?,
            DeskRequest::SetLook { look }
        );
        assert!(row_text(&mut picker, 2).contains(look.label()));
    }
    let action = picker
        .click(Target::Adjust {
            row: 9,
            forward: true,
        })
        .unwrap();
    picker.apply_command(action)?;
    let count = socket.recv(&mut bytes)?;
    assert_eq!(
        serde_json::from_slice::<DeskRequest>(&bytes[..count])?,
        DeskRequest::SetUsageVisible { is_visible: false }
    );
    std::fs::write(
        &path,
        serde_json::to_vec(&DeskSettings {
            scale: Scale::Half,
            ..settings
        })?,
    )?;
    picker.pet.refresh();
    assert!(row_text(&mut picker, 1).contains("50%"));
    std::fs::remove_file(path)?;
    picker.pet.refresh();
    assert!(picker.pet.settings.is_none());
    assert!(picker.pet.apply(0, true, true).is_err());
    assert!(screen_text(&mut picker).contains("Mimo is not running"));

    let waiting = directory.path().join(pet_control::MONITOR_WAIT_FILE_NAME);
    std::fs::write(&waiting, std::process::id().to_string())?;
    assert!(picker.pet.refresh());
    assert!(screen_text(&mut picker).contains("Mimo will appear when one wakes"));
    let refused = picker.pet.apply(0, true, true).unwrap_err();
    assert_eq!(refused.to_string(), pet_control::MONITOR_WAKE_NOTICE);
    Ok(())
}

fn assert_pet_choices_fit(picker: &mut Picker) -> anyhow::Result<()> {
    for (width, height) in [(38, 12), (45, 24), (100, 32)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height))?;
        terminal.draw(|frame| picker.render(frame))?;
        let area = Rect::new(0, 0, width, height);
        let buffer = terminal.backend().buffer();
        assert!(area.rows().any(|row| {
            row.positions()
                .map(|position| buffer[position].symbol())
                .collect::<String>()
                .contains("Violet radio bot")
        }));
        assert!(
            picker
                .targets
                .iter()
                .all(|(target, _)| target.intersection(area) == *target)
        );
    }
    Ok(())
}

#[test]
fn ask_shows_the_configured_launcher_and_arrows_and_clicks_save_another() -> anyhow::Result<()> {
    use mimux_models::ask::AskLauncher;

    let directory = tempfile::tempdir()?;
    let configuration = directory.path().join("config.toml");
    let launcher = |name: &str| AskLauncher::try_new(name.to_owned()).unwrap();
    let mut picker = picker();
    picker.ask = AskSection::new(
        configuration.clone(),
        vec![launcher("claude"), launcher("claude-alt")],
    );
    picker.section = Section::Pet;
    let show = press(&mut picker, KeyCode::Char('6'), KeyModifiers::NONE).unwrap();
    picker.apply_command(show)?;
    assert_eq!(picker.section, Section::Ask);
    assert!(row_text(&mut picker, 0).contains("claude"));

    let change = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
    picker.apply_command(change)?;
    assert_eq!(
        std::fs::read_to_string(&configuration)?,
        "[ask]\nlauncher = \"claude-alt\"\n"
    );
    assert!(row_text(&mut picker, 0).contains("claude-alt"));
    for (width, height) in [(38, 12), (45, 24), (100, 32)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height))?;
        terminal.draw(|frame| picker.render(frame))?;
        let area = Rect::new(0, 0, width, height);
        assert!(
            picker
                .targets
                .iter()
                .all(|(target, _)| target.intersection(area) == *target)
        );
    }
    let action = picker
        .click(Target::Adjust {
            row: 0,
            forward: false,
        })
        .unwrap();
    picker.apply_command(action)?;
    assert_eq!(
        std::fs::read_to_string(&configuration)?,
        "[ask]\nlauncher = \"claude\"\n"
    );
    Ok(())
}

#[test]
fn usage_lists_the_subagents_row_below_agent_rows_and_arrows_save_it() -> anyhow::Result<()> {
    use mimux_client::local_server::usage_display;
    use mimux_wire::usage_display::SidebarSubagentMark;

    let home = tempfile::tempdir()?;
    let mut picker = picker();
    let (state, section) = usage::tests::section_in(&home);
    picker.usage = section;
    for _ in 0..2 {
        let next = press(&mut picker, KeyCode::Tab, KeyModifiers::NONE).unwrap();
        picker.apply_command(next)?;
    }
    let usage = press(&mut picker, KeyCode::Char('4'), KeyModifiers::NONE).unwrap();
    picker.apply_command(usage)?;
    let down = press(&mut picker, KeyCode::Down, KeyModifiers::NONE).unwrap();
    picker.apply_command(down)?;
    let orbit = row_text(&mut picker, 1);
    for expected in ["Subagents", "Orbiting sparks", "circle the project icon"] {
        assert!(orbit.contains(expected), "{orbit:?} lacks {expected:?}");
    }

    let right = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
    picker.apply_command(right)?;

    assert_eq!(
        usage_display::read_choices(&state).subagent_mark,
        SidebarSubagentMark::Trail
    );
    let trail = row_text(&mut picker, 1);
    for expected in ["Spark trail", "follow the session's name"] {
        assert!(trail.contains(expected), "{trail:?} lacks {expected:?}");
    }
    Ok(())
}

#[test]
fn usage_lists_agent_rows_the_sidebar_and_a_lone_account_and_arrows_and_clicks_save_them()
-> anyhow::Result<()> {
    use mimux_client::local_server::usage_display;
    use mimux_models::{agents::AgentHarness, claude_usage::ClaudeAccountName};
    use mimux_wire::usage_display::{AccountVisibility, SidebarAgentRows, SidebarUsageWindows};

    let home = tempfile::tempdir()?;
    let mut picker = picker();
    let (state, section) = usage::tests::section_in(&home);
    picker.usage = section;
    for _ in 0..2 {
        let next = press(&mut picker, KeyCode::Tab, KeyModifiers::NONE).unwrap();
        picker.apply_command(next)?;
    }
    let usage = press(&mut picker, KeyCode::Char('4'), KeyModifiers::NONE).unwrap();
    picker.apply_command(usage)?;
    assert_eq!(picker.section, Section::Usage);
    assert_eq!(picker.screen(), Screen::Usage);
    let agent_rows = row_text(&mut picker, 0);
    for expected in ["Agent rows", "Detailed", "how it ended"] {
        assert!(
            agent_rows.contains(expected),
            "{agent_rows:?} lacks {expected:?}"
        );
    }
    let right = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
    picker.apply_command(right)?;
    assert_eq!(
        usage_display::read_choices(&state).agent_rows,
        SidebarAgentRows::Compact
    );
    // Past the Subagents row, which its own test covers.
    let down = press(&mut picker, KeyCode::Down, KeyModifiers::NONE).unwrap();
    picker.apply_command(down)?;
    picker
        .usage
        .follow(UsageFeed::Following(usage::tests::snapshot(&[(
            "main",
            AgentHarness::ClaudeCode,
            usage::tests::sampled(),
        )])));
    let down = press(&mut picker, KeyCode::Down, KeyModifiers::NONE).unwrap();
    picker.apply_command(down)?;
    let main = ClaudeAccountName::try_new("main".to_owned())?;
    let saved = || usage_display::read_accounts_shown(&state).visibility(&main);

    let sidebar = row_text(&mut picker, 2);
    for expected in ["Sidebar usage", "Fuller window", "whichever is fuller"] {
        assert!(sidebar.contains(expected), "{sidebar:?} lacks {expected:?}");
    }
    let right = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
    picker.apply_command(right)?;
    assert_eq!(
        usage_display::read_choices(&state).sidebar_windows,
        SidebarUsageWindows::WeekWithFiveHour
    );
    let week = row_text(&mut picker, 2);
    assert!(week.contains("Week, 5h beside"), "{week:?}");
    let down = press(&mut picker, KeyCode::Down, KeyModifiers::NONE).unwrap();
    picker.apply_command(down)?;
    let shown = row_text(&mut picker, 3);
    for expected in ["main", "Claude", "Show", "shown · current"] {
        assert!(shown.contains(expected), "{shown:?} lacks {expected:?}");
    }
    let right = press(&mut picker, KeyCode::Right, KeyModifiers::NONE).unwrap();
    picker.apply_command(right)?;
    assert_eq!(saved(), AccountVisibility::Hide);
    let hidden = row_text(&mut picker, 3);
    assert!(
        hidden.contains("Hide") && hidden.contains("hidden"),
        "{hidden:?}"
    );
    let previous = picker
        .targets
        .iter()
        .find_map(|(_, target)| {
            matches!(
                target,
                Target::Adjust {
                    row: 3,
                    forward: false
                }
            )
            .then_some(*target)
        })
        .context("the row offers its previous choice")?;
    let left = picker.click(previous).unwrap();
    picker.apply_command(left)?;
    assert_eq!(saved(), AccountVisibility::Show);
    assert!(picker.notice.is_none());
    picker.selected_rows[Section::Usage.index()] = 5;
    picker.follow_usage_feed(UsageFeed::Following(usage::tests::snapshot(&[])));
    assert_eq!(picker.selected_row(), 1);
    Ok(())
}
