//! Register a project in the active profile and manage its layout without leaving its settings.
use anyhow::{Result, ensure};
use mimux_client::request;
use mimux_e2e::{app::ServerOptions, evidence::Recording, handles, spec::Spec, terminal};
use mimux_wire::pb;
use playwright_rs::{
    expect, expect_page,
    protocol::{AriaRole, SelectOption},
};

use crate::support::{
    TerminalSwipeDirection, get_button, get_button_within, get_dialog, swipe_terminal,
};

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "Verifies inheritance, an override, and shared component propagation as one workflow."
)]
async fn profile_layout_defaults_and_project_overrides_share_components() -> Result<()> {
    use mimux_e2e::app::{ProfileFileFilterSeed, TrackedProjectSeed};
    let home = tempfile::tempdir()?;
    let project_path = home.path().join("work");
    std::fs::create_dir(&project_path)?;
    let mut options = ServerOptions::tracked_profile(
        "Work",
        vec![TrackedProjectSeed::new(
            &project_path,
            "WRK",
            "Work project",
            "work",
        )],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    options.multiplexer = Some(mimux_e2e::fixtures::tmux(&["work", "scratch"])?);
    let spec = Spec::start("workspace_layout_inheritance", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        let errors = mimux_e2e::console::capture_errors(page).await?;
        let server = &spec.server;
        let client = server.client().await?;
        let keybar = client
            .terminal_actions()
            .create_terminal_keybar(request(pb::CreateTerminalKeybarRequest {
                title: "Quiet keys".into(),
                actions: vec![],
            }))
            .await?
            .into_inner()
            .terminal_keybar_id;
        let layout = client
            .terminal_actions()
            .create_terminal_layout(request(pb::CreateTerminalLayoutRequest {
                configuration: Some(pb::TerminalLayoutConfiguration {
                    title: "Quiet".into(),
                    icon: "terminal".into(),
                    color: "#f47700".into(),
                    cmd_palette_menu_id: 1,
                    terminal_keybar_id: keybar,
                    terminal_controls_id: 1,
                }),
            }))
            .await?
            .into_inner()
            .terminal_layout_id;
        server.authorize(page).await?;
        page.goto(&server.origin(), None).await?;
        get_button(page, "Profile settings").click(None).await?;
        page.get_by_test_id("profile-terminal-layout")
            .select_option(SelectOption::Value(layout.to_string()), None)
            .await?;
        get_button(page, "Save").click(None).await?;
        expect(get_button(page, "Save")).to_be_disabled().await?;
        expect(page.locator(".ui-toast")).to_have_count(0).await?;
        Recording::new(spec.session.engine, "profile-workspace-settings")?
            .finish(page, true)
            .await?;
        get_button(page, "Back").click(None).await?;
        page.locator(handles::session_button("work"))
            .click(None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        let keys = page
            .get_by_test_id("terminal-keybar")
            .get_by_role(AriaRole::Button, None);
        expect(keys.clone()).to_have_count(0).await?;

        terminal::open_controls(page).await?;
        get_button(page, "Settings").click(None).await?;
        let project_layout = page.get_by_test_id("project-terminal-layout");
        project_layout
            .select_option(SelectOption::Value("1".into()), None)
            .await?;
        get_button(page, "Save changes").click(None).await?;
        expect(get_button(page, "Save changes"))
            .to_be_disabled()
            .await?;
        terminal::open_controls(page).await?;
        get_button(page, "Terminal").click(None).await?;
        expect(keys.clone()).not().to_have_count(0).await?;

        terminal::open_controls(page).await?;
        get_button(page, "Settings").click(None).await?;
        project_layout
            .select_option(SelectOption::Value(String::new()), None)
            .await?;
        get_button(page, "Save changes").click(None).await?;
        expect(get_button(page, "Save changes"))
            .to_be_disabled()
            .await?;
        terminal::open_controls(page).await?;
        get_button(page, "Terminal").click(None).await?;
        expect(keys.clone()).to_have_count(0).await?;
        client
            .terminal_actions()
            .replace_terminal_keybar(request(pb::ReplaceTerminalKeybarRequest {
                terminal_keybar_id: keybar,
                title: None,
                actions: vec![1],
            }))
            .await?;
        page.reload(None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(keys).to_have_count(1).await?;
        terminal::open_controls(page).await?;
        get_button(page, "Profile overview").click(None).await?;
        get_button(page, "Other sessions").click(None).await?;
        page.locator(handles::session_button("scratch"))
            .click(None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        terminal::open_controls(page).await?;
        expect(get_button(page, "Files")).to_be_hidden().await?;
        expect(get_button(page, "Settings")).to_be_hidden().await?;
        expect(
            page.get_by_test_id("terminal-keybar")
                .get_by_role(AriaRole::Button, None),
        )
        .to_have_count(1)
        .await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "Keeps one complete workspace journey in user interaction order."
)]
async fn project_creation_and_contextual_layouts_stay_in_the_workspace() -> Result<()> {
    let home = tempfile::tempdir()?;
    let project_path = home.path().join("notes");
    std::fs::create_dir(&project_path)?;
    std::fs::write(project_path.join("note.txt"), "workspace files")?;
    let options = ServerOptions {
        home: Some(home.path().to_owned()),
        multiplexer: Some(mimux_e2e::fixtures::tmux(&[])?),
        ..ServerOptions::default()
    };
    let spec = Spec::start("workspace_journey", options).await?;
    let outcome = async {
        let page = &spec.session.page;
        let errors = mimux_e2e::console::capture_errors(page).await?;
        let server = &spec.server;
        server.authorize(page).await?;
        page.goto(&server.origin(), None).await?;
        expect(
            page.get_by_role(
                AriaRole::Heading,
                Some(
                    playwright_rs::protocol::GetByRoleOptions::default()
                        .name("Default")
                        .exact(true),
                ),
            ),
        )
        .to_be_visible()
        .await?;
        expect(get_button(page, "New project"))
            .to_be_visible()
            .await?;
        Recording::new(spec.session.engine, "profile-workspace-home")?
            .finish(page, true)
            .await?;
        get_button(page, "New project").click(None).await?;
        page.locator(handles::PROJECT_FOLDER_PICKER)
            .click(None)
            .await?;
        let picker = page.get_by_role(AriaRole::Dialog, None);
        get_button_within(&picker, "Search folders")
            .click(None)
            .await?;
        let search = picker.get_by_role(AriaRole::Searchbox, None);
        search.fill(&project_path.to_string_lossy(), None).await?;
        search.press("Enter", None).await?;
        get_button_within(&picker, "Choose this folder")
            .click(None)
            .await?;
        expect(picker).to_be_hidden().await?;
        page.get_by_label("Project ID", true)
            .fill("NTS", None)
            .await?;
        page.get_by_label("Display name", true)
            .fill("Notes", None)
            .await?;
        get_button(page, "Create project").click(None).await?;
        expect(page.locator(handles::session_button("nts")))
            .to_be_visible()
            .await?;
        expect(page.locator(".ui-toast")).to_have_count(0).await?;
        Recording::new(spec.session.engine, "profile-workspace-projects")?
            .finish(page, true)
            .await?;
        let client = server.client().await?;
        let profile = client
            .profiles()
            .get_active_profile(request(pb::GetActiveProfileRequest {}))
            .await?
            .into_inner()
            .profile
            .unwrap();
        ensure!(
            profile
                .projects
                .iter()
                .any(|project| project.project_id == "NTS")
        );

        page.locator(handles::session_button("nts"))
            .click(None)
            .await?;
        get_button(page, "Create").click(None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        terminal::open_controls(page).await?;
        get_button(page, "Create session nts-1").click(None).await?;
        expect_page(page)
            .to_have_url(&server.url("/workspaces/projects/nts/2/terminal"))
            .await?;
        terminal::open_controls(page).await?;
        expect(get_button(page, "Terminal"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        get_button(page, "Files").click(None).await?;
        expect(page.locator(handles::file_row("note.txt")))
            .to_be_visible()
            .await?;
        terminal::open_controls(page).await?;
        get_button(page, "Create session nts-2").click(None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        swipe_terminal(page, TerminalSwipeDirection::Right).await?;
        expect_page(page)
            .to_have_url(&server.url("/workspaces/projects/nts/2/files"))
            .await?;
        terminal::open_controls(page).await?;
        get_button(page, "nts").click(None).await?;
        expect_page(page)
            .to_have_url(&server.url("/workspaces/projects/nts/1/terminal"))
            .await?;
        terminal::open_controls(page).await?;
        get_button(page, "nts-1").click(None).await?;
        expect_page(page)
            .to_have_url(&server.url("/workspaces/projects/nts/2/files"))
            .await?;
        expect(page.locator(handles::file_row("note.txt")))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::TERMINAL_TABS))
            .to_be_visible()
            .await?;
        Recording::new(spec.session.engine, "project-workspace-files")?
            .finish(page, true)
            .await?;
        page.goto(&server.origin(), None).await?;
        expect_page(page)
            .to_have_url(&server.url("/workspaces/projects/nts/2/files"))
            .await?;
        expect(page.locator(handles::file_row("note.txt")))
            .to_be_visible()
            .await?;
        terminal::open_controls(page).await?;
        expect(get_button(page, "Files"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        get_button(page, "Settings").click(None).await?;
        get_button(page, "New layout").click(None).await?;
        let editor = get_dialog(page, "Terminal layout");
        editor
            .get_by_test_id("terminal-layout-title")
            .fill("Notes layout", None)
            .await?;
        editor
            .get_by_test_id("terminal-layout-menu")
            .select_option(SelectOption::Value("1".into()), None)
            .await?;
        editor
            .get_by_test_id("terminal-layout-keybar")
            .select_option(SelectOption::Value("1".into()), None)
            .await?;
        editor
            .get_by_test_id("terminal-layout-save")
            .click(None)
            .await?;
        expect(editor.get_by_text("Notes layout", true))
            .to_be_visible()
            .await?;
        get_button_within(&editor, "Change keybar")
            .click(None)
            .await?;
        let chooser = get_dialog(page, "Choose keybar");
        get_button_within(&chooser, "New keybar")
            .click(None)
            .await?;
        chooser
            .get_by_label("Title", true)
            .fill("Notes keys", None)
            .await?;
        get_button_within(&chooser, "Create").click(None).await?;
        expect(chooser).to_be_hidden().await?;
        expect(get_button_within(&editor, "Change keybar"))
            .to_contain_text("Notes keys")
            .await?;
        expect(page.locator(".ui-toast")).to_have_count(0).await?;
        Recording::new(spec.session.engine, "project-workspace-layout-editor")?
            .finish(page, true)
            .await?;
        get_button_within(&editor, "Back").click(None).await?;
        expect(editor).to_be_hidden().await?;
        get_button(page, "Save changes").click(None).await?;
        expect(get_button(page, "Save changes"))
            .to_be_disabled()
            .await?;
        let project = client
            .projects()
            .get_project(request(pb::GetProjectRequest {
                project_id: "NTS".into(),
            }))
            .await?
            .into_inner()
            .project
            .unwrap();
        let saved_layout = project.terminal_layout.unwrap().terminal_layout_id;
        ensure!(saved_layout.is_some());
        expect(page.get_by_test_id("project-terminal-layout"))
            .to_have_value(&saved_layout.unwrap().to_string())
            .await?;
        expect(get_button(page, "Edit layout"))
            .to_be_enabled()
            .await?;
        expect(page.locator(".ui-toast")).to_have_count(0).await?;
        Recording::new(spec.session.engine, "project-workspace-settings")?
            .finish(page, true)
            .await?;
        terminal::open_controls(page).await?;
        get_button(page, "Terminal").click(None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}
