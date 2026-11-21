use mimux_models::ProjectId;

/// The git module's view of core's projects, which decides how gtl opens one.
pub trait GitProjects: Send + Sync + 'static {
    /// Whether gtl manages `project`; false while the git module does not run.
    fn manages(&self, project: &ProjectId) -> impl Future<Output = anyhow::Result<bool>> + Send;
}
