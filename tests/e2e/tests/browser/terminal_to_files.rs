//! Complete terminal-path selection, clipboard, and Files-preview journey.

use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{self, ProfileSeed, ServerOptions},
    browser::Engine,
    handles, pointer, ws,
};
use playwright_rs::{
    expect,
    protocol::{GrantPermissionsOptions, Page},
};

use crate::support::{Spec, enter_terminal_selection, filter_has_text, focus_terminal, get_button};

const FIXTURE_NAME: &str = "journey.txt";
const FIXTURE_BODY: &str = "opened from the terminal clipboard journey\n";
const MAX_PHONE_COLUMNS: u32 = 40;
const NO_PTY_FRAME_WINDOW: Duration = Duration::from_millis(150);

#[tokio::test]
async fn copied_terminal_path_opens_in_files_search() -> Result<()> {
    let Some(spec) = Spec::start("terminal_to_files").await? else {
        return Ok(());
    };

    let outcome = async {
        let home = tempfile::tempdir()?;
        let fixture_path = home.path().join(FIXTURE_NAME);
        std::fs::write(&fixture_path, FIXTURE_BODY)?;
        let fixture_path = fixture_path
            .to_str()
            .context("terminal journey path is not UTF-8")?
            .to_owned();
        ensure!(
            fixture_path.is_ascii(),
            "terminal journey path must occupy one cell per character"
        );
        let path_columns = u32::try_from(fixture_path.len())?;
        ensure!(
            path_columns <= MAX_PHONE_COLUMNS,
            "terminal journey path is {path_columns} columns, expected at most {MAX_PHONE_COLUMNS}"
        );

        let server = app::start(ServerOptions {
            cwd: Some(home.path().to_path_buf()),
            home: Some(home.path().to_path_buf()),
            profile: Some(ProfileSeed {
                profile_name: "files".into(),
                project_session_names: Vec::new(),
                all_files_enabled: true,
            }),
            ..ServerOptions::default()
        })
        .await?;
        let engine = Engine::from_env();
        if engine == Engine::Chromium {
            spec.session
                .context
                .grant_permissions(
                    &["clipboard-read", "clipboard-write"],
                    GrantPermissionsOptions::default().origin(server.origin()),
                )
                .await?;
        }

        let page = &spec.session.page;
        let sent = ws::capture(page).await?.sent;
        page.goto(&server.url("/?term=__mimux_echo__"), None)
            .await?;
        expect(page.locator(handles::TERMINAL_SCREEN))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::TERMINAL_ACTIONS))
            .to_be_visible()
            .await?;

        focus_terminal(page).await?;
        page.keyboard().type_text(&fixture_path, None).await?;
        expect(page.locator(".xterm-rows > div").first())
            .to_have_text(&fixture_path)
            .await?;

        enter_terminal_selection(page).await?;
        let before_drag = sent.binary_count();
        pointer::drag_terminal_cells(page, (1, 1), (path_columns, 1)).await?;
        tokio::time::sleep(NO_PTY_FRAME_WINDOW).await;
        assert_eq!(
            sent.binary_count(),
            before_drag,
            "selection drag sent PTY bytes"
        );
        page.locator(handles::TERMINAL_COPY_SELECTION)
            .click(None)
            .await?;
        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            "Terminal selection copied",
        ))
        .to_be_visible()
        .await?;
        assert_native_clipboard_when_readable(page, engine, &fixture_path).await?;

        page.locator(handles::APPBAR_NAV).click(None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        get_button(page, "Search files").click(None).await?;
        let search = page.locator(handles::FILES_SEARCH_INPUT);
        expect(search.clone()).to_be_focused().await?;
        page.keyboard().press("Control+V", None).await?;
        expect(search.clone()).to_have_value(&fixture_path).await?;
        search.press("Enter", None).await?;

        expect(page.locator(handles::APP_TITLE))
            .to_have_text(FIXTURE_NAME)
            .await?;
        expect(page.locator(handles::FILES_PRE))
            .to_contain_text(FIXTURE_BODY.trim())
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

async fn assert_native_clipboard_when_readable(
    page: &Page,
    engine: Engine,
    expected: &str,
) -> Result<()> {
    if engine == Engine::Chromium {
        let copied: String = page
            .evaluate("() => navigator.clipboard.readText()", None::<&()>)
            .await?;
        assert_eq!(copied, expected);
    }
    Ok(())
}
