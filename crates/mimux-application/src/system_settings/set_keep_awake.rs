use anyhow::Context as _;
use mimux_models::system_settings::{KeepAwake, PowerSource};

#[derive(Debug)]
pub struct SetKeepAwake {
    pub source: PowerSource,
    pub mode: KeepAwake,
}

#[cqrsy::command]
pub async fn execute(
    command: SetKeepAwake,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<()> {
    let mode = command.mode.as_str();
    let result = match command.source {
        PowerSource::PluggedIn => {
            sqlx::query!(
                "UPDATE system_settings SET keep_awake = ?1 WHERE system_settings_id = 1",
                mode,
            )
            .execute(connection)
            .await
        }
        PowerSource::Battery => sqlx::query!(
            "UPDATE system_settings SET keep_awake_on_battery = ?1 WHERE system_settings_id = 1",
            mode,
        )
        .execute(connection)
        .await,
    }
    .context("saving the sleep setting")?;
    anyhow::ensure!(
        result.rows_affected() == 1,
        "global system settings row is missing"
    );
    Ok(())
}
