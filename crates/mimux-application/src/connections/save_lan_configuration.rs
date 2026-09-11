use mimux_models::connections::LanConfiguration;

use super::ConnectionError;

#[cqrsy::command]
pub async fn execute(
    configuration: LanConfiguration,
    pool: &sqlx::SqlitePool,
) -> Result<(), ConnectionError> {
    sqlx::query("UPDATE lan_configuration SET enabled = ?, port = ? WHERE singleton = 1")
        .bind(configuration.enabled)
        .bind(configuration.port)
        .execute(pool)
        .await?;
    Ok(())
}
