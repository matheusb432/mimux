use gtl_application::history::associate_render_projects;

use crate::app_state::SqliteAppState;

impl SqliteAppState {
    pub async fn associate_render_projects(&self) -> anyhow::Result<()> {
        associate_render_projects::execute((), &mut *self.connection().await?).await
    }
}
