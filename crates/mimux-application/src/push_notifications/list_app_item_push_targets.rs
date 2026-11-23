use anyhow::Context as _;
use mimux_models::push_notifications::app_items::AppItemPushTargets;

use crate::{
    apps::get_app_project_paths::home_project_order, ports::app_db::AppDb,
    projects::project_store::ProjectReadStore as _,
};

#[derive(Clone, Copy, Debug)]
pub struct ListAppItemPushTargets;

/// Reads which apps' items push: the managed projects' paths and settings, and whether a device
/// is subscribed.
#[cqrsy::query]
pub async fn execute(
    _: ListAppItemPushTargets,
    db: &impl AppDb,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<AppItemPushTargets> {
    let catalog = db.projects().list(db).await?;
    let home_order = home_project_order(connection).await?;
    let devices_subscribed = sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM push_subscription) AS "subscribed!: bool""#
    )
    .fetch_one(&mut *connection)
    .await
    .context("checking for push subscriptions")?;
    Ok(AppItemPushTargets::new(
        &catalog,
        &home_order,
        devices_subscribed,
    ))
}
