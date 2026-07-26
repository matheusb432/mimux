//! Managing tab profiles from the settings screen.

use anyhow::Result;
use playwright_rs::{
    expect,
    protocol::{Page, Viewport},
};
use sapp_e2e::{
    app::{self, ServerOptions, TabProfileSeed},
    browser,
    fixtures::{self, RepositoryRow},
    handles, poll,
};
use serde::{Deserialize, Serialize};

use crate::support::{
    Spec, attribute_values, dialog, filter_has_text, get_button, get_button_containing_within,
    get_button_within,
};

const CONTROLLED_CONFIGURATION_MUTATIONS: &str = r"
    const nativeFetch = window.fetch.bind(window);
    window.__configurationMutationEvents = [];
    window.__releaseFileAccess = null;
    window.__fileAccessRequestHeldCount = 0;
    window.__rejectedActiveProfileCount = 0;
    window.fetch = async (...args) => {
        const request = args[0] instanceof Request ? args[0] : new Request(...args);
        const isFileAccessPatch = request.method === 'PATCH'
            && new URL(request.url).pathname.endsWith('/file-access');
        const isActiveProfilePost = request.method === 'POST'
            && new URL(request.url).pathname === '/tab-profiles/active';
        if (isFileAccessPatch) {
            window.__configurationMutationEvents.push('file-access-start');
            window.__fileAccessRequestHeldCount += 1;
            await new Promise((resolve) => { window.__releaseFileAccess = resolve; });
            const response = await nativeFetch(...args);
            window.__configurationMutationEvents.push('file-access-commit');
            return response;
        }
        if (isActiveProfilePost) {
            window.__configurationMutationEvents.push('active-profile-start');
            window.__rejectedActiveProfileCount += 1;
            return new Response('active profile rejected', { status: 409 });
        }
        return nativeFetch(...args);
    };
";

/// The `/tab-profiles` payload.
#[derive(Debug, Deserialize)]
struct TabProfilesConfig {
    profiles: Vec<TabProfile>,
}

#[derive(Debug, Deserialize)]
struct TabProfile {
    name: String,
    tabs: Vec<String>,
    all_files_enabled: bool,
}

/// A reorder command sent straight to the API, bypassing the interface.
#[derive(Debug, Serialize)]
struct TabMoveRequest<'a> {
    profile: &'a str,
    tab: &'a str,
    position: usize,
    #[serde(rename = "move")]
    direction: &'a str,
    adjacent_tab: &'a str,
}

/// Reads a profile's tabs through the page, so the service worker sees it.
async fn profile_tabs(page: &Page, name: &str) -> Result<Vec<String>> {
    let config: TabProfilesConfig = page
        .evaluate(
            "() => fetch('/tab-profiles', { cache: 'no-store' }).then((r) => r.json())",
            None::<&()>,
        )
        .await?;
    Ok(config
        .profiles
        .into_iter()
        .find(|profile| profile.name == name)
        .map(|profile| profile.tabs)
        .unwrap_or_default())
}

/// Sends a reorder command through the page and returns the HTTP status.
async fn move_tab(page: &Page, request: &TabMoveRequest<'_>) -> Result<u16> {
    page.evaluate(
        r"async (body) => {
            const response = await fetch('/tab-profiles/tabs', {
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

/// The `Move ... up` control labels inside a profile's expanded panel, in order.
async fn move_up_labels(page: &Page, profile_index: usize) -> Result<Vec<String>> {
    attribute_values(
        &page.locator(format!(
            "#tab-profile-content-{profile_index} button[aria-label^=\"Move \"][aria-label$=\" up\"]"
        )),
        "aria-label",
    )
    .await
}

/// Opens Settings and the Tab profiles section, which every test here needs.
async fn open_tab_profiles(page: &Page, server: &app::ServerProcess) -> Result<()> {
    page.goto(&server.origin(), None).await?;
    get_button(page, "Settings").click(None).await?;
    page.locator("button:has-text(\"Tab profiles\")")
        .click(None)
        .await?;
    Ok(())
}

/// Creates a profile through the New profile dialog.
async fn add_profile(page: &Page, name: &str) -> Result<()> {
    page.locator("button:has-text(\"New profile\")")
        .click(None)
        .await?;
    page.locator("input[placeholder=\"e.g. work\"]")
        .fill(name, None)
        .await?;
    get_button_within(&dialog(page), "Add").click(None).await?;
    Ok(())
}

#[tokio::test]
async fn tracked_projects_can_be_filtered_and_added_to_a_profile() -> Result<()> {
    let Some(spec) = Spec::start("tab_profiles_settings_add_projects").await? else {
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
            (
                "/home/user/projects/mimux",
                "SAPP",
                "mimux",
            ),
        ]
        .map(|(path, code, slug)| RepositoryRow {
            path: path.into(),
            code: code.into(),
            slug: slug.into(),
        });
        let server = app::start(ServerOptions {
            loom: Some(fixtures::loom(&repositories)?),
            tab_profile: Some(TabProfileSeed {
                profile: "work".into(),
                tabs: vec!["sapp".into()],
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_tab_profiles(page, &server).await?;
        page.locator(handles::tab_profile_trigger("work"))
            .click(None)
            .await?;
        get_button_containing_within(&page.locator("body"), "Add tab")
            .click(None)
            .await?;

        let picker = filter_has_text(&dialog(page), "Add tabs to \"work\"");
        expect(picker.clone()).to_be_visible().await?;
        // The already-added project is offered but not selectable.
        expect(get_button_containing_within(&picker, "sapp").first())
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
        get_button_within(&picker, "Add 2 tabs").click(None).await?;

        expect(picker).to_have_count(0).await?;
        expect(page.get_by_text("Added 2 tabs to \"work\"", false))
            .to_be_visible()
            .await?;
        assert_eq!(profile_tabs(page, "work").await?, ["sapp", "pwf", "notes"]);
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn the_project_picker_explains_an_empty_tracked_project_source() -> Result<()> {
    let Some(spec) = Spec::start("tab_profiles_settings_empty_source").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            loom: Some(fixtures::loom_without_repositories()?),
            tab_profile: Some(TabProfileSeed {
                profile: "work".into(),
                tabs: Vec::new(),
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_tab_profiles(page, &server).await?;
        page.locator(handles::tab_profile_trigger("work"))
            .click(None)
            .await?;
        get_button_containing_within(&page.locator("body"), "Add tab")
            .click(None)
            .await?;

        let picker = filter_has_text(&dialog(page), "Add tabs to \"work\"");
        expect(picker.get_by_text("No tracked projects", false))
            .to_be_visible()
            .await?;
        expect(picker.get_by_text("+ new shell", false).first())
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
    let Some(spec) = Spec::start("tab_profiles_settings_add_and_delete").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            tab_profile: Some(TabProfileSeed {
                profile: "work".into(),
                tabs: vec!["proj-a".into()],
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_tab_profiles(page, &server).await?;
        expect(page.locator(handles::tab_profile_trigger("work")))
            .to_be_visible()
            .await?;

        // The dialog must be gone the instant the profile is added. A lingering
        // dialog is what left a just-created profile hidden behind the overlay.
        add_profile(page, "personal").await?;
        expect(page.locator(handles::tab_profile_trigger("personal")))
            .to_be_visible()
            .await?;
        expect(page.get_by_text("Added \"personal\"", false))
            .to_be_visible()
            .await?;
        expect(dialog(page)).to_have_count(0).await?;

        // Deleting takes a confirm step; a plain tap must not remove anything.
        page.locator(handles::tab_profile_trigger("work"))
            .click(None)
            .await?;
        get_button(page, "Delete profile").click(None).await?;
        expect(page.get_by_text("Delete \"work\"?", false))
            .to_be_visible()
            .await?;
        page.locator("button:has-text(\"Cancel\")")
            .click(None)
            .await?;
        expect(page.locator(handles::tab_profile_trigger("work")))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn profile_file_access_is_independent_and_persists_after_reload() -> Result<()> {
    let Some(spec) = Spec::start("tab_profiles_settings_file_access").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            tab_profile: Some(TabProfileSeed {
                profile: "personal".into(),
                tabs: Vec::new(),
                all_files_enabled: true,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_tab_profiles(page, &server).await?;
        add_profile(page, "work").await?;
        expect(page.locator(handles::tab_profile_trigger("work")))
            .to_be_visible()
            .await?;

        page.locator(handles::tab_profile_trigger("work"))
            .click(None)
            .await?;

        let work = get_button(page, "Allow all files for work");
        expect(work.clone())
            .to_have_attribute("aria-pressed", "false")
            .await?;

        work.click(None).await?;
        expect(work.clone())
            .to_have_attribute("aria-pressed", "true")
            .await?;

        page.locator(handles::tab_profile_trigger("personal"))
            .click(None)
            .await?;
        expect(get_button(page, "Allow all files for personal"))
            .to_have_attribute("aria-pressed", "true")
            .await?;

        page.reload(None).await?;
        open_tab_profiles(page, &server).await?;
        page.locator(handles::tab_profile_trigger("work"))
            .click(None)
            .await?;
        expect(get_button(page, "Allow all files for work"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        page.locator(handles::tab_profile_trigger("personal"))
            .click(None)
            .await?;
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
async fn configuration_mutations_commit_in_order_and_retain_confirmed_state_on_rejection()
-> Result<()> {
    let Some(spec) = Spec::start("tab_profiles_settings_file_access_serialization").await? else {
        return Ok(());
    };

    let outcome = async {
        spec.session
            .context
            .add_init_script(CONTROLLED_CONFIGURATION_MUTATIONS)
            .await?;
        let server = app::start(ServerOptions {
            tab_profile: Some(TabProfileSeed {
                profile: "personal".into(),
                tabs: Vec::new(),
                all_files_enabled: true,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_tab_profiles(page, &server).await?;
        add_profile(page, "work").await?;
        expect(page.locator(handles::tab_profile_trigger("work")))
            .to_be_visible()
            .await?;
        page.locator(handles::tab_profile_trigger("work"))
            .click(None)
            .await?;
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

        page.locator(handles::tab_profile_trigger("personal"))
            .click(None)
            .await?;
        let personal = get_button(page, "Allow all files for personal");
        expect(personal.clone()).to_be_disabled().await?;
        expect(personal.clone())
            .to_have_attribute("aria-busy", "false")
            .await?;

        get_button(page, "Set work active").click(None).await?;
        let _: () = page
            .evaluate("() => window.__releaseFileAccess()", None::<&()>)
            .await?;
        expect(page.get_by_text("active profile rejected", false))
            .to_be_visible()
            .await?;
        page.locator(handles::tab_profile_trigger("work"))
            .click(None)
            .await?;
        expect(work.clone())
            .to_have_attribute("aria-pressed", "true")
            .await?;
        expect(work.clone()).to_be_enabled().await?;
        expect(get_button(page, "Set personal active"))
            .to_have_attribute("aria-pressed", "true")
            .await?;

        let mutation_events: Vec<String> = page
            .evaluate("() => window.__configurationMutationEvents", None::<&()>)
            .await?;
        assert_eq!(
            mutation_events,
            [
                "file-access-start",
                "file-access-commit",
                "active-profile-start"
            ]
        );
        let rejected_active_profile_count: u32 = page
            .evaluate("() => window.__rejectedActiveProfileCount", None::<&()>)
            .await?;
        assert_eq!(rejected_active_profile_count, 1);

        let config: TabProfilesConfig = page
            .evaluate(
                "() => fetch('/tab-profiles', { cache: 'no-store' }).then((r) => r.json())",
                None::<&()>,
            )
            .await?;
        let work = config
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
        tab_profile: Some(TabProfileSeed {
            profile: "personal".into(),
            tabs: Vec::new(),
            all_files_enabled: true,
        }),
        ..ServerOptions::default()
    })
    .await?;
    let page = &session.page;

    let outcome = async {
        open_tab_profiles(page, &server).await?;
        page.locator(handles::tab_profile_trigger("personal"))
            .click(None)
            .await?;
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
async fn profile_tab_order_can_be_adjusted_from_settings() -> Result<()> {
    let Some(spec) = Spec::start("tab_profiles_settings_reorder").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            tab_profile: Some(TabProfileSeed {
                profile: "work".into(),
                tabs: ["proj-a", "proj-b", "proj-c"]
                    .iter()
                    .map(|&tab| tab.to_owned())
                    .collect(),
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_tab_profiles(page, &server).await?;
        add_profile(page, "personal").await?;

        let work = page.locator(handles::tab_profile_trigger("work"));
        let personal = page.locator(handles::tab_profile_trigger("personal"));
        work.clone().click(None).await?;
        expect(work.clone())
            .to_have_attribute("aria-expanded", "true")
            .await?;

        get_button(page, "Move proj-b up").click(None).await?;
        expect(page.get_by_text("Moved \"proj-b\"", false))
            .to_be_visible()
            .await?;
        assert_eq!(
            profile_tabs(page, "work").await?,
            ["proj-b", "proj-a", "proj-c"]
        );

        // The same command replayed is idempotent, because it names the
        // neighbour it expects to swap with.
        let request = TabMoveRequest {
            profile: "work",
            tab: "proj-b",
            position: 1,
            direction: "up",
            adjacent_tab: "proj-a",
        };
        assert_eq!(move_tab(page, &request).await?, 200);
        assert_eq!(move_tab(page, &request).await?, 200);
        assert_eq!(
            profile_tabs(page, "work").await?,
            ["proj-b", "proj-a", "proj-c"]
        );

        // Naming the wrong neighbour is rejected rather than applied blindly.
        let stale = TabMoveRequest {
            adjacent_tab: "proj-c",
            ..request
        };
        assert_eq!(move_tab(page, &stale).await?, 409);
        assert_eq!(
            profile_tabs(page, "work").await?,
            ["proj-b", "proj-a", "proj-c"]
        );

        expect(work.clone())
            .to_have_attribute("aria-expanded", "true")
            .await?;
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
        assert_eq!(profile_tabs(page, "work").await?, ["proj-c", "proj-b"]);

        // Expanding one profile collapses the other.
        personal.clone().click(None).await?;
        expect(personal)
            .to_have_attribute("aria-expanded", "true")
            .await?;
        expect(work)
            .to_have_attribute("aria-expanded", "false")
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn a_rejected_stale_move_refreshes_the_order_before_the_next_command() -> Result<()> {
    let Some(spec) = Spec::start("tab_profiles_settings_stale_move").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            tab_profile: Some(TabProfileSeed {
                profile: "work".into(),
                tabs: ["proj-a", "proj-b", "proj-c"]
                    .iter()
                    .map(|&tab| tab.to_owned())
                    .collect(),
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_tab_profiles(page, &server).await?;
        page.locator(handles::tab_profile_trigger("work"))
            .click(None)
            .await?;
        assert_eq!(
            move_up_labels(page, 0).await?,
            ["Move proj-a up", "Move proj-b up", "Move proj-c up"]
        );

        // Another client reorders behind this page's back.
        assert_eq!(
            move_tab(
                page,
                &TabMoveRequest {
                    profile: "work",
                    tab: "proj-c",
                    position: 2,
                    direction: "up",
                    adjacent_tab: "proj-b",
                }
            )
            .await?,
            200
        );

        // The now-stale command is rejected and the view refreshes itself.
        get_button(page, "Move proj-b up").click(None).await?;
        expect(page.get_by_text("tab ordering changed", false))
            .to_be_visible()
            .await?;
        crate::support::expect_texts_eventually(
            page,
            0,
            &["Move proj-a up", "Move proj-c up", "Move proj-b up"],
        )
        .await?;

        // With a fresh view the retry succeeds.
        get_button(page, "Move proj-b up").click(None).await?;
        expect(page.get_by_text("Moved \"proj-b\"", false))
            .to_be_visible()
            .await?;
        assert_eq!(
            profile_tabs(page, "work").await?,
            ["proj-a", "proj-b", "proj-c"]
        );
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn adding_a_duplicate_name_warns_and_keeps_the_dialog_open() -> Result<()> {
    let Some(spec) = Spec::start("tab_profiles_settings_duplicate").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions {
            tab_profile: Some(TabProfileSeed {
                profile: "work".into(),
                tabs: vec!["proj-a".into()],
                all_files_enabled: false,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_tab_profiles(page, &server).await?;
        expect(page.locator(handles::tab_profile_trigger("work")))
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
