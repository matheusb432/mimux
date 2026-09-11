use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    browser::PHONE_VIEWPORT,
    console, handles,
};
use playwright_rs::{
    expect,
    protocol::{Locator, Page, SelectOption, Viewport},
};

use crate::support::{Spec, dialog, get_button, get_button_within, get_list};

async fn assert_example_order(rows: Locator, names: &[&str]) -> Result<()> {
    expect(rows.clone()).to_have_count(names.len()).await?;
    for (index, name) in names.iter().enumerate() {
        expect(rows.nth(i32::try_from(index)?))
            .to_have_text(name)
            .await?;
    }
    Ok(())
}

async fn choose_file_sort_order(page: &Page) -> Result<()> {
    let help = get_button(page, "About file sorting");
    help.tap(None).await?;
    expect(page.get_by_text("Applies only on the client-side", true))
        .to_be_visible()
        .await?;
    help.press("Escape", None).await?;
    expect(page.get_by_text("Applies only on the client-side", true))
        .not()
        .to_be_visible()
        .await?;

    let setting = get_button(page, "File sort order");
    expect(setting.clone())
        .to_contain_text("Folders first / Server order")
        .await?;
    setting.tap(None).await?;
    let preview = get_list(page, "Example order").locator("li");
    assert_example_order(
        preview.clone(),
        &[
            "Folder1",
            "Folder10",
            "Folder2",
            "File1.txt",
            "File10.txt",
            "File2.txt",
        ],
    )
    .await?;
    let grouping = page.get_by_label("Grouping", true);
    let names = page.get_by_label("Name order", true);
    grouping
        .select_option(SelectOption::Label("Files first".to_owned()), None)
        .await?;
    names
        .select_option(SelectOption::Label("Natural order".to_owned()), None)
        .await?;
    assert_example_order(
        preview.clone(),
        &[
            "File1.txt",
            "File2.txt",
            "File10.txt",
            "Folder1",
            "Folder2",
            "Folder10",
        ],
    )
    .await?;
    get_button_within(&dialog(page), "Close")
        .click(None)
        .await?;
    expect(page.locator(handles::FILE_SORT_ORDER))
        .to_be_focused()
        .await?;
    expect(setting.clone())
        .to_contain_text("Folders first / Server order")
        .await?;

    setting.press("Enter", None).await?;
    expect(grouping.clone()).to_have_value("folders").await?;
    expect(names.clone()).to_have_value("server").await?;
    grouping
        .select_option(SelectOption::Label("Files first".to_owned()), None)
        .await?;
    names
        .select_option(SelectOption::Label("Natural order".to_owned()), None)
        .await?;
    get_button_within(&dialog(page), "Apply")
        .click(None)
        .await?;
    expect(setting.clone())
        .to_contain_text("Files first / Natural order")
        .await?;

    Ok(())
}

async fn verify_saved_file_sort_order(page: &Page) -> Result<()> {
    let setting = get_button(page, "File sort order");
    let grouping = page.get_by_label("Grouping", true);
    let names = page.get_by_label("Name order", true);
    expect(setting.clone())
        .to_contain_text("Files first / Natural order")
        .await?;
    setting.click(None).await?;
    grouping
        .select_option(SelectOption::Label("Folders first".to_owned()), None)
        .await?;
    grouping.press("Escape", None).await?;
    expect(page.locator(handles::FILE_SORT_ORDER))
        .to_be_focused()
        .await?;
    setting.click(None).await?;
    expect(grouping.clone()).to_have_value("files").await?;
    names
        .select_option(SelectOption::Label("Server order".to_owned()), None)
        .await?;
    page.mouse().click(5.0, 5.0, None).await?;
    expect(page.locator(handles::FILE_SORT_ORDER))
        .to_be_focused()
        .await?;
    setting.click(None).await?;
    expect(names).to_have_value("natural").await?;
    get_button_within(&dialog(page), "Close")
        .click(None)
        .await?;

    let language = page.locator(handles::APPLICATION_LANGUAGE);
    language
        .select_option(SelectOption::Label("Português (Brasil)".to_owned()), None)
        .await?;
    get_button(page, "Sobre a ordenação de arquivos")
        .tap(None)
        .await?;
    expect(page.get_by_text("Aplicado somente client-side", true))
        .to_be_visible()
        .await?;
    get_button(page, "Ordem de arquivos").tap(None).await?;
    assert_example_order(
        get_list(page, "Exemplo de ordem").locator("li"),
        &[
            "Arquivo1.txt",
            "Arquivo2.txt",
            "Arquivo10.txt",
            "Pasta1",
            "Pasta2",
            "Pasta10",
        ],
    )
    .await?;
    Ok(())
}

async fn file_sort_workflow(name: &str, viewport: Viewport, mobile: bool) -> Result<()> {
    let Some(spec) = Spec::start_with(name, move |options| {
        options.viewport(viewport).is_mobile(mobile).has_touch(true)
    })
    .await?
    else {
        return Ok(());
    };

    let outcome = async {
        let directory = tempfile::tempdir()?;
        for name in ["Folder1", "Folder10", "Folder2"] {
            std::fs::create_dir(directory.path().join(name))?;
        }
        for name in ["File1.txt", "File10.txt", "File2.txt"] {
            std::fs::write(directory.path().join(name), "example")?;
        }
        let server = app::start(ServerOptions {
            home: Some(directory.path().to_owned()),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        server.authorize(page).await?;
        page.goto(&server.url("/"), None).await?;
        get_button(page, "Settings").click(None).await?;
        page.locator(handles::SYSTEM_SETTINGS_ROW)
            .click(None)
            .await?;

        choose_file_sort_order(page).await?;

        server.authorize(page).await?;

        page.goto(&server.url("/"), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        for (index, name) in [
            "File1.txt",
            "File2.txt",
            "File10.txt",
            "Folder1",
            "Folder2",
            "Folder10",
        ]
        .iter()
        .enumerate()
        {
            expect(
                page.locator(format!(
                    "{}:not([data-file-name=\"..\"])",
                    handles::FILES_ROW.selector()
                ))
                .nth(i32::try_from(index)?),
            )
            .to_have_attribute("data-file-name", name)
            .await?;
        }

        get_button(page, "Files options").click(None).await?;
        get_button(page, "Settings").click(None).await?;
        page.locator(handles::SYSTEM_SETTINGS_ROW)
            .click(None)
            .await?;
        verify_saved_file_sort_order(page).await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}

#[tokio::test]
async fn file_sort_preview_and_persistence_on_phone() -> Result<()> {
    file_sort_workflow("file_sort_phone", PHONE_VIEWPORT, true).await
}

#[tokio::test]
async fn file_sort_preview_and_persistence_on_desktop() -> Result<()> {
    file_sort_workflow(
        "file_sort_desktop",
        Viewport {
            width: 1280,
            height: 800,
        },
        false,
    )
    .await
}
