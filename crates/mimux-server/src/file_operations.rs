use std::{future::Future, sync::Arc};

use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    task::{JoinError, spawn_blocking},
};

const FILE_OPERATION_CONCURRENCY_MAX: usize = 4;

#[derive(Clone)]
pub(crate) struct FileOperationAdmission {
    permits: Arc<Semaphore>,
}

impl Default for FileOperationAdmission {
    fn default() -> Self {
        Self::new(FILE_OPERATION_CONCURRENCY_MAX)
    }
}

impl FileOperationAdmission {
    fn new(permit_count: usize) -> Self {
        assert!(permit_count > 0, "file operation permits must be nonzero");
        Self {
            permits: Arc::new(Semaphore::new(permit_count)),
        }
    }

    pub(crate) async fn run<F, Fut, T>(&self, operation: F) -> Result<T, FileOperationError>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = T> + 'static,
        T: Send + 'static,
    {
        let permit = self.try_acquire().ok_or(FileOperationError::Overloaded)?;
        Self::run_permitted(permit, operation).await
    }

    pub(crate) fn try_acquire(&self) -> Option<OwnedSemaphorePermit> {
        self.permits.clone().try_acquire_owned().ok()
    }

    pub(crate) async fn run_permitted<F, Fut, T>(
        permit: OwnedSemaphorePermit,
        operation: F,
    ) -> Result<T, FileOperationError>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = T> + 'static,
        T: Send + 'static,
    {
        let runtime = tokio::runtime::Handle::current();
        spawn_blocking(move || {
            let _permit = permit;
            runtime.block_on(operation())
        })
        .await
        .map_err(FileOperationError::Join)
    }
}

#[derive(Debug)]
pub(crate) enum FileOperationError {
    Overloaded,
    Join(JoinError),
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Condvar, Mutex, mpsc},
        time::Duration,
    };

    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn saturated_admission_rejects_without_queueing_or_waiting() {
        let admission = FileOperationAdmission::new(1);
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_sender, started_receiver) = mpsc::channel();
        let first_admission = admission.clone();
        let first_release = release.clone();
        let first = tokio::spawn(async move {
            first_admission
                .run(move || async move {
                    started_sender.send(()).unwrap();
                    let (lock, condition) = &*first_release;
                    let released = lock.lock().unwrap();
                    drop(
                        condition
                            .wait_while(released, |released| !*released)
                            .unwrap(),
                    );
                })
                .await
        });
        started_receiver
            .recv_timeout(Duration::from_secs(1))
            .expect("first operation acquired the only permit");

        let second = tokio::time::timeout(Duration::from_secs(1), admission.run(|| async {}))
            .await
            .expect("saturated admission did not wait for the held permit");

        assert!(matches!(second, Err(FileOperationError::Overloaded)));

        let (lock, condition) = &*release;
        *lock.lock().unwrap() = true;
        condition.notify_one();
        first.await.unwrap().unwrap();
    }
}
