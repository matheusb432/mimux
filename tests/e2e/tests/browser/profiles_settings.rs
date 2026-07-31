//! Managing profiles from the settings screen.

use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

use anyhow::Result;
use mimux_e2e::{
    app::{self, ProfileSeed, ServerOptions},
    browser,
    fixtures::{self, RepositoryRow},
    handles, poll,
};
use playwright_rs::{
    expect,
    protocol::{Page, Viewport},
};
use serde::{Deserialize, Serialize};

use crate::support::{
    Spec, attribute_values, dialog, filter_has_text, get_button, get_button_containing_within,
    get_button_within,
};

const CONTROLLED_PROFILE_MUTATIONS: &str = r"
    const nativeFetch = window.fetch.bind(window);
    window.__profileMutationEvents = [];
    window.__releaseFileAccess = null;
    window.__fileAccessRequestHeldCount = 0;
    window.__rejectedActiveProfileCount = 0;
    window.fetch = async (...args) => {
        const request = args[0] instanceof Request ? args[0] : new Request(...args);
        const isFileAccessPatch = request.method === 'PATCH'
            && new URL(request.url).pathname.endsWith('/file-access');
        const isActiveProfilePost = request.method === 'POST'
            && new URL(request.url).pathname === '/profiles/active';
        if (isFileAccessPatch) {
            window.__profileMutationEvents.push('file-access-start');
            window.__fileAccessRequestHeldCount += 1;
            await new Promise((resolve) => { window.__releaseFileAccess = resolve; });
            const response = await nativeFetch(...args);
            window.__profileMutationEvents.push('file-access-commit');
            return response;
        }
        if (isActiveProfilePost) {
            window.__profileMutationEvents.push('active-profile-start');
            window.__rejectedActiveProfileCount += 1;
            return nativeFetch(new Request(request, {
                body: JSON.stringify({ profile: 'ghost' }),
            }));
        }
        return nativeFetch(...args);
    };
";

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

/// Reads a profile's projects through the page, so the service worker sees it.
async fn profile_project_session_names(page: &Page, profile_name: &str) -> Result<Vec<String>> {
    let profiles: ProfilesResponse = page
        .evaluate(
            "() => fetch('/profiles', { cache: 'no-store' }).then((r) => r.json())",
            None::<&()>,
        )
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
    profile_name: &str,
    project_session_name: &str,
    icon: &str,
    color: &str,
) -> Result<()> {
    let profiles: ProfilesResponse = page
        .evaluate(
            "() => fetch('/profiles', { cache: 'no-store' }).then((r) => r.json())",
            None::<&()>,
        )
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

/// Sends a reorder command through the page and returns the HTTP status.
async fn move_project(page: &Page, request: &ProjectMoveRequest<'_>) -> Result<u16> {
    page.evaluate(
        r"async (body) => {
            const response = await fetch('/profiles/projects', {
                method: 'PATCH',
                headers: { 'content-type': 'application/json' },
                body: JSON.stringify(body),
            });
            return response.status;
        }",
        Some(request),
    )
    .await
    .map_err(Into::into)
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
        let repositories = [
            (
                "/home/user/projects/game-lab",
                "",
                "game-lab",
            ),
            ("/home/user/projects/notes-vault", "", "notes"),
            ("/home/user/projects/pwf", "PWF", "pwf"),
            ("/home/user/projects/mimux", "MIMUX", "mimux"),
        ]
        .map(|(path, code, slug)| RepositoryRow {
            path: path.into(),
            code: code.into(),
            slug: slug.into(),
        });
        let server = app::start(ServerOptions {
            loom: Some(fixtures::loom(&repositories)?),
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
            profile_project_session_names(page, "work").await?,
            ["mimux", "pwf", "notes"]
        );
        Ok(())
    }
    .await;

    spec.finish(outcome).await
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
        let repositories = [RepositoryRow {
            path: project_path,
            code: "MUX".into(),
            slug: "mimux".into(),
        }];
        let server = app::start(ServerOptions {
            cwd: Some(home.path().to_path_buf()),
            home: Some(home.path().to_path_buf()),
            loom: Some(fixtures::loom(&repositories)?),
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
        get_button(page, "Edit mux icon and color")
            .click(None)
            .await?;
        let editor = dialog(page);
        expect(editor.get_by_text("Project appearance", false))
            .to_be_visible()
            .await?;
        editor
            .get_by_label("Search Lucide icons", false)
            .fill("gamepad", None)
            .await?;
        get_button_within(&editor, "Gamepad 2").click(None).await?;
        get_button_within(&editor, "Teal").click(None).await?;
        get_button_within(&editor, "Save").click(None).await?;
        expect(page.get_by_text("Updated appearance for \"mux\"", false))
            .to_be_visible()
            .await?;

        expect_project_appearance(page, "work", "mux", "gamepad-2", "teal").await?;

        let saved_mark = "[data-project-icon=\"gamepad-2\"][data-project-color=\"teal\"]";
        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
        let terminal_project = page.locator(handles::SESSION_BUTTON);
        expect(terminal_project.locator(saved_mark))
            .to_be_visible()
            .await?;

        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.locator(handles::file_row("mimux")).locator(saved_mark))
            .to_be_visible()
            .await?;

        get_button(page, "Files options").click(None).await?;
        get_button(page, "Settings").click(None).await?;
        page.locator("button:has-text(\"Profiles\")")
            .click(None)
            .await?;
        edit_profile(page, "work").await?;
        get_button(page, "Edit mux icon and color")
            .click(None)
            .await?;
        let editor = dialog(page);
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

        get_button(page, "Edit mux icon and color")
            .click(None)
            .await?;
        let editor = dialog(page);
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
async fn the_project_picker_explains_an_empty_tracked_project_source() -> Result<()> {
    let Some(spec) = Spec::start("profiles_settings_empty_source").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            loom: Some(fixtures::loom_without_repositories()?),
            profile: Some(ProfileSeed {
                profile_name: "work".into(),
                project_session_names: Vec::new(),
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
        expect(picker.get_by_text("No tracked projects", false))
            .to_be_visible()
            .await?;
        expect(picker.get_by_text("New shell button", false).first())
            .to_be_visible()
            .await?;
        expect(get_button_within(&picker, "Close"))
            .to_be_visible()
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
    let Some(spec) = Spec::start("profiles_settings_independent_mutations").await? else {
        return Ok(());
    };

    let outcome = async {
        spec.session
            .context
            .add_init_script(CONTROLLED_PROFILE_MUTATIONS)
            .await?;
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
            || async {
                page.evaluate(
                    "() => window.__fileAccessRequestHeldCount === 1",
                    None::<&()>,
                )
                .await
                .map_err(Into::into)
            },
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
        let _: () = page
            .evaluate("() => window.__releaseFileAccess()", None::<&()>)
            .await?;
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

        let mutation_events: Vec<String> = page
            .evaluate("() => window.__profileMutationEvents", None::<&()>)
            .await?;
        assert_eq!(
            mutation_events,
            [
                "file-access-start",
                "active-profile-start",
                "file-access-commit"
            ]
        );
        let rejected_active_profile_count: u32 = page
            .evaluate("() => window.__rejectedActiveProfileCount", None::<&()>)
            .await?;
        assert_eq!(rejected_active_profile_count, 1);

        let profiles: ProfilesResponse = page
            .evaluate(
                "() => fetch('/profiles', { cache: 'no-store' }).then((r) => r.json())",
                None::<&()>,
            )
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
async fn profile_file_access_control_renders_at_desktop_viewport() -> Result<()> {
    if app::built_app_missing_reason().is_some() {
        return Ok(());
    }
    let session = browser::open_with(|options| {
        options
            .viewport(Viewport {
                width: 1280,
                height: 720,
            })
            .has_touch(false)
            .is_mobile(false)
    })
    .await?;
    let server = app::start(ServerOptions {
        profile: Some(ProfileSeed {
            profile_name: "personal".into(),
            project_session_names: Vec::new(),
            all_files_enabled: true,
        }),
        ..ServerOptions::default()
    })
    .await?;
    let page = &session.page;

    let outcome = async {
        open_profiles(page, &server).await?;
        open_profile(page, "personal").await?;
        let control = get_button(page, "Allow all files for personal");
        expect(control.clone()).to_be_visible().await?;
        expect(control)
            .to_have_attribute("aria-pressed", "true")
            .await?;
        Ok(())
    }
    .await;
    let _ = session.context.close().await;
    outcome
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
            profile_project_session_names(page, "work").await?,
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
        assert_eq!(move_project(page, &request).await?, 204);
        assert_eq!(move_project(page, &request).await?, 204);
        assert_eq!(
            profile_project_session_names(page, "work").await?,
            ["proj-b", "proj-a", "proj-c"]
        );

        // Naming the wrong neighbour is rejected rather than applied blindly.
        let stale = ProjectMoveRequest {
            adjacent_project_session_name: "proj-c",
            ..request
        };
        assert_eq!(move_project(page, &stale).await?, 409);
        assert_eq!(
            profile_project_session_names(page, "work").await?,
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
            profile_project_session_names(page, "work").await?,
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
            profile_project_session_names(page, "work").await?,
            ["proj-a", "proj-c", "proj-b"]
        );
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn adding_a_duplicate_name_warns_and_keeps_the_dialog_open() -> Result<()> {
    let Some(spec) = Spec::start("profiles_settings_duplicate").await? else {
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

        add_profile(page, "work").await?;

        // The reject is explained and the dialog stays open: never a silent
        // no-op.
        expect(page.get_by_text("already exists", false))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::ANY_DIALOG))
            .to_have_count(1)
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
