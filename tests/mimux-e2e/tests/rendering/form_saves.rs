//! Observe form values throughout saves, including intermediate DOM updates between paints.

use anyhow::{Result, ensure};
use mimux_e2e::{app::ServerOptions, handles, profile_projects, spec::Spec};
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions, Locator, Page, SelectOption},
};

fn button(page: &Page, name: &str) -> Locator {
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name(name).exact(true)),
    )
}

async fn save_without_reverting(page: &Page, save: Locator, selector: &str) -> Result<()> {
    // Playwright has no MutationObserver/frame binding. Observe the visible form values,
    // not its signals, so a cached render that disappears before the next assertion is caught.
    page.evaluate::<_, ()>(
        r"selector => {
            if (!document.querySelector(selector)) throw new Error('form observation matched no fields');
            const snapshot = () => JSON.stringify(Array.from(document.querySelectorAll(selector),
                element => [element.value, element.checked, element.getAttribute('data-testid'),
                    element.getAttribute('data-membership')]));
            const expected = snapshot();
            const changes = new Set();
            let frame;
            let expired = false;
            const sample = () => {
                const actual = snapshot();
                if (actual !== expected && changes.size < 20) changes.add(actual);
            };
            const observer = new MutationObserver(sample);
            observer.observe(document.body, {subtree: true, childList: true, attributes: true});
            const tick = () => { sample(); frame = requestAnimationFrame(tick); };
            frame = requestAnimationFrame(tick);
            const timeout = setTimeout(() => {
                expired = true;
                window.stopFormSaveObservation();
            }, 10000);
            window.stopFormSaveObservation = () => {
                sample();
                observer.disconnect();
                cancelAnimationFrame(frame);
                clearTimeout(timeout);
                return {expected, expired, changes: Array.from(changes)};
            };
        }",
        Some(&selector),
    )
    .await?;
    save.click(None).await?;
    expect(save.clone()).to_be_disabled().await?;
    expect(save).to_have_attribute("aria-busy", "false").await?;
    profile_projects::settle(page).await?;
    let observation: serde_json::Value = page
        .evaluate("() => window.stopFormSaveObservation()", None::<&()>)
        .await?;
    ensure!(
        observation["expired"] == false
            && observation["changes"].as_array().is_some_and(Vec::is_empty),
        "form reverted during save: {observation}"
    );
    Ok(())
}

#[tokio::test]
async fn project_forms_keep_edited_values_through_save() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let spec = Spec::start(
        "project_form_saves",
        profile_projects::server_options(workspace.path(), 1, 1)?,
    )
    .await?;
    let outcome = async {
        let page = &spec.session.page;
        spec.server.authorize(page).await?;
        page.goto(&spec.server.url("/settings/projects/PAA"), None)
            .await?;
        page.get_by_label("Section", true)
            .select_option(SelectOption::Value("appearance".into()), None)
            .await?;
        button(page, "Change icon").click(None).await?;
        page.locator(handles::PROJECT_ICON_SEARCH)
            .fill("gamepad", None)
            .await?;
        page.get_by_test_id(&handles::project_icon_option("gamepad-2"))
            .click(None)
            .await?;
        save_without_reverting(
            page,
            button(page, "Save appearance"),
            ".project-appearance-summary [data-testid]",
        )
        .await?;

        page.get_by_label("Section", true)
            .select_option(SelectOption::Value("details".into()), None)
            .await?;
        page.get_by_label("Display name", true)
            .fill("Updated project", None)
            .await?;
        save_without_reverting(
            page,
            button(page, "Save changes"),
            "#project-metadata-form input, #project-metadata-form select",
        )
        .await
    }
    .await;
    spec.finish(outcome).await
}

#[tokio::test]
async fn shared_action_forms_keep_edited_values_through_save() -> Result<()> {
    use mimux_client::request;
    use mimux_wire::pb;

    let spec = Spec::start("shared_action_form_saves", ServerOptions::default()).await?;
    let outcome = async {
        let action_id = spec
            .server
            .client()
            .await?
            .terminal_actions()
            .create_terminal_action(request(pb::CreateTerminalActionRequest {
                configuration: Some(pb::TerminalActionConfiguration {
                    appearance: Some(pb::TerminalActionAppearance {
                        label: Some("Original label".to_owned()),
                        icon: "terminal".to_owned(),
                        color: None,
                    }),
                    definition: Some(pb::TerminalActionDefinition {
                        value: Some(pb::terminal_action_definition::Value::Text(
                            pb::TerminalTextAction {
                                text: "pwd".to_owned(),
                                submit: false,
                            },
                        )),
                    }),
                }),
            }))
            .await?
            .into_inner()
            .terminal_action_id;
        let page = &spec.session.page;
        spec.server.authorize(page).await?;
        page.goto(
            &spec
                .server
                .url(&format!("/settings/terminal/layout/actions/{action_id}")),
            None,
        )
        .await?;
        page.locator(handles::TERMINAL_ACTION_LABEL)
            .fill("Updated label", None)
            .await?;
        save_without_reverting(
            page,
            page.locator(handles::TERMINAL_ACTION_UPDATE),
            "[data-testid=terminal-action-label]",
        )
        .await?;
        page.locator(handles::TERMINAL_ACTION_PLACEMENTS)
            .click(None)
            .await?;
        page.get_by_test_id("terminal-action-menu-1")
            .click(None)
            .await?;
        save_without_reverting(
            page,
            page.locator(handles::TERMINAL_ACTION_PLACEMENTS_SAVE),
            "[data-testid=terminal-action-menu-1] input",
        )
        .await
    }
    .await;
    spec.finish(outcome).await
}

#[tokio::test]
async fn profile_forms_keep_edited_values_through_save() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let spec = Spec::start(
        "profile_form_saves",
        profile_projects::server_options(workspace.path(), 2, 1)?,
    )
    .await?;
    let outcome = async {
        let page = &spec.session.page;
        profile_projects::open(page, &spec.server, 2).await?;
        let details = page.locator(handles::PROFILE_DETAILS_SECTION);
        details.locator("summary").click(None).await?;
        details.locator("label.ui-checkbox-row").click(None).await?;
        expect(details.locator("input[type=checkbox]"))
            .to_be_checked()
            .await?;
        save_without_reverting(
            page,
            details.get_by_role(
                AriaRole::Button,
                Some(GetByRoleOptions::default().name("Save").exact(true)),
            ),
            "[data-testid=profile-details-section] input",
        )
        .await?;
        let row = page.get_by_test_id(&handles::profile_project_option("PAB"));
        row.locator(".profile-project-row-surface button")
            .click(None)
            .await?;
        save_without_reverting(page, button(page, "Save changes"), ".profile-project-row").await
    }
    .await;
    spec.finish(outcome).await
}
