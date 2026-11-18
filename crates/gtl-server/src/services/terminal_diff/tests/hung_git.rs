//! Reads whose Git processes block in a clean filter, observed through `/proc`.

use std::{
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use gtl_wire::terminal_diff::pages::SESSION_COUNT_MAX;
use tokio::sync::Semaphore;

use super::*;

const WORKERS_MAX: usize = 2;
const READ_DEADLINE_HEALTHY: Duration = Duration::from_secs(120);
const READ_DEADLINE_HUNG: Duration = Duration::from_secs(2);
const STOP_BOUND: Duration = Duration::from_secs(15);

async fn wait_until(mut done: impl FnMut() -> bool) -> bool {
    let bound = Instant::now() + STOP_BOUND;
    while !done() {
        if Instant::now() >= bound {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    true
}

/// The permits of a set of services that share them, to observe from outside those services.
struct Permits {
    workers: Arc<Semaphore>,
    readers: Arc<Semaphore>,
}

impl Permits {
    fn from_service(service: &TerminalDiffGrpcService) -> Self {
        Self {
            workers: service.workers.clone(),
            readers: service.readers.clone(),
        }
    }

    async fn wait_until_released(&self) -> TestResult {
        let released = wait_until(|| {
            self.workers.available_permits() == WORKERS_MAX
                && self.readers.available_permits() == SESSION_COUNT_MAX
        })
        .await;
        if released {
            return Ok(());
        }
        Err(format!(
            "permits still held after {STOP_BOUND:?}: {} of {WORKERS_MAX} workers and {} of \
             {SESSION_COUNT_MAX} readers are free",
            self.workers.available_permits(),
            self.readers.available_permits(),
        )
        .into())
    }
}

/// A service with a short deadline and a healthy one sharing its permits, so reads after the
/// hang run under the production deadline however busy the machine is.
fn services(state: &AppState) -> (TerminalDiffGrpcService, TerminalDiffGrpcService) {
    let hung = TerminalDiffGrpcService {
        read_deadline: READ_DEADLINE_HUNG,
        ..TerminalDiffGrpcService::new(state.clone())
    };
    let healthy = TerminalDiffGrpcService {
        state: state.clone(),
        workers: hung.workers.clone(),
        readers: hung.readers.clone(),
        overview_readers: hung.overview_readers.clone(),
        read_deadline: READ_DEADLINE_HEALTHY,
    };
    (hung, healthy)
}

fn repository_request(repository: &Path) -> v1::ReadTerminalDiffRequest {
    v1::ReadTerminalDiffRequest {
        working_directory: repository.to_string_lossy().into_owned(),
        target: Some(v1::DiffTarget {
            selection: Some(v1::diff_target::Selection::BaseRevision("HEAD".into())),
        }),
        text: None,
        changes: None,
    }
}

/// How long the clean filter blocks; long past any deadline here, short enough that a failing
/// fix only delays the test runtime's shutdown.
const FILTER_SLEEP_SECONDS: u32 = 45;

/// A repository whose clean filter blocks, recording the filter's and its Git's process IDs.
struct HungRepository {
    repository: TestRepository,
    recorded: PathBuf,
    _scripts: tempfile::TempDir,
}

impl HungRepository {
    fn new() -> TestResult<Self> {
        let repository = TestRepository::new();
        repository.write("hung.txt", "before\n");
        repository.commit_all("Base");
        let scripts = tempfile::tempdir()?;
        let recorded = scripts.path().join("recorded");
        let script = scripts.path().join("hang.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$$ $PPID\" >> '{}'\nexec sleep {FILTER_SLEEP_SECONDS}\n",
                recorded.display()
            ),
        )?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
        repository.git(&[
            "config",
            "filter.hang.clean",
            script.to_str().ok_or("script path")?,
        ]);
        repository.write(".gitattributes", "hung.txt filter=hang\n");
        repository.write("hung.txt", "after\n");
        Ok(Self {
            repository,
            recorded,
            _scripts: scripts,
        })
    }

    fn request(&self) -> v1::ReadTerminalDiffRequest {
        repository_request(self.repository.path())
    }

    /// The (filter, Git) process IDs of every filter that has started.
    fn processes(&self) -> TestResult<Vec<(u32, u32)>> {
        let Ok(recorded) = std::fs::read_to_string(&self.recorded) else {
            return Ok(Vec::new());
        };
        recorded
            .lines()
            .map(|line| {
                let (filter, git) = line.split_once(' ').ok_or("recorded processes")?;
                Ok((filter.parse()?, git.parse()?))
            })
            .collect()
    }

    async fn wait_for_filters(&self, count: usize) -> TestResult {
        let started = wait_until(|| {
            self.processes()
                .is_ok_and(|processes| processes.len() >= count)
        })
        .await;
        if started {
            return Ok(());
        }
        Err(format!("fewer than {count} filters started").into())
    }

    /// Checked once the permits are back: a read releases them only after reaping its Git.
    async fn assert_stopped(&self) -> TestResult {
        let processes = self.processes()?;
        assert!(!processes.is_empty(), "no Git process reached the filter");
        for (filter, git) in processes {
            assert!(
                !Path::new(&format!("/proc/{git}")).exists(),
                "Git process {git} is still running or was not reaped"
            );
            let stopped = wait_until(|| !process_is_running(filter)).await;
            assert!(stopped, "filter process {filter} is still running");
        }
        Ok(())
    }
}

fn process_is_running(process_id: u32) -> bool {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{process_id}/stat")) else {
        return false;
    };
    // The state follows the parenthesized command name; an exited orphan awaits init.
    stat.rsplit(')')
        .next()
        .is_some_and(|fields| !fields.trim_start().starts_with(['Z', 'X']))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hung_snapshot_read_stops_git_at_its_deadline_and_frees_its_worker() -> TestResult {
    tokio::time::timeout(TEST_BOUND, async {
        let data = tempfile::tempdir()?;
        let state = state(data.path()).await?;
        let (hung_service, healthy_service) = services(&state);
        let permits = Permits::from_service(&hung_service);
        let hung_served = ServedService::start(hung_service).await?;
        let healthy_served = ServedService::start(healthy_service).await?;
        let hung = HungRepository::new()?;
        let healthy = TestRepository::new();
        healthy.write("healthy.txt", "before\n");
        healthy.commit_all("Base");
        healthy.write("healthy.txt", "after\n");

        let mut client = hung_served.client();
        let started = Instant::now();
        let mut first = client
            .read_terminal_diff(hung.request())
            .await?
            .into_inner();
        let mut second = client
            .read_terminal_diff(hung.request())
            .await?
            .into_inner();
        let refused = client.read_terminal_diff(hung.request()).await.err();
        assert_eq!(
            refused.as_ref().and_then(decoded_failure),
            Some(Failure::Busy),
            "both workers should be held while Git hangs"
        );

        for stream in [&mut first, &mut second] {
            let failed = stream.message().await.err().ok_or("read should fail")?;
            assert_eq!(decoded_failure(&failed), Some(Failure::Unavailable));
        }
        permits.wait_until_released().await?;
        assert!(
            started.elapsed() < Duration::from_secs(u64::from(FILTER_SLEEP_SECONDS)),
            "{:?}",
            started.elapsed()
        );
        hung.assert_stopped().await?;

        let request = repository_request(healthy.path());
        let mut healthy_first = healthy_served.client();
        let mut healthy_second = healthy_served.client();
        let (read_first, read_second) = tokio::join!(
            read_snapshot(&mut healthy_first, request.clone()),
            read_snapshot(&mut healthy_second, request),
        );
        assert_eq!(read_first?.files().len(), 1);
        assert_eq!(read_second?.files().len(), 1);
        TestResult::Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread")]
async fn hung_page_opens_stop_git_at_their_deadline_and_free_every_reader() -> TestResult {
    tokio::time::timeout(TEST_BOUND, async {
        let data = tempfile::tempdir()?;
        let state = state(data.path()).await?;
        let (hung_service, healthy_service) = services(&state);
        let permits = Permits::from_service(&hung_service);
        let hung_served = ServedService::start(hung_service).await?;
        let healthy_served = ServedService::start(healthy_service).await?;
        let hung = HungRepository::new()?;
        let healthy = TestRepository::new();
        healthy.write("healthy.txt", "before\n");
        healthy.commit_all("Base");
        healthy.write("healthy.txt", "after\n");

        let mut sessions = Vec::new();
        for _ in 0..SESSION_COUNT_MAX {
            sessions.push(PageSession::open(&mut hung_served.client(), hung.request()).await?);
        }
        for session in &mut sessions {
            let failed = session
                .finish_opening()
                .await
                .err()
                .ok_or("open should fail")?;
            // A session past its worker wait reports Busy; both are the timeout contract.
            let failure = decoded_failure(&failed);
            assert!(
                matches!(failure, Some(Failure::Unavailable | Failure::Busy)),
                "{failure:?}"
            );
        }
        drop(sessions);
        permits.wait_until_released().await?;
        hung.assert_stopped().await?;

        let mut sessions = Vec::new();
        for _ in 0..SESSION_COUNT_MAX {
            let mut session = PageSession::open(
                &mut healthy_served.client(),
                repository_request(healthy.path()),
            )
            .await?;
            assert_eq!(session.finish_opening().await?, 1);
            sessions.push(session);
        }
        assert_eq!(sessions.len(), SESSION_COUNT_MAX);
        let refused = PageSession::open(
            &mut healthy_served.client(),
            repository_request(healthy.path()),
        )
        .await
        .err();
        assert_eq!(
            refused.as_ref().and_then(decoded_failure),
            Some(Failure::Busy),
            "the reader limit should still hold"
        );
        TestResult::Ok(())
    })
    .await?
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_leaving_stops_git_before_the_deadline_and_frees_the_permits() -> TestResult {
    tokio::time::timeout(TEST_BOUND, async {
        let data = tempfile::tempdir()?;
        let state = state(data.path()).await?;
        let (_, service) = services(&state);
        let permits = Permits::from_service(&service);
        let served = ServedService::start(service).await?;
        let hung = HungRepository::new()?;

        let mut client = served.client();
        let snapshot = client
            .read_terminal_diff(hung.request())
            .await?
            .into_inner();
        let page = PageSession::open(&mut client, hung.request()).await?;
        hung.wait_for_filters(2).await?;
        drop((snapshot, page));

        permits.wait_until_released().await?;
        hung.assert_stopped().await?;
        TestResult::Ok(())
    })
    .await?
}
