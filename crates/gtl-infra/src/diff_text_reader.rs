use gtl_application::{diffs::get_diff_text, ports::DiffTextReader};
use gtl_models::diffs::{DiffText, DiffTextId};

use crate::app_state::SqliteAppState;

impl DiffTextReader for SqliteAppState {
    fn diff_text(&self, id: &DiffTextId) -> anyhow::Result<Option<DiffText>> {
        self.block_on(async { get_diff_text::execute(id, &mut *self.connection().await?).await })
    }
}
