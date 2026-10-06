use mimux_models::connections::LanConfiguration;

use super::ConnectionError;

#[cqrsy::command]
pub async fn execute(pool: &sqlx::SqlitePool) -> Result<LanConfiguration, ConnectionError> {
    if let Some((enabled, port)) =
        sqlx::query_as("SELECT enabled, port FROM lan_configuration WHERE singleton = 1")
            .fetch_optional(pool)
            .await?
    {
        return Ok(LanConfiguration { enabled, port });
    }
    let inserted = sqlx::query_as::<_, (bool, u16)>(
        "INSERT INTO lan_configuration (singleton, enabled, port) VALUES (1, 0, 0) \
         ON CONFLICT(singleton) DO NOTHING RETURNING enabled, port",
    )
    .fetch_all(pool)
    .await?
    .pop();
    if let Some((enabled, port)) = inserted {
        return Ok(LanConfiguration { enabled, port });
    }

    // A concurrent initializer won the insert; read its saved configuration.
    let (enabled, port): (bool, u16) =
        sqlx::query_as("SELECT enabled, port FROM lan_configuration WHERE singleton = 1")
            .fetch_one(pool)
            .await?;
    Ok(LanConfiguration { enabled, port })
}
