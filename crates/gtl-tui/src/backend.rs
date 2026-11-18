use std::{collections::BTreeMap, time::Duration};

use futures_util::{Stream, StreamExt as _, stream};
use gtl_client::ViewerClientError;
use gtl_models::{
    failure::{Failure, SettingsFailure},
    projects::catalogue::ProjectId,
    settings::TuiPreferences,
};
use gtl_wire::{
    terminal_diff::{
        ReadTerminalDiff,
        overview::{ReadTerminalOverview, TerminalOverview},
    },
    viewer::{
        EditSettingsRequest, FieldUpdate, ResetSettings, ResetSettingsOk, ViewerSettingsRecovery,
        ViewerUserSettings, WatchViewer,
        commit_search::{SearchViewerCommits, ViewerCommitSearchResult},
        projects::{
            GetViewerProjectStatus, ListViewerProjects, SetViewerProjectStatus,
            UpdateViewerProject, ViewerProjectPage, ViewerProjectSelection, ViewerProjectStatus,
            ViewerProjectStatusUpdate, ViewerProjectsCursor,
        },
        push::{CreateViewerPush, ViewerPushPreview, ViewerPushRequest, ViewerPushStatus},
    },
};
use tokio::{sync::mpsc, task::JoinHandle, time::Instant};

use super::{
    document::Document,
    overview::{
        SectionLoaded, SectionRead,
        pending::{LISTING_PAGES_MAX, ListedProject, ListingRequest, ProjectListing},
        section::{SectionContent, SectionSource},
    },
    push::PushStart,
};

const PUSH_POLL_INTERVAL: Duration = Duration::from_millis(200);
const PUSH_WAIT_MAX: Duration = Duration::from_mins(10);
const STATUS_UPDATES_BUFFERED_MAX: usize = 64;
const COMMIT_SEARCH_DELAY: Duration = Duration::from_millis(150);
/// Project status queries that run at once, matching the server's status workers.
const STATUS_QUERIES_MAX: usize = 4;

/// User settings, or what repairing an invalid settings document needs.
pub(super) enum UserSettingsRead {
    Valid(Box<ViewerUserSettings>),
    Invalid(ViewerSettingsRecovery),
}

pub(super) struct Snapshot {
    pub document: Document,
    pub settings: Option<UserSettingsRead>,
    pub anchor: Option<gtl_wire::terminal_diff::pages::RowAnchor>,
}

pub(super) enum PushPlanned {
    Ready {
        request: ViewerPushRequest,
        preview: ViewerPushPreview,
    },
    Refused(Failure),
}

pub(super) enum PushFinished {
    Pushed,
    Failed(Failure),
}

/// A status a query or the watch reported for one project.
pub(super) enum StatusReport {
    Queried {
        project_id: ProjectId,
        result: anyhow::Result<ViewerProjectStatus>,
    },
    Changed(ViewerProjectStatusUpdate),
}

/// A background task whose reports arrive one at a time; dropping it stops the task.
pub(super) struct Reports<T> {
    receiver: mpsc::Receiver<T>,
    task: JoinHandle<()>,
}

impl<T> Reports<T> {
    pub async fn next(&mut self) -> Option<T> {
        self.receiver.recv().await
    }
}

impl<T> Drop for Reports<T> {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(super) async fn read_user_settings() -> anyhow::Result<UserSettingsRead> {
    gtl_stage_trace::mark!("settings.start");
    let mut viewer = gtl_client::ViewerClient::connect_local().await?;
    gtl_stage_trace::mark!("settings.connected");
    let settings = viewer.get_settings().await;
    gtl_stage_trace::mark!("settings.end");
    match settings {
        Ok(settings) => Ok(UserSettingsRead::Valid(Box::new(settings))),
        Err(ViewerClientError::Failed(Failure::Settings(SettingsFailure::Invalid { .. }))) => Ok(
            UserSettingsRead::Invalid(viewer.get_settings_recovery().await?),
        ),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn reread_user_settings() -> JoinHandle<anyhow::Result<UserSettingsRead>> {
    tokio::spawn(read_user_settings())
}

pub(super) fn search_commits(
    request: SearchViewerCommits,
) -> JoinHandle<anyhow::Result<ViewerCommitSearchResult>> {
    tokio::spawn(async move {
        tokio::time::sleep(COMMIT_SEARCH_DELAY).await;
        let mut viewer = gtl_client::ViewerClient::connect_local().await?;
        Ok(viewer.search_commits(request).await?)
    })
}

pub(super) fn edit_settings(request: EditSettingsRequest) -> JoinHandle<anyhow::Result<()>> {
    tokio::spawn(async move {
        let mut viewer = gtl_client::ViewerClient::connect_local().await?;
        viewer.edit_settings(request).await?;
        Ok(())
    })
}

pub(super) fn reset_settings(
    request: ResetSettings,
) -> JoinHandle<anyhow::Result<ResetSettingsOk>> {
    tokio::spawn(async move {
        let mut viewer = gtl_client::ViewerClient::connect_local().await?;
        Ok(viewer.reset_settings(request).await?)
    })
}

/// Writes only the preferences that differ from `saved`.
pub(super) fn save_preferences(
    saved: TuiPreferences,
    desired: TuiPreferences,
) -> JoinHandle<anyhow::Result<()>> {
    edit_settings(preference_changes(saved, desired))
}

fn preference_changes(saved: TuiPreferences, desired: TuiPreferences) -> EditSettingsRequest {
    fn changed<T: Copy + PartialEq>(saved: T, desired: T) -> FieldUpdate<T> {
        if saved == desired {
            FieldUpdate::Unchanged
        } else {
            FieldUpdate::Update(desired)
        }
    }
    EditSettingsRequest {
        tui_wrap_lines: changed(saved.wrap_lines, desired.wrap_lines),
        tui_full_context: changed(saved.full_context, desired.full_context),
        tui_files_sort: changed(saved.files_sort, desired.files_sort),
        ..EditSettingsRequest::default()
    }
}

/// Reads the diff, and the settings too unless the caller just read them.
pub(super) fn read_snapshot(
    request: ReadTerminalDiff,
    read_settings: bool,
    preferences: TuiPreferences,
    anchor: Option<gtl_wire::terminal_diff::pages::RowAnchor>,
) -> JoinHandle<anyhow::Result<Snapshot>> {
    tokio::spawn(async move {
        gtl_stage_trace::mark!("snapshot.task.start");
        let client = gtl_client::GtlClient::connect_local().await?;
        gtl_stage_trace::mark!("snapshot.connected");
        let (diff, settings) = tokio::try_join!(
            async {
                Ok::<_, anyhow::Error>(
                    client
                        .open_terminal_pages(
                            &request,
                            preferences.full_context,
                            preferences.files_sort == gtl_models::settings::DiffFilesSort::Changes,
                            anchor.clone(),
                        )
                        .await?,
                )
            },
            async {
                if read_settings {
                    read_user_settings().await.map(Some)
                } else {
                    Ok(None)
                }
            },
        )?;
        gtl_stage_trace::mark!("snapshot.pages.opened");
        let document =
            tokio::task::spawn_blocking(move || paged_document(diff, preferences.full_context))
                .await?;
        gtl_stage_trace::mark!("snapshot.document.built");
        Ok(Snapshot {
            document,
            settings,
            anchor,
        })
    })
}

async fn read_terminal_overview(request: ReadTerminalOverview) -> anyhow::Result<TerminalOverview> {
    gtl_stage_trace::mark!("section.task.start");
    let client = gtl_client::GtlClient::connect_local().await?;
    gtl_stage_trace::mark!("section.connected");
    let overview = client.read_terminal_overview(&request).await?;
    gtl_stage_trace::mark!("section.overview.read");
    Ok(overview)
}

/// Reads one comparison's commits and file statistics without diff rows.
pub(super) fn read_overview(
    request: ReadTerminalOverview,
) -> JoinHandle<anyhow::Result<TerminalOverview>> {
    tokio::spawn(read_terminal_overview(request))
}

/// Reads an Overview section: a repository's overview, or a text diff's files from its pages
/// manifest.
pub(super) fn read_section(read: SectionRead) -> JoinHandle<SectionLoaded> {
    tokio::spawn(async move {
        let result = match &read.comparison {
            SectionSource::Repository(request) => read_terminal_overview(request.clone())
                .await
                .map(|overview| SectionContent::from_overview(overview, &read.source)),
            SectionSource::Text { label, .. } => {
                let request = read
                    .comparison
                    .diff_request(gtl_wire::terminal_diff::TerminalChanges::Comparison);
                read_text_summary(&request)
                    .await
                    .map(|summary| SectionContent::from_text(summary, label))
            }
        };
        SectionLoaded { read, result }
    })
}

/// Opens the text's pages for their manifest, closing the stream once it arrives.
async fn read_text_summary(
    request: &ReadTerminalDiff,
) -> anyhow::Result<gtl_wire::terminal_diff::TerminalDiff> {
    let client = gtl_client::GtlClient::connect_local().await?;
    let opened = client
        .open_terminal_pages(request, false, false, None)
        .await?;
    Ok(opened.manifest.into_parts().0)
}

pub(super) fn read_rows(request: super::paging::RowRequest) -> JoinHandle<super::paging::RowRead> {
    tokio::spawn(async move {
        let result = request.session.rows(request.window).await;
        let result = match result {
            Ok(mut rows) => tokio::task::spawn_blocking(move || {
                for row in &mut rows {
                    super::document::sanitize_row(row);
                }
                rows
            })
            .await
            .map_err(anyhow::Error::from),
            Err(error) => Err(error),
        };
        super::paging::RowRead { request, result }
    })
}

pub(super) fn search_rows(
    request: super::paging::SearchRequest,
) -> JoinHandle<super::paging::SearchRead> {
    tokio::spawn(async move {
        let result = request.session.search(&request.query).await;
        super::paging::SearchRead { request, result }
    })
}

pub(super) fn copy_selection(
    request: super::paging::CopyRequest,
) -> JoinHandle<anyhow::Result<String>> {
    tokio::spawn(async move { request.session.copy(&request.selection).await })
}

pub(super) fn plan_push(push: CreateViewerPush) -> JoinHandle<anyhow::Result<PushPlanned>> {
    tokio::spawn(async move {
        let mut viewer = gtl_client::ViewerClient::connect_local().await?;
        let request = viewer.create_push(push).await?;
        match viewer.get_push(request).await? {
            ViewerPushStatus::Review(preview) => Ok(PushPlanned::Ready { request, preview }),
            ViewerPushStatus::Failed { failure } => Ok(PushPlanned::Refused(failure)),
            ViewerPushStatus::Queued | ViewerPushStatus::Running | ViewerPushStatus::Succeeded => {
                anyhow::bail!("the server started a push before it was confirmed")
            }
        }
    })
}

pub(super) fn start_push(start: PushStart) -> JoinHandle<anyhow::Result<PushStart>> {
    tokio::spawn(async move {
        let mut viewer = gtl_client::ViewerClient::connect_local().await?;
        viewer.start_push(start.request).await?;
        Ok(start)
    })
}

pub(super) fn watch_push(request: ViewerPushRequest) -> JoinHandle<anyhow::Result<PushFinished>> {
    tokio::spawn(async move {
        let mut viewer = gtl_client::ViewerClient::connect_local().await?;
        let deadline = Instant::now() + PUSH_WAIT_MAX;
        loop {
            match viewer.get_push(request).await? {
                ViewerPushStatus::Succeeded => return Ok(PushFinished::Pushed),
                ViewerPushStatus::Failed { failure } => return Ok(PushFinished::Failed(failure)),
                ViewerPushStatus::Review(_)
                | ViewerPushStatus::Queued
                | ViewerPushStatus::Running => {}
            }
            if Instant::now() >= deadline {
                anyhow::bail!("the push result is not available yet; it may still be running");
            }
            tokio::time::sleep(PUSH_POLL_INTERVAL).await;
        }
    })
}

pub(super) fn list_projects(
    request: ListViewerProjects,
) -> JoinHandle<anyhow::Result<ViewerProjectPage>> {
    tokio::spawn(async move {
        let mut viewer = gtl_client::ViewerClient::connect_local().await?;
        Ok(viewer.list_projects(request).await?)
    })
}

/// Lists the active projects in `request`'s scope and order, at most [`LISTING_PAGES_MAX`]
/// pages, then queries each one's status as Projects does, without following changes.
pub(super) fn list_pending_projects(
    request: ListingRequest,
) -> JoinHandle<anyhow::Result<ProjectListing>> {
    tokio::spawn(async move {
        let mut viewer = gtl_client::ViewerClient::connect_local().await?;
        let mut projects = Vec::new();
        let mut cursor = ViewerProjectsCursor::First;
        for _ in 0..LISTING_PAGES_MAX {
            let page = viewer.list_projects(request.page(cursor)).await?;
            let Some(last) = page.projects().last() else {
                break;
            };
            cursor = ViewerProjectsCursor::After(last.id.clone());
            let shown = u32::try_from(page.projects().len()).unwrap_or(u32::MAX);
            let complete = page.count_before().saturating_add(shown) >= page.total();
            projects.extend_from_slice(page.projects());
            if complete {
                break;
            }
        }
        let ids = projects.iter().map(|project| project.id.clone()).collect();
        let mut statuses = query_project_statuses(&viewer, ids)
            .filter_map(|(project_id, result)| async move { Some((project_id, result.ok()?)) })
            .collect::<BTreeMap<_, _>>()
            .await;
        let listed = projects
            .into_iter()
            .map(|project| ListedProject {
                status: statuses.remove(&project.id),
                project,
            })
            .collect();
        Ok(ProjectListing { projects: listed })
    })
}

/// Queries each project's status, at most [`STATUS_QUERIES_MAX`] at once, yielding each result
/// as it arrives.
fn query_project_statuses(
    viewer: &gtl_client::ViewerClient,
    project_ids: Vec<ProjectId>,
) -> impl Stream<Item = (ProjectId, anyhow::Result<ViewerProjectStatus>)> + use<> {
    let viewer = viewer.clone();
    stream::iter(project_ids)
        .map(move |project_id| {
            let mut viewer = viewer.clone();
            async move {
                let result = viewer
                    .get_project_status(GetViewerProjectStatus {
                        project_id: project_id.clone(),
                    })
                    .await
                    .map_err(anyhow::Error::from);
                (project_id, result)
            }
        })
        .buffer_unordered(STATUS_QUERIES_MAX)
}

/// Queries each project's status, then follows the server's changes to them.
pub(super) fn follow_project_statuses(selection: ViewerProjectSelection) -> Reports<StatusReport> {
    let (sender, receiver) = mpsc::channel(STATUS_UPDATES_BUFFERED_MAX);
    let task = tokio::spawn(async move {
        let Ok(mut viewer) = gtl_client::ViewerClient::connect_local().await else {
            return;
        };
        let mut watch = viewer
            .watch(WatchViewer {
                live_tab_id: None,
                projects: selection.clone(),
            })
            .await
            .ok();
        let mut statuses =
            std::pin::pin!(query_project_statuses(&viewer, selection.ids().to_vec()));
        while let Some((project_id, result)) = statuses.next().await {
            let report = StatusReport::Queried { project_id, result };
            if sender.send(report).await.is_err() {
                return;
            }
        }
        let Some(watch) = &mut watch else {
            return;
        };
        while let Ok(Some(changed)) = watch.message().await {
            if let Some(update) = changed.project_status
                && sender.send(StatusReport::Changed(update)).await.is_err()
            {
                return;
            }
        }
    });
    Reports { receiver, task }
}

pub(super) fn set_project_status(
    request: SetViewerProjectStatus,
) -> JoinHandle<anyhow::Result<()>> {
    tokio::spawn(async move {
        let mut viewer = gtl_client::ViewerClient::connect_local().await?;
        viewer.set_project_status(request).await?;
        Ok(())
    })
}

/// Saves a project's comparison branch, then its viewer push confirmation.
pub(super) fn save_project(
    comparison: Option<UpdateViewerProject>,
    confirmation: Option<EditSettingsRequest>,
) -> JoinHandle<anyhow::Result<()>> {
    tokio::spawn(async move {
        let mut viewer = gtl_client::ViewerClient::connect_local().await?;
        if let Some(request) = comparison {
            viewer.update_project(request).await?;
        }
        if let Some(request) = confirmation {
            viewer.edit_settings(request).await?;
        }
        Ok(())
    })
}

fn paged_document(
    diff: gtl_client::terminal_diff::pages::OpenedTerminalPages,
    full: bool,
) -> Document {
    let (summary, layouts) = diff.manifest.into_parts();
    let paths = summary
        .files()
        .iter()
        .map(|file| file.path.clone())
        .collect();
    let mut document = Document::from(summary);
    let mut pages = super::paging::Pages::new(
        super::paging::Session::new(diff.session),
        full,
        layouts,
        paths,
    );
    for (window, mut rows) in diff.initial.into_iter().rev() {
        for row in &mut rows {
            super::document::sanitize_row(row);
        }
        pages.insert(window, rows);
    }
    document.pages = Some(pages);
    document.initial_position = diff.position;
    document
}

#[cfg(test)]
mod tests {
    use gtl_models::settings::{DiffFilesSort, TuiPreferences};
    use gtl_wire::viewer::{EditSettingsRequest, FieldUpdate};

    use super::preference_changes;

    #[test]
    fn preference_saves_carry_only_the_changed_fields() {
        let saved = TuiPreferences::default();
        assert_eq!(
            preference_changes(saved, saved),
            EditSettingsRequest::default()
        );
        let desired = TuiPreferences {
            wrap_lines: false,
            full_context: false,
            files_sort: DiffFilesSort::Changes,
        };
        assert_eq!(
            preference_changes(saved, desired),
            EditSettingsRequest {
                tui_wrap_lines: FieldUpdate::Update(false),
                tui_files_sort: FieldUpdate::Update(DiffFilesSort::Changes),
                ..EditSettingsRequest::default()
            }
        );
    }
}
