//! Managing profiles from the settings screen.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU32, Ordering},
};

use anyhow::Result;
use mimux_e2e::{
    app::{self, ProfileSeed, ServerOptions},
    browser,
    fixtures::{self, ProjectRow},
    handles, poll,
};
use playwright_rs::{
    expect,
    protocol::{ContinueOptions, FetchOptions, Locator, Page},
};
use serde::{Deserialize, Serialize};

use crate::support::{
    Spec, attribute_values, dialog, filter_has_text, get_button, get_button_containing_within,
    get_button_within,
};

#[derive(Clone, Default)]
struct ControlledProfileMutations {
    events: Arc<Mutex<Vec<&'static str>>>,
    file_access_started: Arc<AtomicU32>,
    file_access_committed: Arc<AtomicU32>,
    rejected_active_profile_count: Arc<AtomicU32>,
    release_file_access: Arc<tokio::sync::Notify>,
}

async fn control_profile_mutations(page: &Page, state: ControlledProfileMutations) -> Result<()> {
    page.route("**/*", move |route| {
        let state = state.clone();
        async move {
            let request = route.request();
            let is_file_access_patch =
                request.method() == "PATCH" && request.url().ends_with("/file-access");
            let is_active_profile_post =
                request.method() == "POST" && request.url().contains("/profiles/active");
            if is_file_access_patch {
                state
                    .events
                    .lock()
                    .expect("mutation event lock")
                    .push("file-access-start");
                state.file_access_started.fetch_add(1, Ordering::SeqCst);
                state.release_file_access.notified().await;
                route.continue_(None).await?;
                state.file_access_committed.fetch_add(1, Ordering::SeqCst);
                state
                    .events
                    .lock()
                    .expect("mutation event lock")
                    .push("file-access-commit");
            } else if is_active_profile_post {
                state
                    .events
                    .lock()
                    .expect("mutation event lock")
                    .push("active-profile-start");
                state
                    .rejected_active_profile_count
                    .fetch_add(1, Ordering::SeqCst);
                let options = ContinueOptions::builder()
                    .post_data_bytes(br#"{"profile":"ghost"}"#.to_vec())
                    .build();
                route.continue_(Some(options)).await?;
            } else {
                route.continue_(None).await?;
            }
            Ok(())
        }
    })
    .await?;
    Ok(())
}

/// The `/profiles` payload.
#[derive(Debug, Deserialize)]
struct ProfilesResponse {
    profiles: Vec<Profile>,
}

#[derive(Debug, Deserialize)]
struct Profile {
    name: String,
    #[serde(rename = "projects")]
    project_session_names: Vec<String>,
    #[serde(default)]
    project_appearances: Vec<ProjectAppearance>,
    all_files_enabled: bool,
}

#[derive(Debug, Deserialize)]
struct ProjectAppearance {
    #[serde(rename = "project")]
    project_session_name: String,
    icon: String,
    color: String,
}

/// A reorder command sent straight to the API, bypassing the interface.
#[derive(Debug, Serialize)]
struct ProjectMoveRequest<'a> {
    #[serde(rename = "profile")]
    profile_name: &'a str,
    #[serde(rename = "project")]
    project_session_name: &'a str,
    position: usize,
    #[serde(rename = "move")]
    direction: &'a str,
    #[serde(rename = "adjacent_project")]
    adjacent_project_session_name: &'a str,
}

/// Reads persisted profile projects through Playwright's request context.
async fn profile_project_session_names(
    page: &Page,
    origin: &str,
    profile_name: &str,
) -> Result<Vec<String>> {
    let request = page.context()?.request().await?;
    let profiles: ProfilesResponse = request
        .get(&format!("{origin}/profiles"), None)
        .await?
        .json()
        .await?;
    Ok(profiles
        .profiles
        .into_iter()
        .find(|profile| profile.name == profile_name)
        .map(|profile| profile.project_session_names)
        .unwrap_or_default())
}

/// Confirms one project's persisted appearance through the public profile
/// response.
async fn expect_project_appearance(
    page: &Page,
    origin: &str,
    profile_name: &str,
    project_session_name: &str,
    icon: &str,
    color: &str,
) -> Result<()> {
    let request = page.context()?.request().await?;
    let profiles: ProfilesResponse = request
        .get(&format!("{origin}/profiles"), None)
        .await?
        .json()
        .await?;
    let appearance = profiles
        .profiles
        .iter()
        .find(|candidate| candidate.name == profile_name)
        .and_then(|profile| {
            profile
                .project_appearances
                .iter()
                .find(|appearance| appearance.project_session_name == project_session_name)
        })
        .ok_or_else(|| {
            anyhow::anyhow!("saved appearance for {profile_name}/{project_session_name} is missing")
        })?;
    anyhow::ensure!(
        appearance.icon == icon && appearance.color == color,
        "saved appearance was {}/{}, expected {icon}/{color}",
        appearance.icon,
        appearance.color
    );
    Ok(())
}

/// Sends a reorder command through Playwright's request context and returns its HTTP status.
async fn move_project(page: &Page, origin: &str, request: &ProjectMoveRequest<'_>) -> Result<u16> {
    let request_context = page.context()?.request().await?;
    let response = request_context
        .patch(
            &format!("{origin}/profiles/projects"),
            Some(
                FetchOptions::builder()
                    .headers(
                        [("content-type".to_owned(), "application/json".to_owned())]
                            .into_iter()
                            .collect(),
                    )
                    .post_data(serde_json::to_string(request)?)
                    .build(),
            ),
        )
        .await?;
    Ok(response.status())
}

/// The visible `Move ... up` control labels in the open profile editor.
async fn move_up_labels(page: &Page, _profile_index: usize) -> Result<Vec<String>> {
    attribute_values(
        &page.locator("button[aria-label^=\"Move \"][aria-label$=\" up\"]"),
        "aria-label",
    )
    .await
}

/// Opens Settings and the Profiles section, which every test here needs.
async fn open_profiles(page: &Page, server: &app::ServerProcess) -> Result<()> {
    page.goto(&server.origin(), None).await?;
    get_button(page, "Settings").click(None).await?;
    page.locator("button:has-text(\"Profiles\")")
        .click(None)
        .await?;
    Ok(())
}

#[tokio::test]
async fn a_profiles_query_error_is_visible_and_can_be_retried() -> Result<()> {
    let Some(spec) = Spec::start("profiles_settings_query_retry").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            profile: Some(ProfileSeed {
                profile_name: "work".into(),
                project_session_names: Vec::new(),
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;
        let profiles_get_count = Arc::new(AtomicU32::new(0));
        page.route("**/profiles", {
            let profiles_get_count = Arc::clone(&profiles_get_count);
            move |route| {
                let profiles_get_count = Arc::clone(&profiles_get_count);
                async move {
                    if profiles_get_count.fetch_add(1, Ordering::SeqCst) == 0 {
                        route.abort(None).await
                    } else {
                        route.continue_(None).await
                    }
                }
            }
        })
        .await?;

        open_profiles(page, &server).await?;
        expect(page.get_by_text("network error - is the box reachable?", false))
            .to_be_visible()
            .await?;
        get_button(page, "Retry").click(None).await?;
        expect(page.locator(handles::profile_trigger("work")))
            .to_be_visible()
            .await?;
        assert_eq!(profiles_get_count.load(Ordering::SeqCst), 1);
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

/// Opens one profile's clean detail view from the overview.
async fn open_profile(page: &Page, profile_name: &str) -> Result<()> {
    page.locator(handles::profile_trigger(profile_name))
        .click(None)
        .await?;
    expect(page.locator(handles::APP_TITLE))
        .to_have_text(profile_name)
        .await?;
    Ok(())
}

/// Opens one profile and enables its explicit editing controls.
async fn edit_profile(page: &Page, profile_name: &str) -> Result<()> {
    open_profile(page, profile_name).await?;
    get_button(page, "Edit").click(None).await?;
    expect(get_button(page, "Done")).to_be_visible().await?;
    Ok(())
}

async fn open_project_appearance(page: &Page, project_session_name: &str) -> Result<Locator> {
    get_button(page, &format!("Edit {project_session_name} icon and color"))
        .click(None)
        .await?;
    let editor = dialog(page);
    expect(editor.get_by_text("Project appearance", false))
        .to_be_visible()
        .await?;
    ensure_within_phone_viewport(&editor, "project appearance editor").await?;
    Ok(editor)
}

async fn locator_top_px(locator: &Locator, description: &str) -> Result<f64> {
    locator
        .bounding_box()
        .await?
        .map(|box_| box_.y)
        .ok_or_else(|| anyhow::anyhow!("{description} has no layout box"))
}

async fn ensure_within_phone_viewport(locator: &Locator, description: &str) -> Result<()> {
    let bounds = locator
        .bounding_box()
        .await?
        .ok_or_else(|| anyhow::anyhow!("{description} has no layout box"))?;
    anyhow::ensure!(
        bounds.y >= 0.0 && bounds.y + bounds.height <= f64::from(browser::PHONE_VIEWPORT.height),
        "{description} exceeds the phone viewport: y={}, height={}, viewport_height={}",
        bounds.y,
        bounds.height,
        browser::PHONE_VIEWPORT.height,
    );
    Ok(())
}

/// Returns from a profile detail to the overview.
async fn back_to_profiles(page: &Page) -> Result<()> {
    page.locator(handles::APPBAR_NAV).click(None).await?;
    expect(page.locator(handles::APP_TITLE))
        .to_have_text("Profiles")
        .await?;
    Ok(())
}

/// Creates a profile through the New profile dialog.
async fn add_profile(page: &Page, profile_name: &str) -> Result<()> {
    page.locator("button:has-text(\"New profile\")")
        .click(None)
        .await?;
    page.locator("input[placeholder=\"e.g. work\"]")
        .fill(profile_name, None)
        .await?;
    get_button_within(&dialog(page), "Add").click(None).await?;
    Ok(())
}

#[tokio::test]
async fn tracked_projects_can_be_filtered_and_added_to_a_profile() -> Result<()> {
    let Some(spec) = Spec::start("profiles_settings_add_projects").await? else {
        return Ok(());
    };

    let outcome = async {
        let projects = [
            (
                "/home/user/projects/game-lab",
                "",
                "game-lab",
            ),
            ("/home/user/projects/notes-vault", "", "notes"),
            ("/home/user/projects/pwf", "PWF", "pwf"),
            ("/home/user/projects/mimux", "MIMUX", "mimux"),
        ]
        .map(|(path, code, slug)| ProjectRow {
            path: path.into(),
            code: code.into(),
            slug: slug.into(),
        });
        let server = app::start(ServerOptions {
            loom: Some(fixtures::loom(&projects)?),
            profile: Some(ProfileSeed {
                profile_name: "work".into(),
                project_session_names: vec!["mimux".into()],
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_profiles(page, &server).await?;
        edit_profile(page, "work").await?;
        get_button_containing_within(&page.locator("body"), "Add project")
            .click(None)
            .await?;

        let picker = filter_has_text(&dialog(page), "Add projects to \"work\"");
        expect(picker.clone()).to_be_visible().await?;
        // The already-added project is offered but not selectable.
        expect(get_button_containing_within(&picker, "mimux").first())
            .to_be_disabled()
            .await?;
        expect(picker.get_by_text("added", false).first())
            .to_be_visible()
            .await?;
        expect(get_button_within(&picker, "Add"))
            .to_be_disabled()
            .await?;

        // The filter matches case-insensitively on the path, not just the slug.
        let filter = picker.get_by_placeholder("Filter projects", false);
        filter.fill("NOTES-VAULT", None).await?;
        expect(get_button_containing_within(&picker, "notes").first())
            .to_be_visible()
            .await?;
        expect(get_button_containing_within(&picker, "pwf"))
            .to_have_count(0)
            .await?;

        filter.clear(None).await?;
        get_button_containing_within(&picker, "pwf")
            .first()
            .click(None)
            .await?;
        get_button_containing_within(&picker, "notes")
            .first()
            .click(None)
            .await?;
        get_button_within(&picker, "Add 2 projects")
            .click(None)
            .await?;

        expect(picker).to_have_count(0).await?;
        expect(page.get_by_text("Added 2 projects to \"work\"", false))
            .to_be_visible()
            .await?;
        assert_eq!(
            profile_project_session_names(page, &server.origin(), "work").await?,
            ["mimux", "pwf", "notes"]
        );
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

fn project_appearance_mark_selector(icon: &str, color: &str) -> String {
    format!(
        "{}[data-project-icon=\"{icon}\"][data-project-color=\"{color}\"]",
        handles::PROJECT_APPEARANCE_MARK.selector()
    )
}

async fn select_gamepad_project_appearance(editor: &Locator) -> Result<()> {
    let icon_choices = editor.locator(handles::PROJECT_ICON_OPTION);
    let previous_page = get_button_within(editor, "Previous page");
    let next_page = get_button_within(editor, "Next page");
    expect(icon_choices.clone()).to_have_count(30).await?;
    expect(previous_page.clone()).to_be_disabled().await?;
    expect(next_page.clone()).to_be_enabled().await?;
    next_page.click(None).await?;
    expect(previous_page.clone()).to_be_enabled().await?;
    expect(icon_choices.clone()).to_have_count(30).await?;

    let icon_search = editor.get_by_label("Search Lucide icons", false);
    let search_y_before_filter = locator_top_px(&icon_search, "search before filter").await?;
    icon_search.fill("gamepad", None).await?;
    expect(next_page).to_have_count(0).await?;
    let search_y_after_filter = locator_top_px(&icon_search, "search after filter").await?;
    anyhow::ensure!(
        (search_y_after_filter - search_y_before_filter).abs() < 1.0,
        "icon search shifted from y={search_y_before_filter} to y={search_y_after_filter}"
    );
    icon_search.fill("", None).await?;
    expect(icon_choices.clone()).to_have_count(30).await?;
    expect(previous_page).to_be_disabled().await?;
    icon_search.fill("gamepad", None).await?;
    get_button_within(editor, "Gamepad 2").click(None).await?;
    get_button_within(editor, "Teal").click(None).await?;
    get_button_within(editor, "Save").click(None).await?;
    Ok(())
}

#[tokio::test]
async fn project_appearance_persists_and_reaches_terminal_and_files() -> Result<()> {
    let Some(spec) = Spec::start("profiles_settings_project_appearance").await? else {
        return Ok(());
    };

    let outcome = async {
        let home = tempfile::tempdir()?;
        let project_path = home.path().join("mimux");
        std::fs::create_dir(&project_path)?;
        let projects = [ProjectRow {
            path: project_path,
            code: "MUX".into(),
            slug: "mimux".into(),
        }];
        let server = app::start(ServerOptions {
            cwd: Some(home.path().to_path_buf()),
            home: Some(home.path().to_path_buf()),
            loom: Some(fixtures::loom(&projects)?),
            profile: Some(ProfileSeed {
                profile_name: "work".into(),
                project_session_names: vec!["mux".into()],
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_profiles(page, &server).await?;
        edit_profile(page, "work").await?;
        let editor = open_project_appearance(page, "mux").await?;
        select_gamepad_project_appearance(&editor).await?;
        expect(page.get_by_text("Updated appearance for \"mux\"", false))
            .to_be_visible()
            .await?;

        expect_project_appearance(page, &server.origin(), "work", "mux", "gamepad-2", "teal")
            .await?;

        let saved_mark = project_appearance_mark_selector("gamepad-2", "teal");
        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
        let terminal_project = page.locator(handles::SESSION_BUTTON);
        expect(terminal_project.locator(&saved_mark))
            .to_be_visible()
            .await?;

        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(
            page.locator(handles::file_row("mimux"))
                .locator(&saved_mark),
        )
        .to_be_visible()
        .await?;

        get_button(page, "Files options").click(None).await?;
        get_button(page, "Settings").click(None).await?;
        page.locator("button:has-text(\"Profiles\")")
            .click(None)
            .await?;
        edit_profile(page, "work").await?;
        let editor = open_project_appearance(page, "mux").await?;
        expect(get_button_within(&editor, "Gamepad 2"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        expect(get_button_within(&editor, "Teal"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        get_button_within(&editor, "Pink").click(None).await?;
        expect(get_button_within(&editor, "Pink"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        get_button_within(&editor, "Cancel").click(None).await?;
        expect(dialog(page)).to_have_count(0).await?;
        expect(page.locator(format!(
            "{}[aria-label=\"Edit mux icon and color\"]",
            handles::DIALOG_TRIGGER.selector()
        )))
        .to_be_focused()
        .await?;

        let editor = open_project_appearance(page, "mux").await?;
        expect(get_button_within(&editor, "Teal"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        expect(get_button_within(&editor, "Pink"))
            .to_have_attribute("aria-pressed", "false")
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn an_added_profile_appears_as_the_dialog_closes_and_delete_asks_first() -> Result<()> {
    let Some(spec) = Spec::start("profiles_settings_add_and_delete").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            profile: Some(ProfileSeed {
                profile_name: "work".into(),
                project_session_names: vec!["proj-a".into()],
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_profiles(page, &server).await?;
        expect(page.locator(handles::profile_trigger("work")))
            .to_be_visible()
            .await?;

        // The dialog must be gone the instant the profile is added. A lingering
        // dialog is what left a just-created profile hidden behind the overlay.
        add_profile(page, "personal").await?;
        expect(page.locator(handles::profile_trigger("personal")))
            .to_be_visible()
            .await?;
        expect(page.get_by_text("Added \"personal\"", false))
            .to_be_visible()
            .await?;
        expect(dialog(page)).to_have_count(0).await?;

        // Duplicate validation belongs to the same dialog lifecycle: the
        // warning must leave the form open so the user can correct it.
        add_profile(page, "work").await?;
        expect(page.get_by_text("already exists", false))
            .to_be_visible()
            .await?;
        expect(dialog(page)).to_have_count(1).await?;
        get_button_within(&dialog(page), "Cancel")
            .click(None)
            .await?;
        expect(dialog(page)).to_have_count(0).await?;

        // Deleting takes a confirm step; a plain tap must not remove anything.
        edit_profile(page, "work").await?;
        get_button(page, "Delete profile").click(None).await?;
        expect(page.get_by_text("Delete \"work\"?", false))
            .to_be_visible()
            .await?;
        page.locator("button:has-text(\"Cancel\")")
            .click(None)
            .await?;
        back_to_profiles(page).await?;
        expect(page.locator(handles::profile_trigger("work")))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn profile_file_access_is_independent_and_persists_after_reload() -> Result<()> {
    let Some(spec) = Spec::start("profiles_settings_file_access").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            profile: Some(ProfileSeed {
                profile_name: "personal".into(),
                project_session_names: Vec::new(),
                all_files_enabled: true,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_profiles(page, &server).await?;
        add_profile(page, "work").await?;
        expect(page.locator(handles::profile_trigger("work")))
            .to_be_visible()
            .await?;

        open_profile(page, "work").await?;

        let work = get_button(page, "Allow all files for work");
        expect(work.clone())
            .to_have_attribute("aria-pressed", "false")
            .await?;

        work.click(None).await?;
        expect(work.clone())
            .to_have_attribute("aria-pressed", "true")
            .await?;

        back_to_profiles(page).await?;
        open_profile(page, "personal").await?;
        expect(get_button(page, "Allow all files for personal"))
            .to_have_attribute("aria-pressed", "true")
            .await?;

        page.reload(None).await?;
        open_profiles(page, &server).await?;
        open_profile(page, "work").await?;
        expect(get_button(page, "Allow all files for work"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        back_to_profiles(page).await?;
        open_profile(page, "personal").await?;
        expect(get_button(page, "Allow all files for personal"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn profile_mutations_run_independently_and_reconcile_after_rejection() -> Result<()> {
    let Some(spec) = Spec::start_with("profiles_settings_independent_mutations", |options| {
        options.service_workers("block".to_owned())
    })
    .await?
    else {
        return Ok(());
    };

    let outcome = async {
        let mutation_state = ControlledProfileMutations::default();
        control_profile_mutations(&spec.session.page, mutation_state.clone()).await?;
        let server = app::start(ServerOptions {
            profile: Some(ProfileSeed {
                profile_name: "personal".into(),
                project_session_names: Vec::new(),
                all_files_enabled: true,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_profiles(page, &server).await?;
        add_profile(page, "work").await?;
        expect(page.locator(handles::profile_trigger("work")))
            .to_be_visible()
            .await?;
        open_profile(page, "work").await?;
        let work = get_button(page, "Allow all files for work");
        work.click(None).await?;
        poll::until(
            "the file-access request to be held before commit",
            poll::TIMEOUT,
            || async { Ok(mutation_state.file_access_started.load(Ordering::SeqCst) == 1) },
        )
        .await?;
        expect(work.clone()).to_be_disabled().await?;
        expect(work.clone())
            .to_have_attribute("aria-busy", "true")
            .await?;

        back_to_profiles(page).await?;
        open_profile(page, "personal").await?;
        let personal = get_button(page, "Allow all files for personal");
        expect(personal.clone()).to_be_enabled().await?;
        expect(personal.clone())
            .to_have_attribute("aria-busy", "false")
            .await?;

        back_to_profiles(page).await?;
        open_profile(page, "work").await?;
        get_button(page, "Set work active").click(None).await?;
        poll::until(
            "the active-profile request to be rewritten",
            poll::TIMEOUT,
            || async {
                Ok(mutation_state
                    .rejected_active_profile_count
                    .load(Ordering::SeqCst)
                    == 1)
            },
        )
        .await?;
        mutation_state.release_file_access.notify_one();
        expect(page.get_by_text("profile not found: ghost", false))
            .to_be_visible()
            .await?;
        let work = get_button(page, "Allow all files for work");
        expect(work.clone())
            .to_have_attribute("aria-pressed", "true")
            .await?;
        expect(work.clone()).to_be_enabled().await?;
        back_to_profiles(page).await?;
        open_profile(page, "personal").await?;
        expect(get_button(page, "Set personal active"))
            .to_have_attribute("aria-pressed", "true")
            .await?;

        poll::until(
            "the held file-access request to commit",
            poll::TIMEOUT,
            || async { Ok(mutation_state.file_access_committed.load(Ordering::SeqCst) == 1) },
        )
        .await?;
        let mutation_events = mutation_state
            .events
            .lock()
            .expect("mutation event lock")
            .clone();
        assert_eq!(
            mutation_events,
            [
                "file-access-start",
                "active-profile-start",
                "file-access-commit"
            ]
        );
        let rejected_active_profile_count = mutation_state
            .rejected_active_profile_count
            .load(Ordering::SeqCst);
        assert_eq!(rejected_active_profile_count, 1);

        let request = page.context()?.request().await?;
        let profiles: ProfilesResponse = request
            .get(&format!("{}/profiles", server.origin()), None)
            .await?
            .json()
            .await?;
        let work = profiles
            .profiles
            .iter()
            .find(|profile| profile.name == "work")
            .expect("work profile");
        assert!(work.all_files_enabled);
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn profile_project_order_can_be_adjusted_from_settings() -> Result<()> {
    let Some(spec) = Spec::start("profiles_settings_reorder").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            profile: Some(ProfileSeed {
                profile_name: "work".into(),
                project_session_names: ["proj-a", "proj-b", "proj-c"]
                    .iter()
                    .map(|&project_session_name| project_session_name.to_owned())
                    .collect(),
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_profiles(page, &server).await?;
        add_profile(page, "personal").await?;

        edit_profile(page, "work").await?;

        get_button(page, "Move proj-b up").click(None).await?;
        expect(page.get_by_text("Moved \"proj-b\"", false))
            .to_be_visible()
            .await?;
        assert_eq!(
            profile_project_session_names(page, &server.origin(), "work").await?,
            ["proj-b", "proj-a", "proj-c"]
        );

        // The same command replayed is idempotent, because it names the
        // neighbour it expects to swap with.
        let request = ProjectMoveRequest {
            profile_name: "work",
            project_session_name: "proj-b",
            position: 1,
            direction: "up",
            adjacent_project_session_name: "proj-a",
        };
        assert_eq!(move_project(page, &server.origin(), &request).await?, 204);
        assert_eq!(move_project(page, &server.origin(), &request).await?, 204);
        assert_eq!(
            profile_project_session_names(page, &server.origin(), "work").await?,
            ["proj-b", "proj-a", "proj-c"]
        );

        // Naming the wrong neighbour is rejected rather than applied blindly.
        let stale = ProjectMoveRequest {
            adjacent_project_session_name: "proj-c",
            ..request
        };
        assert_eq!(move_project(page, &server.origin(), &stale).await?, 409);
        assert_eq!(
            profile_project_session_names(page, &server.origin(), "work").await?,
            ["proj-b", "proj-a", "proj-c"]
        );

        get_button(page, "Remove proj-a from work")
            .click(None)
            .await?;
        expect(page.get_by_text("Removed \"proj-a\"", false))
            .to_be_visible()
            .await?;
        get_button(page, "Move proj-c up").click(None).await?;
        expect(page.get_by_text("Moved \"proj-c\"", false))
            .to_be_visible()
            .await?;
        assert_eq!(
            profile_project_session_names(page, &server.origin(), "work").await?,
            ["proj-c", "proj-b"]
        );

        // Profile editing is isolated to the selected detail view.
        back_to_profiles(page).await?;
        open_profile(page, "personal").await?;
        expect(page.locator(handles::APP_TITLE))
            .to_have_text("personal")
            .await?;
        expect(get_button(page, "Move proj-b up"))
            .to_have_count(0)
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn a_rejected_stale_move_does_not_assume_server_state_changed() -> Result<()> {
    let Some(spec) = Spec::start("profiles_settings_stale_move").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            profile: Some(ProfileSeed {
                profile_name: "work".into(),
                project_session_names: ["proj-a", "proj-b", "proj-c"]
                    .iter()
                    .map(|&project_session_name| project_session_name.to_owned())
                    .collect(),
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_profiles(page, &server).await?;
        edit_profile(page, "work").await?;
        assert_eq!(
            move_up_labels(page, 0).await?,
            ["Move proj-a up", "Move proj-b up", "Move proj-c up"]
        );

        // Another client reorders behind this page's back.
        assert_eq!(
            move_project(
                page,
                &server.origin(),
                &ProjectMoveRequest {
                    profile_name: "work",
                    project_session_name: "proj-c",
                    position: 2,
                    direction: "up",
                    adjacent_project_session_name: "proj-b",
                }
            )
            .await?,
            204
        );

        // The now-stale command is rejected. An explicit server failure does
        // not imply that this client's cache should be invalidated.
        get_button(page, "Move proj-b up").click(None).await?;
        expect(page.get_by_text("project ordering changed", false))
            .to_be_visible()
            .await?;
        assert_eq!(
            move_up_labels(page, 0).await?,
            ["Move proj-a up", "Move proj-b up", "Move proj-c up"]
        );
        assert_eq!(
            profile_project_session_names(page, &server.origin(), "work").await?,
            ["proj-a", "proj-c", "proj-b"]
        );
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
