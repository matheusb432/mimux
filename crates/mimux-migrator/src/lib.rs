//! One-shot Mimux database migration process root.

use clap::Parser as _;

#[derive(clap::Parser)]
#[command(
    name = "mimux-migrator",
    version,
    about = "Apply Mimux application database migrations"
)]
struct Cli {}

/// Parses and runs the `mimux-migrator` process root.
///
/// # Panics
///
/// Panics if Tokio cannot initialize the process runtime.
#[tokio::main(flavor = "current_thread")]
pub async fn run() -> anyhow::Result<()> {
    Cli::parse();
    let path = mimux_infra::db::database_path()?;
    let pool = mimux_infra::db::build_migration_pool(&path).await?;
    mimux_infra::db::migrate_database(&path, &pool).await?;
    mimux_infra::db::check_database_ready(&pool).await?;
    println!("Database migrations are current: `{}`", path.display());
    Ok(())
}
