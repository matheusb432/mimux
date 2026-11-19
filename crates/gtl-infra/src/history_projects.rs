use gtl_application::history::associate_render_projects;

use crate::app_state::SqliteAppState;

impl SqliteAppState {
    /// Associates each unassociated render with the git project whose directory it read.
    pub async fn associate_render_projects(&self) -> anyhow::Result<()> {
        let projects = self.catalogue_projects().await?;
        associate_render_projects::execute(&projects, &mut *self.connection().await?).await
    }
}
