//! Tab titles, project sessions the picker opens, and where a new tab starts.

use super::*;

/// Titles `quake`, which runs `vim`, `notes.md` in this machine's pane scans.
fn titled_quake(executables: &Path) {
    panes_listing(executables, r"printf '%%7\tquake\t1\tvim\tnotes.md\n'");
}

#[tokio::test(flavor = "multi_thread")]
async fn tabs_follow_the_shared_tab_title_setting() {
    let mut fixture = Fixture::start_quake_with(titled_quake, "").await;
    fixture.quake_attached().await;
    let label = |shell: &WindowShell| shell.tab_row().first().map(|entry| entry.label.clone());
    assert_eq!(
        label(&fixture.window.shell).unwrap().program,
        None,
        "the default setting names the session alone"
    );
    let mut settings = fixture.client.system_settings();
    fixture
        .window
        .during(
            settings.set_terminal_tab_title_mode(pb::SetTerminalTabTitleModeRequest {
                terminal_tab_title_mode: pb::TerminalTabTitleMode::NameAndTerminal.into(),
            }),
        )
        .await
        .unwrap();
    let titled = TabLabel {
        primary: "quake".to_owned(),
        program: Some("notes.md".to_owned()),
    };
    fixture
        .window
        .until("titled the tab after its program", |shell| {
            label(shell).as_ref() == Some(&titled)
        })
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_picker_opens_project_sessions_without_saving_profile_tabs() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    let mut list = QuakeList::default();
    activate_row(
        &mut fixture.window.shell,
        &mut list,
        "Attach a running session",
    );
    fixture
        .window
        .until("showed the picker over the quake", |shell| {
            shell
                .palette_view()
                .is_some_and(|view| view.page == PalettePage::Sessions && !view.rows.is_empty())
        })
        .await;
    let shell = &mut fixture.window.shell;
    shell.palette_command(PaletteCommand::SetText("gamma".to_owned()));
    let row = shell
        .palette_view()
        .unwrap()
        .selected_row()
        .unwrap()
        .clone();
    assert_eq!(
        (row.title.text.as_str(), row.verb.as_str(), row.dimmed),
        ("gamma", "Attach", false),
        "a project outside Work opens as it is"
    );
    shell.palette_command(PaletteCommand::Activate);
    fixture
        .window
        .until("attached gamma in the quake", |shell| {
            shell.palette_view().is_none()
                && quake_keys(shell) == ["quake:quake", "quake:gamma"]
                && selected(shell) == tab(shell, "gamma")
                && shows(shell, "gamma", "ATTACHED gamma")
        })
        .await;
    assert_eq!(work_saved(&mut fixture).await, ["beta", "alpha"]);
    let profile = fixture.work;
    assert_eq!(fixture.profile_projects(profile).await, ["BET", "ALP"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_tab_starts_beside_a_scratch_tab_or_in_a_project_tab_s_project() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    let mut list = QuakeList::default();
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::NewTab,
    );
    fixture
        .window
        .until("started and showed another scratch session", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:quake-1"]
                && selected(shell) == tab(shell, "quake-1")
                && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;

    activate_row(&mut fixture.window.shell, &mut list, "New shell in alpha");
    fixture
        .window
        .until(
            "started a shell in alpha beside its running session",
            |shell| {
                quake_keys(shell) == ["quake:quake", "quake:quake-1", "quake:alpha-1"]
                    && selected(shell) == tab(shell, "alpha-1")
                    && shows(shell, "alpha-1", "ATTACHED alpha-1")
            },
        )
        .await;
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::NewTab,
    );
    fixture
        .window
        .until("started the next shell in alpha", |shell| {
            quake_keys(shell)
                == [
                    "quake:quake",
                    "quake:quake-1",
                    "quake:alpha-1",
                    "quake:alpha-2",
                ]
                && selected(shell) == tab(shell, "alpha-2")
                && shows(shell, "alpha-2", "ATTACHED alpha-2")
        })
        .await;
    let alpha = fixture.project_directory("alpha");
    for shell in ["alpha-1", "alpha-2"] {
        assert_eq!(
            started_in(&fixture, shell)
                .map(std::path::PathBuf::from)
                .as_ref(),
            Some(&alpha),
            "{}",
            fixture.tmux_calls()
        );
    }
    assert_eq!(
        list.view(&QuakeContext::from_shell(&fixture.window.shell)),
        None,
        "a new tab leaves the list closed"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_tab_starts_right_after_the_shown_tab_and_a_shell_row_after_its_machine_s_last() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    let mut list = QuakeList::default();
    activate_row(&mut fixture.window.shell, &mut list, "New shell in alpha");
    fixture
        .window
        .until("started alpha-1 after quake", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:alpha-1"]
                && shows(shell, "alpha-1", "ATTACHED alpha-1")
        })
        .await;

    // A new tab on quake, which alpha-1 follows, goes right after quake.
    let id = tab(&fixture.window.shell, "quake").unwrap();
    fixture.window.shell.select(id);
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::NewTab,
    );
    fixture
        .window
        .until("started quake-1 right after quake", |shell| {
            quake_keys(shell) == ["quake:quake", "quake:quake-1", "quake:alpha-1"]
                && selected(shell) == tab(shell, "quake-1")
                && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;

    // A shell row's session goes after its machine's last, whichever tab shows.
    activate_row(&mut fixture.window.shell, &mut list, "New shell in alpha");
    fixture
        .window
        .until("started alpha-2 after the last tab", |shell| {
            quake_keys(shell)
                == [
                    "quake:quake",
                    "quake:quake-1",
                    "quake:alpha-1",
                    "quake:alpha-2",
                ]
                && shows(shell, "alpha-2", "ATTACHED alpha-2")
        })
        .await;

    let id = tab(&fixture.window.shell, "alpha-1").unwrap();
    fixture.window.shell.select(id);
    list_command(
        &mut fixture.window.shell,
        &mut list,
        QuakeListCommand::NewTab,
    );
    fixture
        .window
        .until("started alpha-3 right after alpha-1", |shell| {
            quake_keys(shell)
                == [
                    "quake:quake",
                    "quake:quake-1",
                    "quake:alpha-1",
                    "quake:alpha-3",
                    "quake:alpha-2",
                ]
                && selected(shell) == tab(shell, "alpha-3")
                && shows(shell, "alpha-3", "ATTACHED alpha-3")
        })
        .await;
}
