//! Checks the browser's upload of several files picked at once, at the iPhone 11's size, against an
//! isolated server whose project `work` runs in a private tmux.
//!
//! In Files, the check opens the project and picks three files for its uploads folder, two of
//! them named alike as iOS names photos; the confirmation lists all three with their total, and
//! each lands in the folder, the second of the alike pair numbered. Into an ordinary folder, which
//! refuses a name it holds, the dialog numbers a repeated name before sending. When that folder
//! turns read-only as the second of three files commits, the dialog names that file, and Retry,
//! once the folder is writable, stores the rest, each file once. A pick holding a file over the
//! upload limit beside a small one selects nothing and names the large file.
//! In Chromium, which carries the terminal's WebTransport stream, the check also picks two files
//! through a terminal's quick upload and sees the completion dialog list both stored paths, then
//! closes a quick upload whose second file failed and sees the first file's path listed.
//!
//! `just e2e-upload-batch` builds the debug application and runs the check in headless `WebKit`,
//! the engine iOS uses, and Chromium, writing screenshots under
//! `.artifacts/upload-batch-check/<engine>/`, with a failure's page and accessibility tree beside
//! them.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerProcess},
    browser::{self, Engine},
    handles,
    tmux_project::TmuxProjectFixture,
};
use mimux_client::request;
use mimux_models::{UploadFileBytes, cmd_palette::CMD_PALETTE_MENU_ENTRIES_MAX};
use mimux_wire::pb::{
    GetCommandPaletteMenuGraphRequest, ListCommandPaletteRootMenusRequest,
    ListTerminalActionsRequest, ReplaceTerminalActionPlacementsRequest, TerminalActionPlacement,
    TerminalBuiltInAction, terminal_action_definition,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, FilePayload, GetByRoleOptions, Page, Route},
};

const MAIN_TAB_PATH: &str = "/workspaces/projects/wrk/1/terminal";
/// The project's uploads folder, as the project leaves it by default.
const UPLOADS_FOLDER: &str = ".mimux/uploaded";
/// Ordinary folders of the project, which refuse a name they already hold.
const REPEATS_FOLDER: &str = "inbox";
/// The request that moves an uploaded file into its folder.
const COMMIT_ROUTE: &str = "**/CommitUploadSession";
const FAILURE_FOLDER: &str = "drafts";
/// Covers the uploads and the listing's refresh.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(30);
/// More files than the dialog shows at once on the phone's screen.
const LONG_PICK_FILES: usize = 15;
/// Longer than the dialog's and toast's opening motion.
const MOTION_SETTLE: Duration = Duration::from_millis(600);

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    let engine = Engine::from_env()?;
    let started = Instant::now();
    let artifacts = custom_report::workspace_root()?
        .join(".artifacts/upload-batch-check")
        .join(engine.name());
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;

    let (fixture, mut options) = TmuxProjectFixture::create("mimux-upload-batch-")?;
    for folder in [REPEATS_FOLDER, FAILURE_FOLDER] {
        fs::create_dir(fixture.project_directory().join(folder))?;
    }
    options.log_path = Some(artifacts.join("server.log"));
    let server = app::start(options).await?;
    if engine == Engine::Chromium {
        place_quick_upload_in_command_palette(&server).await?;
    }
    // A page whose service worker handles fetches hides its requests from Playwright's routes,
    // which the failure scenario needs.
    let session = browser::open_with(|options| options.service_workers("block".to_owned())).await?;
    let check = Check {
        server: &server,
        page: &session.page,
        uploads: fixture.project_directory().join(UPLOADS_FOLDER),
        project: fixture.project_directory().to_owned(),
        artifacts: &artifacts,
    };
    let outcome = check.run(engine).await;
    if outcome.is_err() {
        let _ = session
            .page
            .screenshot_to_file(&artifacts.join("failure.png"), None)
            .await;
        if let Ok(tree) = session.page.aria_snapshot(None).await {
            let _ = fs::write(artifacts.join("failure-accessibility.yaml"), tree);
        }
    }
    let closed = session.close().await;
    drop(server);
    drop(fixture);
    outcome?;
    closed?;
    println!(
        "{} uploaded every picked file in {:.1?}; screenshots in {}",
        engine.name(),
        started.elapsed(),
        artifacts.display()
    );
    Ok(())
}

/// Puts the quick upload action, which no default layout shows, in every command palette root
/// menu with room for it.
async fn place_quick_upload_in_command_palette(server: &ServerProcess) -> Result<()> {
    let client = server.client().await?;
    let actions = client
        .terminal_actions()
        .list_terminal_actions(request(ListTerminalActionsRequest {}))
        .await?
        .into_inner()
        .actions;
    let quick_upload = actions
        .iter()
        .find(|action| {
            action
                .configuration
                .as_ref()
                .and_then(|configuration| configuration.definition.as_ref())
                .and_then(|definition| definition.value.as_ref())
                .is_some_and(|value| {
                    *value
                        == terminal_action_definition::Value::BuiltIn(
                            TerminalBuiltInAction::QuickUpload.into(),
                        )
                })
        })
        .context("the server seeds no quick upload action")?;
    let menus = client
        .terminal_actions()
        .list_command_palette_root_menus(request(ListCommandPaletteRootMenusRequest {}))
        .await?
        .into_inner()
        .menus;
    let mut roots_with_room = Vec::new();
    for menu in &menus {
        let graph = client
            .terminal_actions()
            .get_command_palette_menu_graph(request(GetCommandPaletteMenuGraphRequest {
                cmd_palette_menu_id: menu.command_palette_menu_id,
            }))
            .await?
            .into_inner()
            .command_palette
            .context("a root menu without its graph")?;
        let has_room = graph.menus.iter().any(|candidate| {
            candidate.command_palette_menu_id == menu.command_palette_menu_id
                && candidate.entries.len() < CMD_PALETTE_MENU_ENTRIES_MAX
        });
        if has_room {
            roots_with_room.push(menu.command_palette_menu_id);
        }
    }
    ensure!(
        !roots_with_room.is_empty(),
        "every command palette root menu is full"
    );
    client
        .terminal_actions()
        .replace_terminal_action_placements(request(ReplaceTerminalActionPlacementsRequest {
            terminal_action_id: quick_upload.terminal_action_id,
            placement: Some(TerminalActionPlacement {
                command_palette_menu_ids: roots_with_room,
                terminal_keybar_ids: Vec::new(),
            }),
        }))
        .await
        .context("placing quick upload in the command palette")?;
    Ok(())
}

struct Check<'run> {
    server: &'run ServerProcess,
    page: &'run Page,
    uploads: PathBuf,
    project: PathBuf,
    artifacts: &'run Path,
}

impl Check<'_> {
    async fn run(&self, engine: Engine) -> Result<()> {
        self.server.authorize(self.page).await?;
        self.files_keep_a_long_pick_usable()
            .await
            .context("Files keeps the confirmation of a long pick usable")?;
        self.files_upload_every_picked_file()
            .await
            .context("Files uploads every picked file")?;
        self.files_number_repeated_names_for_an_ordinary_folder()
            .await
            .context("Files numbers repeated names for an ordinary folder")?;
        self.files_retry_continues_from_the_file_that_failed()
            .await
            .context("Files' Retry continues from the file that failed")?;
        self.files_selects_nothing_when_one_file_is_too_large()
            .await
            .context("Files selects nothing from a pick with a file over the limit")?;
        if engine == Engine::Chromium {
            self.quick_upload_lists_every_path()
                .await
                .context("the quick upload lists every uploaded path")?;
            self.quick_upload_close_after_a_failure_lists_the_uploaded_path()
                .await
                .context("closing the quick upload after a failure lists what uploaded")?;
        }
        Ok(())
    }

    async fn files_keep_a_long_pick_usable(&self) -> Result<()> {
        self.open_files_upload_picker(FilesUploadTarget::UPLOADS)
            .await?;
        let names = (1..=LONG_PICK_FILES)
            .map(|number| format!("IMG_{number:04}.HEIC"))
            .collect::<Vec<_>>();
        let picked = names
            .iter()
            .map(|name| (name.as_str(), b"photo".as_slice()))
            .collect::<Vec<_>>();
        self.page
            .get_by_test_id(handles::FILES_UPLOAD_INPUT.value())
            .set_input_files_payload_multiple(&payloads(&picked), None)
            .await?;
        let dialog = self.page.get_by_role(
            AriaRole::Alertdialog,
            Some(named(&format!("Upload {LONG_PICK_FILES} files?"))),
        );
        expect(dialog.clone()).to_be_visible().await?;
        settle().await;
        for (what, locator) in [
            (
                "the destination",
                self.page
                    .get_by_test_id(handles::FILES_UPLOAD_FOLDER.value()),
            ),
            (
                "Upload",
                self.page
                    .get_by_test_id(handles::FILES_UPLOAD_CONFIRM.value()),
            ),
        ] {
            let bounds = locator
                .bounding_box()
                .await?
                .with_context(|| format!("{what} has no box"))?;
            ensure!(
                bounds.y >= 0.0
                    && bounds.y + bounds.height <= f64::from(browser::PHONE_VIEWPORT.height),
                "{what} lies outside the phone's screen: {bounds:?}"
            );
        }
        self.page
            .screenshot_to_file(&self.artifacts.join("files-confirm-many.png"), None)
            .await?;
        dialog
            .get_by_role(AriaRole::Button, Some(named("Close")))
            .click(None)
            .await?;
        expect(dialog)
            .to_be_hidden()
            .await
            .context("Close dismisses the pick")?;
        ensure!(
            !self.uploads.join(&names[0]).exists(),
            "closing the confirmation uploaded a file"
        );
        Ok(())
    }

    async fn files_upload_every_picked_file(&self) -> Result<()> {
        self.open_files_upload_picker(FilesUploadTarget::UPLOADS)
            .await?;
        let picked = [
            ("notes.txt", b"plain notes".as_slice()),
            ("IMG_0001.JPG", b"first photo".as_slice()),
            ("IMG_0001.JPG", b"second photo".as_slice()),
        ];
        self.page
            .get_by_test_id(handles::FILES_UPLOAD_INPUT.value())
            .set_input_files_payload_multiple(&payloads(&picked), None)
            .await
            .context("picking three files at once")?;
        let dialog = self
            .page
            .get_by_role(AriaRole::Alertdialog, Some(named("Upload 3 files?")));
        expect(dialog.clone())
            .to_be_visible()
            .await
            .context("one dialog confirms the whole pick")?;
        expect(dialog.get_by_role(AriaRole::Listitem, None))
            .to_have_count(picked.len())
            .await
            .context("the dialog lists each picked file")?;
        expect(dialog.get_by_text("Total size", true))
            .to_be_visible()
            .await?;
        settle().await;
        self.page
            .screenshot_to_file(&self.artifacts.join("files-confirm-several.png"), None)
            .await?;

        self.page
            .get_by_test_id(handles::FILES_UPLOAD_CONFIRM.value())
            .click(None)
            .await?;
        expect(self.page.get_by_text("Uploaded 3 files", true))
            .with_timeout(UPLOAD_TIMEOUT)
            .to_be_visible()
            .await
            .context("the toast counts the uploaded files")?;
        self.expect_uploaded(&[
            ("notes.txt", b"plain notes".as_slice()),
            ("IMG_0001.JPG", b"first photo".as_slice()),
            ("IMG_0001 (1).JPG", b"second photo".as_slice()),
        ])
        .await
    }

    async fn files_number_repeated_names_for_an_ordinary_folder(&self) -> Result<()> {
        self.open_files_upload_picker(FilesUploadTarget::folder(REPEATS_FOLDER))
            .await?;
        let picked = [
            ("IMG_0002.JPG", b"left photo".as_slice()),
            ("IMG_0002.JPG", b"right photo".as_slice()),
        ];
        self.page
            .get_by_test_id(handles::FILES_UPLOAD_INPUT.value())
            .set_input_files_payload_multiple(&payloads(&picked), None)
            .await?;
        let dialog = self
            .page
            .get_by_role(AriaRole::Alertdialog, Some(named("Upload 2 files?")));
        expect(dialog.get_by_text("IMG_0002 (1).JPG", true))
            .to_be_visible()
            .await
            .context("the dialog lists the repeat under its numbered name")?;
        self.page
            .get_by_test_id(handles::FILES_UPLOAD_CONFIRM.value())
            .click(None)
            .await?;
        expect_folder_holds(
            &self.project.join(REPEATS_FOLDER),
            &[
                ("IMG_0002.JPG", b"left photo".as_slice()),
                ("IMG_0002 (1).JPG", b"right photo".as_slice()),
            ],
        )
        .await
    }

    /// The folder turns read-only as the second file commits, so that file fails after the
    /// first landed; once it is writable again, Retry sends the rest.
    async fn files_retry_continues_from_the_file_that_failed(&self) -> Result<()> {
        let folder = self.project.join(FAILURE_FOLDER);
        self.lock_folder_at_second_commit(&folder).await?;
        self.open_files_upload_picker(FilesUploadTarget::folder(FAILURE_FOLDER))
            .await?;
        let picked = [
            ("a.txt", b"first".as_slice()),
            ("b.txt", b"second".as_slice()),
            ("c.txt", b"third".as_slice()),
        ];
        self.page
            .get_by_test_id(handles::FILES_UPLOAD_INPUT.value())
            .set_input_files_payload_multiple(&payloads(&picked), None)
            .await?;
        self.page
            .get_by_test_id(handles::FILES_UPLOAD_CONFIRM.value())
            .click(None)
            .await?;
        expect(
            self.page
                .get_by_test_id(handles::FILES_UPLOAD_ERROR.value()),
        )
        .with_timeout(UPLOAD_TIMEOUT)
        .to_contain_text("b.txt (2 of 3) did not upload")
        .await
        .context("the dialog names the file that failed")?;
        settle().await;
        self.page
            .screenshot_to_file(&self.artifacts.join("files-failed-partway.png"), None)
            .await?;
        set_folder_writable(&folder, true)?;
        self.page
            .get_by_role(AriaRole::Button, Some(named("Retry")))
            .click(None)
            .await?;
        expect(self.page.get_by_text("Uploaded 3 files", true))
            .with_timeout(UPLOAD_TIMEOUT)
            .to_be_visible()
            .await?;
        self.page.unroute(COMMIT_ROUTE).await?;
        expect_folder_holds(&folder, &picked).await?;
        let stored = fs::read_dir(&folder)?.count();
        ensure!(
            stored == picked.len(),
            "the folder holds {stored} files rather than 3"
        );
        Ok(())
    }

    /// Opens the project's terminal and its quick upload from the command palette.
    async fn open_quick_upload_picker(&self) -> Result<()> {
        self.page
            .goto(&self.server.url(MAIN_TAB_PATH), None)
            .await?;
        expect(self.page.locator(handles::active_terminal_host("work")))
            .with_timeout(UPLOAD_TIMEOUT)
            .to_be_visible()
            .await
            .context("the project's terminal shows")?;
        self.page
            .get_by_test_id(handles::TERMINAL_COMMAND_PALETTE.value())
            .click(None)
            .await?;
        self.page
            .get_by_role(AriaRole::Group, Some(named("Command palette actions")))
            .get_by_role(AriaRole::Button, Some(named("Quick upload")))
            .click(None)
            .await?;
        Ok(())
    }

    /// Makes `folder` read-only as the second upload from now commits, so that file fails.
    async fn lock_folder_at_second_commit(&self, folder: &Path) -> Result<()> {
        let commits = Arc::new(AtomicUsize::new(0));
        let folder = folder.to_owned();
        self.page
            .route(COMMIT_ROUTE, move |route| {
                let lock = commits.fetch_add(1, Ordering::SeqCst) == 1;
                continue_commit(route, lock.then(|| folder.clone()))
            })
            .await?;
        Ok(())
    }

    /// Closing the quick upload after its second file failed shows the first file's path.
    async fn quick_upload_close_after_a_failure_lists_the_uploaded_path(&self) -> Result<()> {
        self.lock_folder_at_second_commit(&self.uploads).await?;
        self.open_quick_upload_picker().await?;
        let picked = [
            ("kept.txt", b"kept".as_slice()),
            ("refused.txt", b"refused".as_slice()),
        ];
        self.page
            .get_by_test_id("quick-upload-input")
            .set_input_files_payload_multiple(&payloads(&picked), None)
            .await?;
        self.page
            .get_by_test_id("quick-upload-confirm")
            .click(None)
            .await?;
        expect(self.page.get_by_test_id("quick-upload-error"))
            .with_timeout(UPLOAD_TIMEOUT)
            .to_contain_text("refused.txt (2 of 2) did not upload")
            .await?;
        self.page
            .get_by_role(AriaRole::Button, Some(named("Close")))
            .click(None)
            .await?;
        let results = self
            .page
            .get_by_role(AriaRole::Alertdialog, Some(named("Upload complete")))
            .get_by_test_id("quick-upload-result");
        expect(results.clone())
            .to_have_count(1)
            .await
            .context("the completion dialog lists the file that uploaded")?;
        expect(results)
            .to_have_text(&format!("{}/kept.txt", self.uploads.display()))
            .await?;
        self.page.unroute(COMMIT_ROUTE).await?;
        set_folder_writable(&self.uploads, true)?;
        Ok(())
    }

    async fn files_selects_nothing_when_one_file_is_too_large(&self) -> Result<()> {
        self.open_files_upload_picker(FilesUploadTarget::UPLOADS)
            .await?;
        let input = self
            .page
            .get_by_test_id(handles::FILES_UPLOAD_INPUT.value());
        // Playwright refuses file payloads above 50 MB, which the upload limit exceeds, so the
        // page builds the large file itself.
        let picked = input
            .evaluate::<serde_json::Value, serde_json::Value>(
                "(input, files) => {
                    const transfer = new DataTransfer();
                    for (const file of files) {
                        transfer.items.add(new File([new Uint8Array(file.size)], file.name));
                    }
                    input.files = transfer.files;
                    input.dispatchEvent(new Event('change', { bubbles: true }));
                    return input.files.length;
                }",
                Some(serde_json::json!([
                    { "name": "small.txt", "size": 12 },
                    { "name": "huge.bin", "size": UploadFileBytes::SIZE_BYTES_MAX_U64 + 1 },
                ])),
            )
            .await
            .context("picking a small and a large file at once")?;
        ensure!(picked == 2, "the input holds {picked} files rather than 2");
        let toast = self.page.get_by_text("No file was selected", false);
        expect(toast.clone())
            .with_timeout(UPLOAD_TIMEOUT)
            .to_be_visible()
            .await
            .context("a toast says nothing was selected")?;
        expect(toast)
            .to_contain_text("huge.bin")
            .await
            .context("the toast names the file over the limit")?;
        settle().await;
        self.page
            .screenshot_to_file(&self.artifacts.join("files-too-large.png"), None)
            .await?;
        expect(
            self.page
                .get_by_test_id(handles::FILES_UPLOAD_CONFIRM.value()),
        )
        .to_be_hidden()
        .await
        .context("no confirmation opens")?;
        ensure!(
            !self.uploads.join("small.txt").exists(),
            "the small file of the rejected pick was uploaded"
        );
        Ok(())
    }

    async fn quick_upload_lists_every_path(&self) -> Result<()> {
        self.open_quick_upload_picker().await?;
        let picked = [
            ("screen shot.png", b"screen shot".as_slice()),
            ("IMG_0001.JPG", b"third photo".as_slice()),
        ];
        self.page
            .get_by_test_id("quick-upload-input")
            .set_input_files_payload_multiple(&payloads(&picked), None)
            .await
            .context("picking two files through the quick upload")?;
        expect(
            self.page
                .get_by_role(AriaRole::Alertdialog, Some(named("Upload 2 files?"))),
        )
        .to_be_visible()
        .await?;
        settle().await;
        self.page
            .screenshot_to_file(&self.artifacts.join("quick-confirm-several.png"), None)
            .await?;
        self.page
            .get_by_test_id("quick-upload-confirm")
            .click(None)
            .await?;
        let complete = self
            .page
            .get_by_role(AriaRole::Alertdialog, Some(named("Upload complete")));
        let results = complete.get_by_test_id("quick-upload-result");
        expect(results.clone())
            .with_timeout(UPLOAD_TIMEOUT)
            .to_have_count(picked.len())
            .await
            .context("the completion dialog lists both paths")?;
        let uploads = self.uploads.display().to_string();
        expect(results.nth(0))
            .to_have_text(&format!("{uploads}/screen shot.png"))
            .await?;
        expect(results.nth(1))
            .to_have_text(&format!("{uploads}/IMG_0001 (2).JPG"))
            .await?;
        expect(complete.get_by_role(AriaRole::Button, Some(named("Copy paths"))))
            .to_be_visible()
            .await?;
        settle().await;
        self.page
            .screenshot_to_file(&self.artifacts.join("quick-complete-several.png"), None)
            .await?;
        self.expect_uploaded(&[
            ("screen shot.png", b"screen shot".as_slice()),
            ("IMG_0001 (2).JPG", b"third photo".as_slice()),
        ])
        .await
    }

    /// Opens the project from the Files root, and `target`'s folder in it if it names one, and
    /// chooses the uploads folder or the current folder from the upload menu, which opens the
    /// picker.
    async fn open_files_upload_picker(&self, target: FilesUploadTarget) -> Result<()> {
        self.page.goto(&self.server.url("/files"), None).await?;
        let mut rows = vec!["work"];
        rows.extend(target.folder);
        for row in rows {
            self.page
                .locator(handles::file_row(row))
                .click(None)
                .await
                .with_context(|| format!("opening {row} in Files"))?;
        }
        let upload_button = self
            .page
            .get_by_test_id(handles::FILES_UPLOAD_BUTTON.value());
        expect(upload_button.clone())
            .with_timeout(UPLOAD_TIMEOUT)
            .to_be_enabled()
            .await?;
        upload_button.click(None).await?;
        let menu_action = self.page.locator(match target.folder {
            None => "[aria-label='Upload to uploads folder']",
            Some(_) => "[aria-label='Upload to current folder']",
        });
        expect(menu_action.clone()).to_be_enabled().await?;
        menu_action.click(None).await?;
        Ok(())
    }

    /// Waits until the uploads folder holds each of `expected`'s files with its bytes.
    async fn expect_uploaded(&self, expected: &[(&str, &[u8])]) -> Result<()> {
        expect_folder_holds(&self.uploads, expected).await
    }
}

/// Waits until `folder` holds each of `expected`'s files with its bytes.
async fn expect_folder_holds(folder: &Path, expected: &[(&str, &[u8])]) -> Result<()> {
    let expected = expected
        .iter()
        .map(|(name, bytes)| ((*name).to_owned(), bytes.to_vec()))
        .collect::<BTreeMap<_, _>>();
    let deadline = Instant::now() + UPLOAD_TIMEOUT;
    loop {
        let stored = expected
            .keys()
            .filter_map(|name| {
                fs::read(folder.join(name))
                    .ok()
                    .map(|bytes| (name.clone(), bytes))
            })
            .collect::<BTreeMap<_, _>>();
        if stored == expected {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!(
                "{} holds {:?} rather than {:?}",
                folder.display(),
                stored.keys().collect::<Vec<_>>(),
                expected.keys().collect::<Vec<_>>()
            );
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Where the upload menu sends a pick: the project's uploads folder, or a folder of the project
/// as the current folder.
#[derive(Clone, Copy)]
struct FilesUploadTarget {
    folder: Option<&'static str>,
}

impl FilesUploadTarget {
    const UPLOADS: Self = Self { folder: None };

    const fn folder(folder: &'static str) -> Self {
        Self {
            folder: Some(folder),
        }
    }
}

/// Lets a commit through, first making `lock` read-only when it names a folder.
async fn continue_commit(route: Route, lock: Option<PathBuf>) -> playwright_rs::Result<()> {
    if let Some(folder) = lock {
        set_folder_writable(&folder, false)?;
    }
    route.continue_(None).await
}

fn set_folder_writable(folder: &Path, writable: bool) -> playwright_rs::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    let mode = if writable { 0o755 } else { 0o555 };
    fs::set_permissions(folder, fs::Permissions::from_mode(mode))
        .map_err(|error| playwright_rs::Error::ProtocolError(error.to_string()))
}

/// Waits out the opening motion of a dialog or toast, so a screenshot shows it settled.
async fn settle() {
    tokio::time::sleep(MOTION_SETTLE).await;
}

fn payloads(files: &[(&str, &[u8])]) -> Vec<FilePayload> {
    files
        .iter()
        .map(|(name, bytes)| FilePayload::new(*name, "application/octet-stream", bytes.to_vec()))
        .collect()
}

fn named(name: &str) -> GetByRoleOptions {
    GetByRoleOptions::default().name(name).exact(true)
}
