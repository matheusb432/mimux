use std::{sync::Arc, time::Duration};

use anyhow::Context as _;
use mimux_models::{Project, ProjectId};
use sqlx::SqlitePool;
use tokio::sync::Mutex;

use super::project_rows;
use crate::app_db::SqliteAppDbTransaction;

const PROJECT_CACHE_WAIT_MAX: Duration = Duration::from_secs(5);

#[derive(Default)]
struct ProjectSnapshot {
    generation: u64,
    loaded: bool,
    projects: Option<Arc<[Project]>>,
}

#[derive(Default)]
pub(crate) struct ProjectCache {
    snapshot: Mutex<ProjectSnapshot>,
    loading: Mutex<()>,
}

impl ProjectCache {
    async fn cached(&self) -> Option<Arc<[Project]>> {
        self.snapshot.lock().await.projects.clone()
    }

    async fn invalidate(&self) {
        let mut snapshot = self.snapshot.lock().await;
        snapshot.generation += 1;
        snapshot.projects = None;
    }

    pub(crate) async fn get(
        &self,
        id: &ProjectId,
        pool: &SqlitePool,
        writer: &Mutex<()>,
    ) -> anyhow::Result<Option<Project>> {
        let projects = self.list(pool, writer).await?;
        Ok(projects
            .binary_search_by(|project| project.id().cmp(id))
            .ok()
            .map(|index| projects[index].clone()))
    }

    pub(crate) async fn list(
        &self,
        pool: &SqlitePool,
        writer: &Mutex<()>,
    ) -> anyhow::Result<Arc<[Project]>> {
        if let Some(projects) = self.cached().await {
            return Ok(projects);
        }
        tokio::time::timeout(PROJECT_CACHE_WAIT_MAX, self.load(pool, writer))
            .await
            .context("waiting for current projects")?
    }

    pub(crate) async fn refresh(
        &self,
        pool: &SqlitePool,
        writer: &Mutex<()>,
    ) -> anyhow::Result<()> {
        if self.snapshot.lock().await.loaded {
            self.list(pool, writer).await?;
        }
        Ok(())
    }

    async fn load(&self, pool: &SqlitePool, writer: &Mutex<()>) -> anyhow::Result<Arc<[Project]>> {
        let _loading = self.loading.lock().await;
        loop {
            if let Some(projects) = self.cached().await {
                return Ok(projects);
            }
            // Accepted commits retain this gate even if their callers are cancelled.
            let writer = writer.lock().await;
            let generation = self.snapshot.lock().await.generation;
            drop(writer);
            let mut connection = pool
                .acquire()
                .await
                .context("acquiring project read connection")?;
            let projects: Arc<[Project]> =
                project_rows::load_projects(&mut connection).await?.into();
            let mut snapshot = self.snapshot.lock().await;
            if snapshot.generation == generation {
                snapshot.loaded = true;
                snapshot.projects = Some(Arc::clone(&projects));
                return Ok(projects);
            }
            // A project mutation overtook this fetch; discard its result.
        }
    }
}

pub(crate) async fn before_project_write(tx: &mut SqliteAppDbTransaction) {
    if !tx.projects_changed {
        tx.state.project_cache.invalidate().await;
        tx.projects_changed = true;
    }
}

#[cfg(test)]
mod tests;
