use anyhow::Context as _;
use mimux_models::MachineName;

use crate::database;

#[derive(Debug)]
pub struct AdoptLocalMachineName {
    /// This machine's name, as `[remote] name` configures it.
    pub name: MachineName,
}

#[derive(Debug, Eq, PartialEq)]
pub struct AdoptedLocalMachineName {
    /// The name the database recorded for this machine when it differed, whose tabs now read as
    /// another machine's.
    pub name_previous: Option<MachineName>,
    /// The tabs without a host that took the name.
    pub terminal_tabs_named: u64,
}

/// Records `name` as the database's machine and gives it the saved tabs that name no machine,
/// which an earlier Mimux or an imported snapshot left. A session has one tab, so such a tab
/// whose session already has a tab under `name` goes. Tabs under a name recorded before keep it,
/// so a mistaken name leaves every tab where it was once corrected.
#[cqrsy::command]
pub async fn execute(
    command: AdoptLocalMachineName,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<AdoptedLocalMachineName> {
    let name = command.name.as_ref();
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting the local machine name adoption")?;
    let name_recorded = sqlx::query_scalar::<_, String>(
        "SELECT name FROM local_machine WHERE local_machine_id = 1",
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("reading the recorded local machine name")?;
    sqlx::query(
        "DELETE FROM project_terminal_tab WHERE host IS NULL AND session_name IN ( \
             SELECT session_name FROM project_terminal_tab WHERE host = ?1 \
         )",
    )
    .bind(name)
    .execute(&mut *transaction)
    .await
    .context("closing unnamed tabs of sessions with a named tab")?;
    let terminal_tabs_named =
        sqlx::query("UPDATE project_terminal_tab SET host = ?1 WHERE host IS NULL")
            .bind(name)
            .execute(&mut *transaction)
            .await
            .context("naming this machine's tabs")?
            .rows_affected();
    sqlx::query(
        "INSERT INTO local_machine (local_machine_id, name) VALUES (1, ?1) \
         ON CONFLICT (local_machine_id) DO UPDATE SET name = excluded.name \
         WHERE name IS NOT excluded.name",
    )
    .bind(name)
    .execute(&mut *transaction)
    .await
    .context("recording the local machine name")?;
    transaction
        .commit()
        .await
        .context("committing the local machine name adoption")?;
    let name_previous = name_recorded
        .filter(|recorded| recorded != name)
        .map(|recorded| {
            MachineName::try_new(recorded).context("validating the recorded local machine name")
        })
        .transpose()?;
    Ok(AdoptedLocalMachineName {
        name_previous,
        terminal_tabs_named,
    })
}
