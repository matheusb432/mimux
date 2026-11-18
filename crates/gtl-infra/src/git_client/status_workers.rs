use std::{
    hash::{DefaultHasher, Hash as _, Hasher as _},
    num::NonZeroUsize,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use super::status_context::{self, StatusContextScope};

const WORKERS_MAX: usize = 8;
const CANCELLATION_GRACE: Duration = Duration::from_secs(1);

type Job = Box<dyn FnOnce() + Send>;

/// Status reads pinned to worker threads by repository path, so each opened repository stays
/// cached on one thread.
#[derive(Clone)]
pub struct StatusWorkers {
    queues: Arc<[mpsc::Sender<Job>]>,
}

#[derive(Debug, thiserror::Error)]
pub enum StatusWorkError {
    #[error("status work timed out")]
    TimedOut,
    #[error("status worker stopped")]
    Stopped,
}

impl StatusWorkers {
    /// Starts one worker per available core, up to eight.
    pub fn start() -> anyhow::Result<Self> {
        let count = std::thread::available_parallelism()
            .map_or(1, NonZeroUsize::get)
            .min(WORKERS_MAX);
        let queues = (0..count)
            .map(spawn_worker)
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(Self {
            queues: queues.into(),
        })
    }

    /// Runs each job on the worker owning its repository path and returns results in job order.
    ///
    /// After `deadline`, unfinished jobs are cancelled and reported as timed out.
    pub fn run<T, Work>(
        &self,
        jobs: impl IntoIterator<Item = (impl AsRef<Path>, Work)>,
        deadline: Duration,
    ) -> Vec<Result<T, StatusWorkError>>
    where
        T: Send + 'static,
        Work: FnOnce() -> T + Send + 'static,
    {
        let cancellation = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let mut results = Vec::new();
        for (index, (path, work)) in jobs.into_iter().enumerate() {
            results.push(Err(StatusWorkError::Stopped));
            let job = job(index, work, sender.clone(), cancellation.clone());
            let _ = self.queues[self.worker(path.as_ref())].send(job);
        }
        drop(sender);
        collect(&receiver, &mut results, deadline, &cancellation);
        results
    }

    fn worker(&self, path: &Path) -> usize {
        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);
        usize::try_from(hasher.finish() % self.queues.len() as u64).unwrap_or_default()
    }
}

fn spawn_worker(index: usize) -> anyhow::Result<mpsc::Sender<Job>> {
    let (sender, receiver) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name(format!("gtl-status-{index}"))
        .spawn(move || serve(&receiver))?;
    Ok(sender)
}

fn serve(receiver: &mpsc::Receiver<Job>) {
    let _scope = StatusContextScope::retained();
    for job in receiver {
        job();
    }
}

fn job<T, Work>(
    index: usize,
    work: Work,
    sender: mpsc::Sender<(usize, T)>,
    cancellation: Arc<AtomicBool>,
) -> Job
where
    T: Send + 'static,
    Work: FnOnce() -> T + Send + 'static,
{
    Box::new(move || {
        let work =
            std::panic::AssertUnwindSafe(|| status_context::with_cancellation(cancellation, work));
        if let Ok(result) = std::panic::catch_unwind(work) {
            let _ = sender.send((index, result));
        }
    })
}

fn collect<T>(
    receiver: &mpsc::Receiver<(usize, T)>,
    results: &mut [Result<T, StatusWorkError>],
    deadline: Duration,
    cancellation: &AtomicBool,
) {
    let started = Instant::now();
    loop {
        match receiver.recv_timeout(deadline.saturating_sub(started.elapsed())) {
            Ok((index, result)) => results[index] = Ok(result),
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => break,
        }
    }
    cancellation.store(true, Ordering::Relaxed);
    let cancelled = Instant::now();
    while let Ok((index, result)) =
        receiver.recv_timeout(CANCELLATION_GRACE.saturating_sub(cancelled.elapsed()))
    {
        results[index] = Ok(result);
    }
    for result in results {
        if matches!(result, Err(StatusWorkError::Stopped)) {
            *result = Err(StatusWorkError::TimedOut);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_keep_job_order_and_late_jobs_time_out() {
        let workers = StatusWorkers::start().unwrap();
        let results = workers.run(
            (0..16).map(|index| (format!("/repository-{index}"), move || index * 2)),
            Duration::from_secs(10),
        );
        assert_eq!(
            results.into_iter().map(Result::unwrap).collect::<Vec<_>>(),
            (0..16).map(|index| index * 2).collect::<Vec<_>>()
        );
        let slow = workers.run(
            [("/slow", || std::thread::sleep(Duration::from_secs(3)))],
            Duration::from_millis(50),
        );
        assert!(matches!(slow[..], [Err(StatusWorkError::TimedOut)]));
        let panicked = workers.run(
            [("/panic", || {
                std::panic::resume_unwind(Box::new("status bug"))
            })],
            Duration::from_secs(10),
        );
        assert!(matches!(panicked[..], [Err(StatusWorkError::Stopped)]));
        assert!(workers.run([("/panic", || 1)], Duration::from_secs(10))[0].is_ok());
    }
}
