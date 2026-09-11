//! Persistent terminal sessions across tab and application navigation.

use std::path::Path;

use anyhow::{Result, ensure};
use mimux_client::request;
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console, handles, terminal,
};
use mimux_wire::pb::{
    CommandPaletteMenu, GetActiveProfileRequest, GetProfileCommandPaletteRequest,
    OpenProfileTerminalTabRequest, ReplaceProfileCommandPaletteRequest, TerminalBuiltInAction,
    command_palette_menu_target,
};
use playwright_rs::{Page, expect, expect_page};

use crate::support::{
    Spec, TerminalSwipeDirection, attribute_values, dialog, filter_has_text, focus_terminal,
    focus_terminal_session, get_button, get_button_within, open_terminal_command_palette,
    swipe_terminal, swipe_terminal_two_finger,
};

const ALPHA_SESSION: &str = "alpha_work";
const BETA_SESSION: &str = "beta_work";
const GAMMA_SESSION: &str = "gamma_work";
const TERMINAL_CAPACITY: usize = 16;
const TERMINAL_CAPACITY_PROJECT_IDS: [&str; TERMINAL_CAPACITY + 1] = [
    "PA", "PB", "PC", "PD", "PE", "PF", "PG", "PH", "PI", "PJ", "PK", "PL", "PM", "PN", "PO", "PP",
    "PQ",
];

// playwright-rs has no PageTransitionEvent binding for a persisted pageshow.
const TERMINAL_PAGE_RESUME: &str =
    "() => { window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true })); }";

fn add_create_session_action(root_menu_id: i64, menus: &mut [CommandPaletteMenu]) -> bool {
    let Some(root) = menus
        .iter_mut()
        .find(|menu| menu.command_palette_menu_id == root_menu_id)
    else {
        return false;
    };
    root.entries.push(mimux_wire::pb::CommandPaletteMenuTarget {
        value: Some(command_palette_menu_target::Value::BuiltInAction(
            TerminalBuiltInAction::CreateProjectSession.into(),
        )),
    });
    true
}

async fn configure_new_session_action(server: &app::ServerProcess) -> Result<()> {
    let client = server.client().await?;
    let profile_id = client
        .profiles()
        .get_active_profile(request(GetActiveProfileRequest {}))
        .await?
        .into_inner()
        .profile
        .ok_or_else(|| anyhow::anyhow!("active profile response is empty"))?
        .profile_id;
    let mut palette = client
        .command_palette()
        .get_profile_command_palette(request(GetProfileCommandPaletteRequest { profile_id }))
        .await?
        .into_inner()
        .command_palette
        .ok_or_else(|| anyhow::anyhow!("profile command palette response is empty"))?;
    let added = add_create_session_action(palette.root_command_palette_menu_id, &mut palette.menus);
    ensure!(added, "default command palette has no root menu");

    client
        .command_palette()
        .replace_profile_command_palette(request(ReplaceProfileCommandPaletteRequest {
            profile_id,
            root_command_palette_menu_id: palette.root_command_palette_menu_id,
            menus: palette.menus,
        }))
        .await?;
    Ok(())
}

async fn persist_profile_terminal_tab(
    server: &app::ServerProcess,
    session_name: &str,
) -> Result<()> {
    let client = server.client().await?;
    let profile_id = client
        .profiles()
        .get_active_profile(request(GetActiveProfileRequest {}))
        .await?
        .into_inner()
        .profile
        .ok_or_else(|| anyhow::anyhow!("active profile response is empty"))?
        .profile_id;
    client
        .profile_terminal_tabs()
        .open_profile_terminal_tab(request(OpenProfileTerminalTabRequest {
            profile_id,
            session_name: session_name.to_owned(),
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
    expect_page(page)
        .to_have_url(&server.url("/terminal?term=delta-1"))
        .await?;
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
    page.locator(handles::terminal_tab("delta"))
        .click(None)
        .await?;
    expect_page(page)
        .to_have_url(&server.url("/terminal?term=delta-1"))
        .await?;
    let delta_tab = page.locator(handles::terminal_tab("delta"));
    expect(delta_tab.get_by_text("delta", true))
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

async fn assert_grouped_sessions_restore(page: &Page, server: &app::ServerProcess) -> Result<()> {
    page.reload(None).await?;
    expect(page.locator(handles::TERM_HOST))
        .to_be_visible()
        .await?;
    expect_page(page)
        .to_have_url(&server.url("/terminal?term=delta-1"))
        .await?;
    expect(page.locator(handles::TERMINAL_TAB_ITEM))
        .to_have_count(4)
        .await?;
    expect(page.locator(handles::terminal_tab("delta")))
        .to_contain_text("delta")
        .await?;

    page.locator(handles::TERMINAL_PICKER_NAVIGATION)
        .click(None)
        .await?;
    page.locator(handles::session_button("delta"))
        .click(None)
        .await?;
    expect_page(page)
        .to_have_url(&server.url("/terminal?term=delta-1"))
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

        server.authorize(page).await?;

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

#[tokio::test]
async fn open_terminal_tabs_remain_navigable_without_the_server() -> Result<()> {
    let Some(spec) = Spec::start("terminal_open_tabs_offline").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let alpha_path = workspace.path().join("alpha");
        let beta_path = workspace.path().join("beta");
        std::fs::create_dir(&alpha_path)?;
        std::fs::create_dir(&beta_path)?;
        let options = ServerOptions::tracked_profile(
            "work",
            vec![
                TrackedProjectSeed::new(&alpha_path, "ALP", "alpha", ALPHA_SESSION),
                TrackedProjectSeed::new(&beta_path, "BET", "beta", BETA_SESSION),
            ],
            ProfileFileFilterSeed::ProfileProjects,
        )?;
        let server = app::start(options).await?;
        let page = &spec.session.page;

        server.authorize(page).await?;
        page.goto(
            &server.url(&format!("/terminal?term={ALPHA_SESSION}")),
            None,
        )
        .await?;
        expect(page.locator(handles::terminal_tab(BETA_SESSION)))
            .to_be_visible()
            .await?;
        page.locator(handles::terminal_tab(BETA_SESSION))
            .click(None)
            .await?;
        expect_page(page)
            .to_have_url(&server.url(&format!("/terminal?term={BETA_SESSION}")))
            .await?;
        page.locator(handles::TERMINAL_PICKER_NAVIGATION)
            .click(None)
            .await?;

        spec.session.context.set_offline(true).await?;
        page.locator(handles::session_button(ALPHA_SESSION))
            .click(None)
            .await?;
        expect_page(page)
            .to_have_url(&server.url(&format!("/terminal?term={ALPHA_SESSION}")))
            .await?;
        page.locator(handles::terminal_tab(BETA_SESSION))
            .click(None)
            .await?;
        expect_page(page)
            .to_have_url(&server.url(&format!("/terminal?term={BETA_SESSION}")))
            .await?;
        spec.session.context.set_offline(false).await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

fn install_terminal_open_gate(fixture: &Path) -> Result<std::path::PathBuf> {
    let executable = fixture.join("tmux");
    let gate = fixture.join("terminal-open-gate");
    let script = std::fs::read_to_string(&executable)?;
    let gated_script = script.replace(
        "has-session)\n",
        "has-session)\n  attempt=0\n  while [ -f \"$root/terminal-open-gate\" ] && [ \"$attempt\" -lt 200 ]; do attempt=$((attempt + 1)); sleep 0.05; done\n",
    );
    ensure!(gated_script != script, "tmux fixture has no session check");
    std::fs::write(executable, gated_script)?;
    Ok(gate)
}

#[tokio::test]
async fn picker_defers_terminal_resume_until_a_tab_is_opened() -> Result<()> {
    let Some(spec) = Spec::start("terminal_picker_deferred_resume").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let alpha_path = workspace.path().join("alpha");
        std::fs::create_dir(&alpha_path)?;
        let options = ServerOptions::tracked_profile(
            "work",
            vec![TrackedProjectSeed::new(
                &alpha_path,
                "ALP",
                "alpha",
                ALPHA_SESSION,
            )],
            ProfileFileFilterSeed::ProfileProjects,
        )?;
        let terminal_fixture = options
            .multiplexer
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("terminal fixture is missing"))?
            .directory
            .path()
            .to_path_buf();
        let server = app::start(options).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;
        page.goto(
            &server.url(&format!("/terminal?term={ALPHA_SESSION}")),
            None,
        )
        .await?;
        expect(page.locator(handles::TERMINAL_TAB_ITEM))
            .to_have_count(1)
            .await?;
        page.locator(handles::TERMINAL_PICKER_NAVIGATION)
            .click(None)
            .await?;
        let alpha_row = page.locator(handles::session_button(ALPHA_SESSION));
        expect(filter_has_text(&alpha_row, "Connected"))
            .to_be_visible()
            .await?;

        let terminal_open_gate = install_terminal_open_gate(&terminal_fixture)?;
        std::fs::write(&terminal_open_gate, "blocked")?;
        alpha_row
            .evaluate::<(), _>(TERMINAL_PAGE_RESUME, None::<()>)
            .await?;
        expect(filter_has_text(&alpha_row, "Connected"))
            .to_be_visible()
            .await?;

        alpha_row.click(None).await?;
        expect_page(page)
            .to_have_url(&server.url(&format!("/terminal?term={ALPHA_SESSION}")))
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        std::fs::remove_file(terminal_open_gate)?;
        expect(page.locator(handles::TERMINAL_KEYBAR))
            .to_be_visible()
            .await?;
        focus_terminal_session(page, ALPHA_SESSION).await?;
        page.keyboard().type_text("resumed-alpha", None).await?;
        terminal::expect_buffer_contains(page, "resumed-alpha").await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

async fn record_tab_rail_layouts(spec: &Spec) -> Result<()> {
    let page = &spec.session.page;
    if mimux_e2e::evidence::requested() {
        mimux_e2e::evidence::Recording::new(&spec.session, "terminal_tab_rail_phone")
            .finish(true)
            .await?;
        page.set_viewport_size(playwright_rs::protocol::Viewport {
            width: 1440,
            height: 900,
        })
        .await?;
        expect(page.locator(handles::terminal_tab("delta")))
            .to_be_visible()
            .await?;
        mimux_e2e::evidence::Recording::new(&spec.session, "terminal_tab_rail_desktop")
            .finish(true)
            .await?;
        page.set_viewport_size(mimux_e2e::browser::PHONE_VIEWPORT)
            .await?;
    }

    Ok(())
}

/// A user creates project-local sessions, lands on the first selection, then swipes between them.
#[tokio::test]
async fn project_tabs_open_first_created_session() -> Result<()> {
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
        let delta_one_url = server.url("/terminal?term=delta-1");

        server.authorize(page).await?;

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
        expect_page(page).to_have_url(&delta_one_url).await?;
        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            "Created delta-1 and delta-2.",
        ))
        .to_be_visible()
        .await?;

        expect(get_button(page, "Close terminal tab"))
            .to_be_visible()
            .await?;
        let delta_tab = page.locator(handles::terminal_tab("delta"));
        delta_tab.click(None).await?;
        expect_page(page)
            .to_have_url(&server.url("/terminal?term=delta-2"))
            .await?;
        delta_tab.click(None).await?;
        expect_page(page).to_have_url(&delta_url).await?;
        delta_tab.click(None).await?;
        expect_page(page).to_have_url(&delta_one_url).await?;

        swipe_terminal_two_finger(page, TerminalSwipeDirection::Up).await?;
        expect_page(page)
            .to_have_url(&server.url("/terminal?term=delta-2"))
            .await?;
        swipe_terminal_two_finger(page, TerminalSwipeDirection::Down).await?;
        expect_page(page).to_have_url(&delta_one_url).await?;

        assert_grouped_sessions_restore(page, &server).await?;
        close_grouped_project_and_reopen(page, &server, &delta_url).await?;
        record_tab_rail_layouts(&spec).await?;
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

        server.authorize(page).await?;

        page.goto(&server.origin(), None).await?;
        get_button(page, "+ Add project").click(None).await?;
        let picker_dialog = filter_has_text(&dialog(page), "Add projects to \"work\"");
        expect(picker_dialog.clone()).to_be_visible().await?;
        get_button_within(&picker_dialog, "Close")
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

fn terminal_capacity_projects(workspace: &Path) -> Result<(Vec<String>, Vec<TrackedProjectSeed>)> {
    let mut sessions = Vec::new();
    let mut projects = Vec::new();
    for (index, project_id) in TERMINAL_CAPACITY_PROJECT_IDS.into_iter().enumerate() {
        let session_name = format!("project_{index}");
        let project_path = workspace.join(&session_name);
        std::fs::create_dir(&project_path)?;
        projects.push(TrackedProjectSeed::new(
            project_path,
            project_id,
            format!("Project {index}"),
            session_name.clone(),
        ));
        sessions.push(session_name);
    }
    Ok((sessions, projects))
}

async fn open_capacity_tabs(
    page: &Page,
    server: &app::ServerProcess,
    sessions: &[String],
) -> Result<()> {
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
    Ok(())
}

#[tokio::test]
async fn terminal_capacity_errors_preserve_the_current_surface() -> Result<()> {
    let Some(spec) = Spec::start("terminal_capacity").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let (sessions, projects) = terminal_capacity_projects(workspace.path())?;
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

        server.authorize(page).await?;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::session_button(&sessions[0]))
            .click(None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;

        open_capacity_tabs(page, &server, &sessions).await?;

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

        server.authorize(page).await?;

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

        server.authorize(page).await?;

        page.goto(&server.origin(), None).await?;
        project_session.click(None).await?;
        let confirmation = filter_has_text(
            &dialog(page),
            "No terminal session exists for existing. Create one with name existing_work?",
        );
        expect(confirmation.clone()).to_be_visible().await?;
        expect_page(page).to_have_url(&picker_url).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_have_count(0)
            .await?;
        get_button_within(&confirmation, "Close")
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

        server.authorize(page).await?;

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

#[tokio::test]
async fn restored_missing_project_slot_prompts_only_when_navigated_to() -> Result<()> {
    let Some(spec) = Spec::start("terminal_restored_missing_project_slot").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let project_path = workspace.path().join("existing");
        std::fs::create_dir(&project_path)?;
        let options = ServerOptions::tracked_profile(
            "work",
            vec![TrackedProjectSeed::new(
                &project_path,
                "EXT",
                "existing",
                "existing_work",
            )],
            ProfileFileFilterSeed::ProfileProjects,
        )?;
        let server = app::start(options).await?;
        persist_profile_terminal_tab(&server, "existing_work-1").await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;

        page.goto(&server.origin(), None).await?;
        let badge = page.locator(handles::TERMINAL_NOTICE_BADGE);
        expect(badge.clone()).to_have_text("1").await?;
        expect(badge.clone()).to_be_visible().await?;
        mimux_e2e::evidence::Recording::new(&spec.session, "terminal_notice_badge")
            .finish(true)
            .await?;

        page.reload(None).await?;
        expect(badge.clone()).to_have_text("1").await?;
        let confirmation = filter_has_text(
            &dialog(page),
            "No terminal session exists for existing. Create one with name existing_work-1?",
        );
        expect(confirmation.clone()).to_be_hidden().await?;

        page.locator(handles::session_button("existing_work"))
            .click(None)
            .await?;
        expect(confirmation.clone()).to_be_visible().await?;
        expect_page(page).to_have_url(&server.url("/")).await?;
        get_button_within(&confirmation, "Close")
            .click(None)
            .await?;
        expect(confirmation.clone()).to_be_hidden().await?;

        page.locator(handles::session_button("existing_work"))
            .click(None)
            .await?;
        expect(confirmation.clone()).to_be_visible().await?;
        get_button_within(&confirmation, "Create")
            .click(None)
            .await?;
        expect_page(page)
            .to_have_url(&server.url("/terminal?term=existing_work-1"))
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(confirmation).to_be_hidden().await?;
        page.locator(handles::TERMINAL_PICKER_NAVIGATION)
            .click(None)
            .await?;
        expect(badge).to_be_hidden().await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn missing_session_can_be_closed_without_recreating_it() -> Result<()> {
    let Some(spec) = Spec::start("terminal_close_missing_session").await? else {
        return Ok(());
    };
    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let options = ServerOptions::tracked_profile(
            "work",
            vec![TrackedProjectSeed::new(
                workspace.path(),
                "EXT",
                "existing",
                "existing_work",
            )],
            ProfileFileFilterSeed::ProfileProjects,
        )?;
        let server = app::start(options).await?;
        persist_profile_terminal_tab(&server, "existing_work-1").await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let live_url = server.url("/terminal?term=existing_work");
        server.authorize(page).await?;
        page.goto(&server.origin(), None).await?;
        expect(page.locator(handles::TERMINAL_NOTICE_BADGE))
            .to_have_text("1")
            .await?;
        page.goto(&live_url, None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        let back = page.locator(handles::TERMINAL_PICKER_NAVIGATION);
        expect(back.clone()).to_be_visible().await?;
        mimux_e2e::evidence::Recording::new(&spec.session, "terminal_missing_sibling_rail")
            .finish(true)
            .await?;
        page.locator(handles::terminal_tab("existing_work"))
            .click(None)
            .await?;
        let close = page.locator(handles::MISSING_SESSION_CLOSE_TAB);
        expect(close.clone()).to_be_visible().await?;
        expect(get_button(page, "Create")).to_be_visible().await?;
        mimux_e2e::evidence::Recording::new(&spec.session, "terminal_missing_session_actions")
            .finish(true)
            .await?;
        close.press("Enter", None).await?;
        expect(close).to_be_hidden().await?;
        expect_page(page).to_have_url(&live_url).await?;
        back.click(None).await?;
        expect(page.locator(handles::TERMINAL_NOTICE_BADGE))
            .to_be_hidden()
            .await?;
        page.reload(None).await?;
        page.locator(handles::session_button("existing_work"))
            .click(None)
            .await?;
        expect_page(page).to_have_url(&live_url).await?;
        page.locator(handles::terminal_tab("existing_work"))
            .click(None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::MISSING_SESSION_CLOSE_TAB))
            .to_be_hidden()
            .await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}

// playwright-rs has no xterm parser binding; pausing a public async OSC handler makes the
// output/resize race deterministic without replacing the socket or renderer.
const TERMINAL_OUTPUT_PAUSE: &str = r"(host, action) => {
    if (action === 'install') {
        let entered;
        const ready = new Promise(resolve => { entered = resolve; });
        let release;
        const gate = new Promise(resolve => { release = resolve; });
        const timeout = setTimeout(() => release(false), 5000);
        const handler = host.__mimuxTerminal.parser.registerOscHandler(777, () => {
            entered();
            return gate;
        });
        host.__outputPause = { ready, release: () => {
            clearTimeout(timeout);
            handler.dispose();
            release(true);
        }};
    } else if (action === 'wait') {
        return Promise.race([
            host.__outputPause.ready,
            new Promise((_, reject) => setTimeout(() => reject(new Error('output did not arrive')), 5000))
        ]);
    } else if (action === 'resume') {
        window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true }));
    } else {
        host.__outputPause.release();
        delete host.__outputPause;
    }
}";

fn terminal_output_fixture(workspace: &Path) -> Result<(ServerOptions, std::path::PathBuf)> {
    let options = ServerOptions::tracked_profile(
        "work",
        vec![TrackedProjectSeed::new(workspace, "PWF", "pwf", "pwf")],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    let fixture = options
        .multiplexer
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("terminal fixture is missing"))?
        .directory
        .path();
    let executable = fixture.join("tmux");
    let output = fixture.join("terminal-output");
    std::fs::write(&output, "")?;
    let script = std::fs::read_to_string(&executable)?;
    std::fs::write(
        &executable,
        script.replace("exec cat", "exec tail -c +1 -f \"$root/terminal-output\""),
    )?;
    Ok((options, output))
}

#[tokio::test]
async fn queued_terminal_progress_does_not_duplicate_when_the_viewport_resizes() -> Result<()> {
    let Some(spec) = Spec::start("terminal-output-resize").await? else {
        return Ok(());
    };
    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let (options, output) = terminal_output_fixture(workspace.path())?;
        let server = app::start(options).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        page.set_viewport_size(playwright_rs::protocol::Viewport {
            width: 900,
            height: 844,
        })
        .await?;
        server.authorize(page).await?;
        page.goto(&server.url("/terminal?term=pwf"), None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::XTERM_HELPER_TEXTAREA))
            .to_have_count(1)
            .await?;
        let host = page.locator(handles::TERM_HOST);
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("install"))
            .await?;
        let progress = "\rCompiling pwf-client v0.1.0 /workspace/pwf-client\x1b[K".repeat(20);
        std::fs::write(
            &output,
            format!("\x1b[2J\x1b[H\x1b]777;pause\x07{progress}"),
        )?;
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("wait"))
            .await?;
        page.set_viewport_size(playwright_rs::protocol::Viewport {
            width: 260,
            height: 844,
        })
        .await?;
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("release"))
            .await?;
        terminal::expect_buffer_contains(page, "Compiling").await?;
        let snapshot = terminal::snapshot(page).await?;
        ensure!(
            snapshot
                .lines
                .iter()
                .filter(|line| line.contains("Compiling"))
                .count()
                == 1,
            "a single updating progress line was duplicated: {:?}",
            snapshot.lines
        );
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}

#[tokio::test]
async fn terminal_resume_discards_pending_output_and_layout_from_the_previous_stream() -> Result<()>
{
    let Some(spec) = Spec::start("terminal-resume-pending-output").await? else {
        return Ok(());
    };
    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let (options, output) = terminal_output_fixture(workspace.path())?;
        let server = app::start(options).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        server.authorize(page).await?;
        page.goto(&server.url("/terminal?term=pwf"), None).await?;
        expect(page.locator(handles::XTERM_HELPER_TEXTAREA))
            .to_have_count(1)
            .await?;
        let host = page.locator(handles::TERM_HOST);
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("install"))
            .await?;
        std::fs::write(&output, "\x1b]777;pause\x07obsolete-output")?;
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("wait"))
            .await?;
        page.set_viewport_size(playwright_rs::protocol::Viewport {
            width: 260,
            height: 600,
        })
        .await?;
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        std::fs::write(&output, "\x1b[2J\x1b[Hresumed-clean")?;
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("resume"))
            .await?;
        terminal::expect_buffer_contains(page, "resumed-clean").await?;
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("release"))
            .await?;
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let snapshot = terminal::snapshot(page).await?;
        ensure!(
            !snapshot
                .lines
                .iter()
                .any(|line| line.contains("obsolete-output")),
            "output from the previous stream appeared after resume"
        );
        terminal::expect_buffer_contains(page, "resumed-clean").await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}
