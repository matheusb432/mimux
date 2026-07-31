//! Sandboxed rendered HTML and source-mode switching in the Files viewer.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ProfileSeed, ServerOptions},
    handles,
};
use playwright_rs::expect;

use crate::support::{Spec, filter_has_text};

const HTML_FIXTURE: &str = r#"<!doctype html>
<html>
  <body>
    <h1>Rendered fixture</h1>
    <p>literal source marker</p>
    <script>
      parent.document.documentElement.dataset.htmlEscape = "attempted";
    </script>
  </body>
</html>
"#;

#[tokio::test]
async fn renders_html_in_an_empty_sandbox_and_preserves_source_mode() -> Result<()> {
    let Some(spec) = Spec::start("files_html").await? else {
        return Ok(());
    };

    let outcome = async {
        let home = tempfile::tempdir()?;
        std::fs::write(home.path().join("preview.html"), HTML_FIXTURE)?;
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
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        filter_has_text(&page.locator(handles::FILES_ROW), "preview.html")
            .click(None)
            .await?;

        let frame = page.locator(handles::FILES_HTML_FRAME);
        expect(frame.clone())
            .to_have_attribute("sandbox", "")
            .await?;
        expect(frame.clone())
            .to_have_attribute("referrerpolicy", "no-referrer")
            .await?;
        expect(page.frame_locator(handles::FILES_HTML_FRAME).locator("h1"))
            .to_have_text("Rendered fixture")
            .await?;
        assert_eq!(
            page.locator("html")
                .get_attribute("data-html-escape")
                .await?,
            None,
            "sandboxed fixture mutated the parent document"
        );

        page.locator(handles::FILES_SOURCE_MODE).click(None).await?;
        expect(page.locator(handles::FILES_PRE))
            .to_contain_text("<h1>Rendered fixture</h1>")
            .await?;
        expect(page.locator(handles::FILES_PRE))
            .to_contain_text("literal source marker")
            .await?;

        page.locator(handles::FILES_RENDERED_MODE)
            .click(None)
            .await?;
        expect(page.frame_locator(handles::FILES_HTML_FRAME).locator("h1"))
            .to_have_text("Rendered fixture")
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn source_mode_scrolls_inside_the_phone_viewport() -> Result<()> {
    let Some(spec) = Spec::start("files_html_source").await? else {
        return Ok(());
    };

    let outcome = async {
        let lines = (0..80)
            .map(|index| format!("<p>source line {index:02}</p>"))
            .collect::<Vec<_>>()
            .join("\n");
        let source = format!("<!doctype html>\n<html><body>\n{lines}\n</body></html>\n");
        let home = tempfile::tempdir()?;
        std::fs::write(home.path().join("long.html"), source)?;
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
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        filter_has_text(&page.locator(handles::FILES_ROW), "long.html")
            .click(None)
            .await?;
        page.locator(handles::FILES_SOURCE_MODE).click(None).await?;

        let source = page.locator(handles::FILES_PRE);
        expect(source.clone())
            .to_contain_text("source line 79")
            .await?;
        let scrollable: bool = source
            .evaluate(
                "(element) => element.scrollHeight > element.clientHeight",
                None::<()>,
            )
            .await?;
        assert!(
            scrollable,
            "long HTML source did not get an internal scroller"
        );
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
