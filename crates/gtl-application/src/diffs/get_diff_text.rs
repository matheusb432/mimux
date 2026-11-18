use anyhow::{Context as _, bail};
use gtl_models::diffs::{DiffText, DiffTextId};
use sqlx::SqliteConnection;

#[cqrsy::query]
pub async fn execute(
    id: &DiffTextId,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Option<DiffText>> {
    let text_id = id.as_ref();
    let content = sqlx::query_scalar!(
        "SELECT content FROM git_diff_texts WHERE text_id = ?1",
        text_id,
    )
    .fetch_optional(&mut *connection)
    .await?;
    let Some(content) = content else {
        return Ok(None);
    };
    let text = DiffText::try_new(content).context("stored diff text exceeds its size limit")?;
    if text.id() != id {
        bail!("stored diff text {id} no longer matches its identity");
    }
    Ok(Some(text))
}
