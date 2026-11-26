//! Pushes running at once, each from its plan through its result, reported to the screen that
//! started it.

use std::{
    collections::{HashMap, VecDeque},
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use futures_util::{StreamExt as _, stream::FuturesUnordered};
use gtl_models::{failure::Failure, paths::RepositoryRoot};
use gtl_wire::viewer::push::CreateViewerPush;
use tokio::task::{JoinError, JoinHandle};

use crate::{
    app::App,
    backend::{self, PushFinished, PushPlanned},
    document::printable,
    help,
    push::{self, PushId, PushReview, PushStart},
};

/// Pushes planned, waiting for review, or running at once, which bounds the server operations
/// one session follows.
const PUSHES_MAX: usize = 32;

/// The screen that started a push and reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PushOrigin {
    Overview,
    Diff,
    Projects,
}

/// A push being planned, started, or watched.
struct PushJob {
    origin: PushOrigin,
    /// The project's name for status messages.
    name: String,
    /// What confirming the push started, once it did.
    start: Option<PushStart>,
}

/// One push's background step, named by its push.
struct StepTask<T> {
    push: PushId,
    task: JoinHandle<T>,
}

impl<T> Future for StepTask<T> {
    type Output = (PushId, Result<T, JoinError>);

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let push = self.push;
        Pin::new(&mut self.task)
            .poll(context)
            .map(|result| (push, result))
    }
}

pub(super) enum PushStep {
    Planned(anyhow::Result<PushPlanned>),
    Started(anyhow::Result<PushStart>),
    Finished(anyhow::Result<PushFinished>),
}

#[derive(Default)]
pub(super) struct Pushes {
    id_next: u64,
    jobs: HashMap<PushId, PushJob>,
    plans: FuturesUnordered<StepTask<anyhow::Result<PushPlanned>>>,
    starts: FuturesUnordered<StepTask<anyhow::Result<PushStart>>>,
    watches: FuturesUnordered<StepTask<anyhow::Result<PushFinished>>>,
    /// Reviews waiting for their screen's open confirmation to close, oldest first.
    reviews: VecDeque<(PushOrigin, PushReview)>,
}

impl Pushes {
    /// The next step any push finished, waiting forever while none runs.
    pub async fn next(&mut self) -> (PushId, Result<PushStep, JoinError>) {
        tokio::select! {
            biased;
            Some((push, result)) = self.plans.next() => (push, result.map(PushStep::Planned)),
            Some((push, result)) = self.starts.next() => (push, result.map(PushStep::Started)),
            Some((push, result)) = self.watches.next() => (push, result.map(PushStep::Finished)),
            else => std::future::pending().await,
        }
    }

    /// Plans `request` for `origin`, unless [`PUSHES_MAX`] pushes are already under way.
    pub fn plan(&mut self, origin: PushOrigin, request: CreateViewerPush, app: &mut App) {
        if self.jobs.len() + self.reviews.len() >= PUSHES_MAX {
            let status = format!("{PUSHES_MAX} pushes are under way; wait for one to finish");
            set_status(app, origin, status);
            return;
        }
        let push = PushId::new(self.id_next);
        self.id_next += 1;
        self.jobs.insert(
            push,
            PushJob {
                origin,
                name: request_name(&request),
                start: None,
            },
        );
        self.plans.push(StepTask {
            push,
            task: backend::plan_push(request),
        });
    }

    /// Starts a push its screen confirmed or that needs no confirmation.
    pub fn start(&mut self, origin: PushOrigin, start: PushStart) {
        let push = start.id;
        self.jobs.insert(
            push,
            PushJob {
                origin,
                name: start.name.clone(),
                start: Some(start.clone()),
            },
        );
        self.starts.push(StepTask {
            push,
            task: backend::start_push(start),
        });
    }

    pub fn advance(&mut self, push: PushId, step: PushStep, app: &mut App) {
        let describe_failure = app.presentation.describe_failure;
        match step {
            PushStep::Planned(Ok(PushPlanned::Ready { request, preview })) => {
                let Some(job) = self.jobs.get(&push) else {
                    return;
                };
                let review = PushReview {
                    id: push,
                    confirmation: (app.presentation.push_confirmation)(&preview),
                    request,
                    preview,
                };
                self.offer(job.origin, review, app);
            }
            PushStep::Planned(Ok(PushPlanned::Refused(failure)))
            | PushStep::Finished(Ok(PushFinished::Failed(failure))) => {
                self.failed(push, failure, app);
            }
            PushStep::Started(Ok(start)) => self.watches.push(StepTask {
                push,
                task: backend::watch_push(start.request),
            }),
            PushStep::Finished(Ok(PushFinished::Pushed)) => {
                let Some(job) = self.jobs.remove(&push) else {
                    return;
                };
                let Some(start) = job.start else {
                    return;
                };
                app.push_landed(&start.landing);
                report(app, job.origin, push, push::pushed_text(&start));
            }
            PushStep::Planned(Err(error))
            | PushStep::Started(Err(error))
            | PushStep::Finished(Err(error)) => {
                if let Some(job) = self.jobs.remove(&push) {
                    let status = format!("{}: {}", job.name, describe_failure(&error));
                    report(app, job.origin, push, status);
                }
            }
        }
    }

    /// Offers the reviews waiting for a confirmation to close, in the order they arrived.
    pub fn offer_waiting(&mut self, app: &mut App) {
        for (origin, review) in std::mem::take(&mut self.reviews) {
            self.offer(origin, review, app);
        }
    }

    /// Opens `review`'s confirmation, which then holds the push until it is confirmed, or starts
    /// it when the preference skips confirmation; an open confirmation makes it wait.
    fn offer(&mut self, origin: PushOrigin, review: PushReview, app: &mut App) {
        if !review.preview.no_confirmation && reviewing(app, origin) {
            self.reviews.push_back((origin, review));
            return;
        }
        self.jobs.remove(&review.id);
        let start = match origin {
            PushOrigin::Overview => app.overview.review_push(review),
            PushOrigin::Diff => app
                .diff
                .as_mut()
                .and_then(|diff| diff.pager.review_push(review)),
            PushOrigin::Projects => app.projects.review_push(review),
        };
        if let Some(start) = start {
            self.start(origin, start);
        }
    }

    fn failed(&mut self, push: PushId, failure: Failure, app: &mut App) {
        let Some(job) = self.jobs.remove(&push) else {
            return;
        };
        let text = push::failure_text(
            failure,
            app.presentation.describe_failure,
            &help::refresh_hint(&app.keybindings),
        );
        report(app, job.origin, push, format!("{}: {text}", job.name));
    }

    /// Stops following pushes, waiting at most `wait_max` only for starts the server has not
    /// acknowledged, since the server owns a started push; reports the first start that failed.
    pub async fn finish(self, wait_max: Duration) -> anyhow::Result<()> {
        for step in &self.plans {
            step.task.abort();
        }
        for step in &self.watches {
            step.task.abort();
        }
        let starts = self.starts.collect::<Vec<_>>();
        let results = tokio::time::timeout(wait_max, starts).await.map_err(|_| {
            anyhow::anyhow!("the server did not confirm a push started before the terminal closed")
        })?;
        results
            .into_iter()
            .try_for_each(|(_, result)| result?.map(drop))
    }
}

/// The name a push's status messages use until its preview names the project.
fn request_name(request: &CreateViewerPush) -> String {
    let repository: &RepositoryRoot = match request {
        CreateViewerPush::Project { path } | CreateViewerPush::TerminalProject { path } => path,
        CreateViewerPush::Terminal { checkout, .. } => &checkout.repository,
        CreateViewerPush::View { .. } => return "The diff".into(),
    };
    printable(repository.project_name().as_ref())
}

fn reviewing(app: &App, origin: PushOrigin) -> bool {
    match origin {
        PushOrigin::Overview => app.overview.reviewing_push(),
        PushOrigin::Diff => app
            .diff
            .as_ref()
            .is_some_and(|diff| diff.pager.reviewing_push()),
        PushOrigin::Projects => app.projects.reviewing_push(),
    }
}

/// Ends push `push` on its screen with `status`.
fn report(app: &mut App, origin: PushOrigin, push: PushId, status: String) {
    match origin {
        PushOrigin::Overview => app.overview.push_finished(push, status),
        PushOrigin::Diff => {
            if let Some(diff) = &mut app.diff {
                diff.pager.push_finished(push, status);
            }
        }
        PushOrigin::Projects => app.projects.push_finished(push, status),
    }
}

fn set_status(app: &mut App, origin: PushOrigin, status: String) {
    match origin {
        PushOrigin::Overview => app.overview.status = status,
        PushOrigin::Diff => {
            if let Some(diff) = &mut app.diff {
                diff.pager.status = status;
            }
        }
        PushOrigin::Projects => app.projects.status = status,
    }
}

#[cfg(test)]
mod tests {
    use gtl_models::{failure::PushFailure, projects::scope::ProjectScopeFilter};
    use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::{
        Confirmation, Launch, Presentation,
        backend::UserSettingsRead,
        overview::{
            pending::project_source,
            tests::pending::{answer, landing, listed, path, seeded, three_pending, unpinned},
        },
        push::PushLanding,
        tests::push::review,
        views::View,
    };

    fn app() -> App {
        App::new(
            UserSettingsRead::Valid(Box::new(crate::tests::user_settings())),
            Launch::Pending { pinned: None },
            ProjectScopeFilter::DefaultScope,
            Presentation {
                describe_failure: |error| error.to_string(),
                push_confirmation: |_| Confirmation {
                    heading: "Confirm push".into(),
                    details: Vec::new(),
                    question: String::new(),
                },
            },
            true,
        )
    }

    /// A push from Projects whose plan is running.
    fn planning(pushes: &mut Pushes, id: u64) -> PushId {
        let push = PushId::new(id);
        pushes.jobs.insert(
            push,
            PushJob {
                origin: PushOrigin::Projects,
                name: "example-project".into(),
                start: None,
            },
        );
        push
    }

    /// A push from Projects the server is running, landing `landing` on project `name`.
    fn running(
        pushes: &mut Pushes,
        app: &mut App,
        id: u64,
        name: &str,
        landing: PushLanding,
    ) -> PushId {
        let push = PushId::new(id);
        let start = PushStart {
            id: push,
            name: name.into(),
            landing,
            ..review(true).start()
        };
        let start = app.projects.push_started(start);
        pushes.jobs.insert(
            push,
            PushJob {
                origin: PushOrigin::Projects,
                name: name.into(),
                start: Some(start),
            },
        );
        push
    }

    /// An app with three listed Overview sections and no page or section read left to start.
    fn listed_app() -> App {
        let mut app = app();
        app.overview = listed(unpinned(), three_pending());
        assert!(app.projects.take_page_request().is_some());
        app
    }

    fn pushed() -> PushStep {
        PushStep::Finished(Ok(PushFinished::Pushed))
    }

    fn ready() -> PushStep {
        let review = review(false);
        PushStep::Planned(Ok(PushPlanned::Ready {
            request: review.request,
            preview: review.preview,
        }))
    }

    fn starting(pushes: &mut Pushes, id: u64, task: JoinHandle<anyhow::Result<PushStart>>) {
        pushes.starts.push(StepTask {
            push: PushId::new(id),
            task,
        });
    }

    #[tokio::test]
    async fn quitting_waits_a_bounded_time_for_an_unacknowledged_start() {
        let mut pushes = Pushes::default();
        starting(&mut pushes, 0, tokio::spawn(std::future::pending()));
        let error = pushes.finish(Duration::from_millis(10)).await.unwrap_err();
        assert_eq!(
            error.to_string(),
            "the server did not confirm a push started before the terminal closed"
        );
    }

    #[tokio::test]
    async fn quitting_lets_every_start_reach_the_server_and_reports_the_first_failure() {
        let mut pushes = Pushes::default();
        starting(
            &mut pushes,
            0,
            tokio::spawn(async { Err(anyhow::anyhow!("the connection closed")) }),
        );
        let acknowledged = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = acknowledged.clone();
        starting(
            &mut pushes,
            1,
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(20)).await;
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(review(true).start())
            }),
        );
        let error = pushes.finish(Duration::from_secs(5)).await.unwrap_err();
        assert_eq!(error.to_string(), "the connection closed");
        assert!(acknowledged.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn a_review_waits_for_the_open_confirmation_and_failures_name_their_project() {
        let mut app = app();
        app.show(View::Projects);
        let mut pushes = Pushes::default();
        let first = planning(&mut pushes, 0);
        let second = planning(&mut pushes, 1);
        let third = planning(&mut pushes, 2);
        pushes.advance(first, ready(), &mut app);
        pushes.advance(second, ready(), &mut app);
        assert!(app.projects.reviewing_push());
        assert_eq!(pushes.reviews.len(), 1, "the second review waits");
        assert!(
            !pushes.jobs.contains_key(&first),
            "the open confirmation holds the first push"
        );
        pushes.offer_waiting(&mut app);
        assert_eq!(pushes.reviews.len(), 1, "it waits while the first is open");

        app.handle(&Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(!app.projects.reviewing_push());
        pushes.offer_waiting(&mut app);
        assert!(app.projects.reviewing_push(), "the second review opens");
        assert!(pushes.reviews.is_empty());

        pushes.advance(
            third,
            PushStep::Planned(Ok(PushPlanned::Refused(Failure::Push(
                PushFailure::NothingToPush,
            )))),
            &mut app,
        );
        assert_eq!(app.projects.status, "example-project: Already up to date");
        assert!(pushes.jobs.is_empty());
    }

    #[test]
    fn a_push_landing_from_projects_refreshes_projects_and_rereads_only_its_section() {
        let mut app = listed_app();
        app.show(View::Projects);
        let mut pushes = Pushes::default();
        let push = running(&mut pushes, &mut app, 0, "alpha", landing("alpha", 'a'));
        pushes.advance(push, pushed(), &mut app);
        assert_eq!(app.projects.status, "Pushed 2 commits from alpha");
        assert!(!app.projects.push_progress.is_running());
        assert!(
            app.projects.take_page_request().is_some(),
            "Projects reads its page again"
        );
        let read = app.overview.take_read_request().unwrap();
        assert_eq!(read.source, project_source(&path("alpha")));
        assert!(
            app.overview.take_read_request().is_none(),
            "only alpha reads again"
        );
        assert!(app.overview.take_listing_request().is_none());
        assert_eq!(app.views.top(), View::Projects, "the screen stays");
    }

    #[test]
    fn a_failed_push_from_projects_rereads_nothing() {
        let mut app = listed_app();
        let mut pushes = Pushes::default();
        let refused = running(&mut pushes, &mut app, 0, "alpha", landing("alpha", 'a'));
        pushes.advance(
            refused,
            PushStep::Finished(Ok(PushFinished::Failed(Failure::Push(
                PushFailure::NothingToPush,
            )))),
            &mut app,
        );
        assert_eq!(app.projects.status, "alpha: Already up to date");
        let unknown = running(&mut pushes, &mut app, 1, "beta", landing("beta", 'b'));
        pushes.advance(
            unknown,
            PushStep::Finished(Err(anyhow::anyhow!("the connection closed"))),
            &mut app,
        );
        assert_eq!(app.projects.status, "beta: the connection closed");
        assert!(!app.projects.push_progress.is_running());
        assert!(app.overview.take_read_request().is_none());
        assert!(app.projects.take_page_request().is_none());
    }

    #[test]
    fn concurrent_pushes_from_projects_each_reread_their_own_section() {
        let mut app = listed_app();
        let mut pushes = Pushes::default();
        let alpha = running(&mut pushes, &mut app, 0, "alpha", landing("alpha", 'a'));
        let beta = running(&mut pushes, &mut app, 1, "beta", landing("beta", 'b'));
        let alpha_again = running(&mut pushes, &mut app, 2, "alpha", landing("alpha", 'a'));
        pushes.advance(beta, pushed(), &mut app);
        pushes.advance(alpha, pushed(), &mut app);
        assert!(app.projects.push_progress.is_running(), "one push remains");
        let reads = std::iter::from_fn(|| app.overview.take_read_request()).collect::<Vec<_>>();
        let sources = reads
            .iter()
            .map(|read| read.source.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            sources,
            [
                project_source(&path("alpha")),
                project_source(&path("beta"))
            ],
            "gamma stays"
        );

        pushes.advance(alpha_again, pushed(), &mut app);
        assert!(!app.projects.push_progress.is_running());
        assert!(
            app.overview.take_read_request().is_none(),
            "alpha's read is still running"
        );
        answer(&mut app.overview, &reads[0], seeded(&path("alpha")));
        let read = app.overview.take_read_request().unwrap();
        assert_eq!(read.source, project_source(&path("alpha")));
    }
}
