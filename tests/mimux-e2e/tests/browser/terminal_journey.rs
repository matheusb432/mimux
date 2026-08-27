//! Persistent terminal sessions across tab and application navigation.

use std::path::Path;

use anyhow::{Result, ensure};
use mimux_client::{MimuxClient, request};
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console, handles, terminal,
};
use mimux_wire::v1::{
    CommandPaletteBuiltInAction, GetProfileCommandPaletteRequest,
    ReplaceProfileCommandPaletteRequest, command_palette_menu_target,
};
use playwright_rs::{Page, expect, expect_page, protocol::SelectOption};

use crate::support::{
    Spec, TerminalSwipeDirection, attribute_values, dialog, filter_has_text, focus_terminal,
    focus_terminal_session, get_button, get_button_within, open_terminal_command_palette,
    swipe_terminal, swipe_terminal_two_finger,
};

const ALPHA_SESSION: &str = "alpha_work";
const BETA_SESSION: &str = "beta_work";
const GAMMA_SESSION: &str = "gamma_work";
const TERMINAL_CAPACITY: usize = 8;
const TERMINAL_CAPACITY_PROJECT_IDS: [&str; TERMINAL_CAPACITY + 1] =
    ["PA", "PB", "PC", "PD", "PE", "PF", "PG", "PH", "PI"];

async fn configure_new_session_action(server: &app::ServerProcess) -> Result<()> {
    let client = MimuxClient::connect(server.origin()).await?;
    let mut palette = client
        .command_palette()
        .get_profile_command_palette(request(GetProfileCommandPaletteRequest {
            profile_name: "work".to_owned(),
        }))
        .await?
        .into_inner()
        .command_palette
        .ok_or_else(|| anyhow::anyhow!("profile command palette response is empty"))?;
    let mut replaced = false;
    for menu in &mut palette.menus {
        for entry in &mut menu.entries {
            if entry.value
                == Some(command_palette_menu_target::Value::BuiltInAction(
                    CommandPaletteBuiltInAction::Reconnect.into(),
                ))
            {
                entry.value = Some(command_palette_menu_target::Value::BuiltInAction(
                    CommandPaletteBuiltInAction::CreateProjectSession.into(),
                ));
                replaced = true;
            }
        }
    }
    ensure!(replaced, "default command palette has no reconnect action");

    client
        .command_palette()
        .replace_profile_command_palette(request(ReplaceProfileCommandPaletteRequest {
            profile_name: "work".to_owned(),
            root_command_palette_menu_id: palette.root_command_palette_menu_id,
            menus: palette.menus,
        }))
        .await?;
    Ok(())
}

fn grouped_project_server_options(workspace: &Path) -> Result<ServerOptions> {
    let projects = [
        ("atlas", "ATL", "atlas", "atlas"),
        ("beacon", "BCN", "beacon", "beacon"),
        ("comet", "CMT", "comet", "comet"),
        ("delta", "DLT", "delta", "delta"),
    ]
    .into_iter()
    .map(|(directory, project_id, display_name, session_name)| {
        let path = workspace.join(directory);
        std::fs::create_dir(&path)?;
        Ok(TrackedProjectSeed::new(
            path,
            project_id,
            display_name,
            session_name,
        ))
    })
    .collect::<Result<Vec<_>>>()?;
    ServerOptions::tracked_profile("work", projects, ProfileFileFilterSeed::ProfileProjects)
}

async fn close_grouped_project_and_reopen(
    page: &Page,
    server: &app::ServerProcess,
    delta_url: &str,
) -> Result<()> {
    swipe_terminal(page, TerminalSwipeDirection::Right).await?;
    expect_page(page)
        .to_have_url(&server.url("/terminal?term=atlas"))
        .await?;
    page.locator(handles::terminal_tab("delta"))
        .click(None)
        .await?;
    expect_page(page).to_have_url(delta_url).await?;
    get_button(page, "Close terminal tab").click(None).await?;
    expect_page(page)
        .to_have_url(&server.url("/terminal?term=atlas"))
        .await?;
    page.locator(handles::TERMINAL_PICKER_NAVIGATION)
        .click(None)
        .await?;
    let delta_picker_row = page.locator(handles::session_button("delta"));
    expect(filter_has_text(&delta_picker_row, "Ready"))
        .to_be_visible()
        .await?;
    delta_picker_row.click(None).await?;
    expect_page(page).to_have_url(delta_url).await?;
    let selector = page.locator(handles::PROJECT_SESSION_SELECTOR);
    expect(selector.clone()).to_be_visible().await?;
    selector.select_option(SelectOption::Index(1), None).await?;
    expect_page(page)
        .to_have_url(&server.url("/terminal?term=delta-1"))
        .await?;
    let delta_tab = page.locator(handles::terminal_tab("delta"));
    expect(delta_tab.get_by_text("delta-1", true))
        .to_be_visible()
        .await?;
    expect(delta_tab.get_by_text("2/3", true))
        .to_have_count(0)
        .await?;
    expect(page.locator(handles::TERMINAL_TAB_ITEM))
        .to_have_count(4)
        .await?;
    Ok(())
}

/// A user can keep multiple tracked terminals interactive while navigating through the app.
#[tokio::test]
async fn tracked_terminals_survive_tab_and_application_navigation() -> Result<()> {
    let Some(spec) = Spec::start("terminal_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let alpha_path = workspace.path().join("alpha");
        let beta_path = workspace.path().join("beta");
        let gamma_path = workspace.path().join("gamma");
        std::fs::create_dir(&alpha_path)?;
        std::fs::create_dir(&beta_path)?;
        std::fs::create_dir(&gamma_path)?;
        std::fs::write(alpha_path.join("alpha.txt"), "alpha file\n")?;
        std::fs::write(beta_path.join("beta.txt"), "beta file\n")?;

        let options = ServerOptions::tracked_profile(
            "work",
            vec![
                TrackedProjectSeed::new(&alpha_path, "ALP", "alpha", ALPHA_SESSION),
                TrackedProjectSeed::new(&beta_path, "BET", "beta", BETA_SESSION),
                TrackedProjectSeed::new(&gamma_path, "GAM", "gamma", GAMMA_SESSION),
            ],
            ProfileFileFilterSeed::ProfileProjects,
        )?;
        let server = app::start(options).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        page.goto(&server.url(&format!("/?term={ALPHA_SESSION}")), None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::TERMINAL_TAB_ITEM))
            .to_have_count(3)
            .await?;
        assert_eq!(
            attribute_values(&page.locator(handles::TERMINAL_TAB_ITEM), "data-tab-name").await?,
            [ALPHA_SESSION, BETA_SESSION, GAMMA_SESSION]
        );

        focus_terminal_session(page, ALPHA_SESSION).await?;
        page.keyboard().type_text("alpha-kept", None).await?;
        terminal::expect_buffer_contains(page, "alpha-kept").await?;

        page.locator(handles::terminal_tab(GAMMA_SESSION))
            .click(None)
            .await?;
        focus_terminal_session(page, GAMMA_SESSION).await?;
        page.keyboard().type_text("gamma-kept", None).await?;
        terminal::expect_buffer_contains(page, "gamma-kept").await?;

        page.locator(handles::terminal_tab(BETA_SESSION))
            .click(None)
            .await?;
        focus_terminal_session(page, BETA_SESSION).await?;
        page.keyboard().type_text("beta-kept", None).await?;
        terminal::expect_buffer_contains(page, "beta-kept").await?;

        page.locator(handles::terminal_tab(GAMMA_SESSION))
            .click(None)
            .await?;
        terminal::expect_buffer_contains(page, "gamma-kept").await?;

        swipe_terminal(page, TerminalSwipeDirection::Right).await?;
        expect_page(page)
            .to_have_url(&server.url(&format!("/terminal?term={BETA_SESSION}")))
            .await?;
        terminal::expect_buffer_contains(page, "beta-kept").await?;

        swipe_terminal(page, TerminalSwipeDirection::Left).await?;
        expect_page(page)
            .to_have_url(&server.url(&format!("/terminal?term={GAMMA_SESSION}")))
            .await?;
        terminal::expect_buffer_contains(page, "gamma-kept").await?;

        swipe_terminal(page, TerminalSwipeDirection::Right).await?;
        expect_page(page)
            .to_have_url(&server.url(&format!("/terminal?term={BETA_SESSION}")))
            .await?;
        terminal::expect_buffer_contains(page, "beta-kept").await?;

        page.locator(handles::TERMINAL_PICKER_NAVIGATION)
            .click(None)
            .await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.locator(handles::file_row("alpha")))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::file_row("beta")))
            .to_be_visible()
            .await?;

        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
        page.locator(handles::session_button(BETA_SESSION))
            .click(None)
            .await?;
        terminal::expect_buffer_contains(page, "beta-kept").await?;
        focus_terminal_session(page, BETA_SESSION).await?;
        page.keyboard()
            .type_text("beta-after-navigation", None)
            .await?;
        terminal::expect_buffer_contains(page, "beta-after-navigation").await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

/// A user creates project-local sessions separately, then selects them by tap or vertical swipe.
#[tokio::test]
async fn project_tabs_group_created_sessions_without_creation_navigation() -> Result<()> {
    let Some(spec) = Spec::start("terminal_grouped_project_sessions").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let options = grouped_project_server_options(workspace.path())?;
        let server = app::start(options).await?;
        configure_new_session_action(&server).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let delta_url = server.url("/terminal?term=delta");

        page.goto(&server.url("/?term=delta"), None).await?;
        expect_page(page).to_have_url(&delta_url).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::TERMINAL_TAB_ITEM))
            .to_have_count(4)
            .await?;
        assert_eq!(
            attribute_values(&page.locator(handles::TERMINAL_TAB_ITEM), "data-tab-name").await?,
            ["atlas", "beacon", "comet", "delta"]
        );
        page.locator(handles::terminal_tab("atlas"))
            .click(None)
            .await?;
        expect_page(page)
            .to_have_url(&server.url("/terminal?term=atlas"))
            .await?;
        page.locator(handles::terminal_tab("delta"))
            .click(None)
            .await?;
        expect_page(page).to_have_url(&delta_url).await?;
        let selector = page.locator(handles::PROJECT_SESSION_SELECTOR);
        expect(selector.clone()).to_have_count(0).await?;
        expect(get_button(page, "Close terminal tab"))
            .to_be_visible()
            .await?;

        open_terminal_command_palette(page).await?;
        get_button(page, "New session").tap(None).await?;
        let project_session_creator = page.locator(handles::PROJECT_SESSION_CREATOR);
        expect(project_session_creator.clone())
            .to_contain_text("Create project sessions")
            .await?;
        expect_page(page).to_have_url(&delta_url).await?;
        page.get_by_test_id(&handles::project_session_creation_option("delta-1"))
            .click(None)
            .await?;
        page.get_by_test_id(&handles::project_session_creation_option("delta-2"))
            .click(None)
            .await?;
        get_button(page, "Create 2 sessions").click(None).await?;

        expect(project_session_creator).to_be_hidden().await?;
        expect_page(page).to_have_url(&delta_url).await?;
        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            "Created delta-1 and delta-2. Still on delta",
        ))
        .to_be_visible()
        .await?;

        expect(selector.clone()).to_be_visible().await?;
        expect(get_button(page, "Close terminal tab"))
            .to_be_visible()
            .await?;
        assert_eq!(
            selector.locator("option").all_text_contents().await?,
            [
                "delta - session 1 of 3",
                "delta-1 - session 2 of 3",
                "delta-2 - session 3 of 3",
            ]
        );
        selector.select_option(SelectOption::Index(1), None).await?;
        expect_page(page)
            .to_have_url(&server.url("/terminal?term=delta-1"))
            .await?;

        swipe_terminal_two_finger(page, TerminalSwipeDirection::Up).await?;
        expect_page(page)
            .to_have_url(&server.url("/terminal?term=delta-2"))
            .await?;
        swipe_terminal_two_finger(page, TerminalSwipeDirection::Down).await?;
        expect_page(page)
            .to_have_url(&server.url("/terminal?term=delta-1"))
            .await?;
        close_grouped_project_and_reopen(page, &server, &delta_url).await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn terminal_plus_actions_open_the_active_profiles_add_project_dialog() -> Result<()> {
    let Some(spec) = Spec::start("terminal_add_project_actions").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let atlas_path = workspace.path().join("atlas");
        let beacon_path = workspace.path().join("beacon");
        std::fs::create_dir(&atlas_path)?;
        std::fs::create_dir(&beacon_path)?;
        let mut options = ServerOptions::tracked_projects(vec![
            TrackedProjectSeed::new(&atlas_path, "ATL", "atlas", "atlas_work"),
            TrackedProjectSeed::new(&beacon_path, "BCN", "beacon", "beacon_work"),
        ])?;
        options.profile = Some(app::ProfileSeed {
            profile_name: "work".to_owned(),
            project_ids: vec!["ATL".to_owned()],
            file_filter: ProfileFileFilterSeed::ProfileProjects,
        });
        let server = app::start(options).await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        get_button(page, "+ Add project").click(None).await?;
        let picker_dialog = filter_has_text(&dialog(page), "Add projects to \"work\"");
        expect(picker_dialog.clone()).to_be_visible().await?;
        get_button_within(&picker_dialog, "Cancel")
            .click(None)
            .await?;

        page.locator(handles::session_button("atlas_work"))
            .click(None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        get_button(page, "+ Add project").click(None).await?;
        let terminal_dialog = filter_has_text(&dialog(page), "Add projects to \"work\"");
        expect(terminal_dialog.clone()).to_be_visible().await?;
        terminal_dialog
            .get_by_test_id(&handles::profile_project_option("BCN"))
            .click(None)
            .await?;
        get_button_within(&terminal_dialog, "Add 1 project")
            .click(None)
            .await?;

        expect(page.locator(handles::terminal_tab("beacon_work")))
            .to_be_visible()
            .await?;
        expect(terminal_dialog).to_be_hidden().await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn terminal_capacity_errors_preserve_the_current_surface() -> Result<()> {
    let Some(spec) = Spec::start("terminal_capacity").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let mut sessions = Vec::new();
        let mut projects = Vec::new();
        for (index, project_id) in TERMINAL_CAPACITY_PROJECT_IDS.into_iter().enumerate() {
            let session_name = format!("project_{index}");
            let project_path = workspace.path().join(&session_name);
            std::fs::create_dir(&project_path)?;
            projects.push(TrackedProjectSeed::new(
                project_path,
                project_id,
                format!("Project {index}"),
                session_name.clone(),
            ));
            sessions.push(session_name);
        }
        let options = ServerOptions::tracked_profile(
            "work",
            projects,
            ProfileFileFilterSeed::ProfileProjects,
        )?;
        let server = app::start(options).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let capacity_message =
            format!("Close a terminal before opening another (maximum {TERMINAL_CAPACITY})");

        page.goto(&server.origin(), None).await?;
        page.locator(handles::session_button(&sessions[0]))
            .click(None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;

        for session_name in &sessions[1..TERMINAL_CAPACITY] {
            page.locator(handles::terminal_tab(session_name))
                .click(None)
                .await?;
            expect_page(page)
                .to_have_url(&server.url(&format!("/terminal?term={session_name}")))
                .await?;
            expect(page.locator(handles::TERM_HOST))
                .to_be_visible()
                .await?;
        }

        let terminal_url = server.url(&format!(
            "/terminal?term={}",
            sessions[TERMINAL_CAPACITY - 1]
        ));
        page.locator(handles::terminal_tab(&sessions[TERMINAL_CAPACITY]))
            .click(None)
            .await?;
        expect_page(page).to_have_url(&terminal_url).await?;
        let capacity_toast =
            filter_has_text(&page.locator(handles::TOAST_BUTTON), &capacity_message);
        expect(capacity_toast.clone()).to_be_visible().await?;
        capacity_toast.click(None).await?;

        page.locator(handles::TERMINAL_PICKER_NAVIGATION)
            .click(None)
            .await?;
        expect_page(page).to_have_url(&server.url("/")).await?;
        page.locator(handles::session_button(&sessions[TERMINAL_CAPACITY]))
            .click(None)
            .await?;
        expect_page(page).to_have_url(&server.url("/")).await?;
        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            &capacity_message,
        ))
        .to_be_visible()
        .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn add_project_without_an_active_profile_opens_profile_settings() -> Result<()> {
    let Some(spec) = Spec::start("terminal_add_project_without_profile").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        get_button(page, "+ Add project").click(None).await?;
        expect_page(page)
            .to_have_url(&server.url("/settings/profiles"))
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn missing_project_tmux_session_can_be_cancelled_then_created() -> Result<()> {
    let Some(spec) = Spec::start("terminal_missing_tmux_session").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let project_path = workspace.path().join("existing");
        std::fs::create_dir(&project_path)?;
        let options = ServerOptions::tracked_profile(
            "work",
            vec![
                TrackedProjectSeed::new(&project_path, "EXT", "existing", "existing_work")
                    .without_initial_session(),
            ],
            ProfileFileFilterSeed::ProfileProjects,
        )?;
        let server = app::start(options).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let picker_url = server.url("/");
        let project_session = page.locator(handles::session_button("existing_work"));

        page.goto(&server.origin(), None).await?;
        project_session.click(None).await?;
        let confirmation = filter_has_text(
            &dialog(page),
            "No multiplexer session exists for existing. Create one with name existing_work?",
        );
        expect(confirmation.clone()).to_be_visible().await?;
        expect_page(page).to_have_url(&picker_url).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_have_count(0)
            .await?;
        get_button_within(&confirmation, "Cancel")
            .click(None)
            .await?;
        expect(confirmation.clone()).to_be_hidden().await?;
        expect_page(page).to_have_url(&picker_url).await?;

        project_session.click(None).await?;
        expect(confirmation.clone()).to_be_visible().await?;
        expect_page(page).to_have_url(&picker_url).await?;
        get_button_within(&confirmation, "Create")
            .click(None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(confirmation.clone()).to_be_hidden().await?;
        let terminal_url = server.url("/terminal?term=existing_work");
        expect_page(page).to_have_url(&terminal_url).await?;
        focus_terminal(page).await?;
        page.keyboard().type_text("created-session", None).await?;
        terminal::expect_buffer_contains(page, "created-session").await?;

        page.goto(&server.origin(), None).await?;
        project_session.click(None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(confirmation).to_be_hidden().await?;
        focus_terminal(page).await?;
        page.keyboard().type_text("existing-session", None).await?;
        terminal::expect_buffer_contains(page, "existing-session").await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}
