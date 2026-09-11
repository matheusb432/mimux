use mimux_models::connections::LanConfiguration;

use super::ConnectionError;

#[cqrsy::command]
pub async fn execute(pool: &sqlx::SqlitePool) -> Result<LanConfiguration, ConnectionError> {
    sqlx::query("INSERT INTO lan_configuration (singleton, enabled, port) VALUES (1, 0, 0) ON CONFLICT(singleton) DO NOTHING")
        .execute(pool).await?;
    let (enabled, port): (bool, u16) =
        sqlx::query_as("SELECT enabled, port FROM lan_configuration WHERE singleton = 1")
            .fetch_one(pool)
            .await?;
    Ok(LanConfiguration { enabled, port })
}
