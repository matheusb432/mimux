#![cfg(test)]

//! Upgrading gives each place of a custom action that launches pwf or gtl to the tool's built-in
//! action, and two boxes that upgrade apart and then sync hold one value without losing an edit
//! made after either upgrade.

use std::path::Path;

use mimux_application::{ports::app_db::AppDb as _, workspace::kinds::CoreRecordKinds};
use mimux_infra::app_db::SqliteAppDb;
use mimux_replica_application::{
    apply_replica_records::{self, ApplyReplicaRecords},
    get_replica_store::{self, GetReplicaStore},
    list_replica_records::{self, ListReplicaRecords},
    open_replica_store::{self, OpenReplicaStore},
};
use mimux_replica_models::{ReplicaStoreIncarnation, ReplicaSyncRevision, ReplicaWallTime};

const MIGRATIONS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../mimux-migrator/migrations");
/// The last migration before launchers give way to the tools' actions.
const TOOL_LAUNCHERS_PREVIOUS: i64 = 24;
/// Later migrations that add tables this build's record kinds read, which the box before the
/// upgrade needs too, since it replicates through this build's kinds.
const REPLICATED_TABLES_LATER: [i64; 1] = [29];
const NOW: ReplicaWallTime = ReplicaWallTime::from_unix_millis(1_800_000_000_000);

/// The custom actions the fixture adds: a gtl launcher among the first layout's floating controls,
/// a pwf launcher in its keybar and menu, an unplaced launcher, and a pwf action that only types.
const LAUNCHERS: &str = "BEGIN; \
    INSERT INTO terminal_action (terminal_action_kind, display_name, icon_id) VALUES \
        ('text', 'gtl', 'folder-code'), ('text', 'pwf', 'banana'), \
        ('text', 'git tools', 'git-branch'), ('text', 'pwf draft', 'pencil'); \
    INSERT INTO terminal_action_text (terminal_action_id, terminal_text, submit) \
    SELECT terminal_action_id, launch.text, launch.submit FROM terminal_action \
    JOIN (SELECT 'gtl' AS name, 'gtl tui' AS text, 1 AS submit \
          UNION ALL SELECT 'pwf', 'pwf tui', 1 \
          UNION ALL SELECT 'git tools', 'git-tools tui', 1 \
          UNION ALL SELECT 'pwf draft', 'pwf tui', 0) AS launch ON launch.name = display_name; \
    INSERT INTO terminal_control (terminal_action_id, opacity_behavior) \
    SELECT terminal_action_id, 'translucent_until_interaction' FROM terminal_action \
    WHERE display_name IN ('gtl', 'pwf', 'git tools'); \
    CREATE TEMP VIEW first_layout AS SELECT * FROM terminal_layout \
    JOIN terminal_layout_controls USING (terminal_layout_id) ORDER BY terminal_layout_id LIMIT 1; \
    INSERT INTO terminal_control_placement \
        (terminal_controls_id, keyboard_shown, position, terminal_control_id, x, y) \
    SELECT layout.terminal_controls_id, 0, \
        (SELECT ifnull(max(position), -1) + 1 FROM terminal_control_placement \
         WHERE terminal_controls_id = layout.terminal_controls_id AND keyboard_shown = 0), \
        control.terminal_control_id, 12.0, 388.0 \
    FROM first_layout AS layout, terminal_control AS control \
    JOIN terminal_action USING (terminal_action_id) WHERE display_name = 'gtl'; \
    INSERT INTO terminal_keybar_action (terminal_keybar_id, position, terminal_action_id) \
    SELECT layout.terminal_keybar_id, \
        (SELECT ifnull(max(position), -1) + 1 FROM terminal_keybar_action \
         WHERE terminal_keybar_id = layout.terminal_keybar_id), \
        action.terminal_action_id \
    FROM first_layout AS layout, terminal_action AS action WHERE action.display_name = 'pwf'; \
    INSERT INTO cmd_palette_menu_entry \
        (root_cmd_palette_menu_id, cmd_palette_menu_id, position, terminal_action_id) \
    SELECT layout.cmd_palette_menu_id, layout.cmd_palette_menu_id, \
        (SELECT ifnull(max(position), -1) + 1 FROM cmd_palette_menu_entry \
         WHERE cmd_palette_menu_id = layout.cmd_palette_menu_id), \
        action.terminal_action_id \
    FROM first_layout AS layout, terminal_action AS action WHERE action.display_name = 'pwf'; \
    DROP VIEW first_layout; COMMIT;";

/// The fixture's text actions, by label.
const LAUNCHER_NAMES: &str = "('gtl', 'pwf', 'git tools', 'pwf draft')";

struct Replica {
    db: SqliteAppDb,
    pool: sqlx::SqlitePool,
}

impl Replica {
    async fn connect(path: &Path) -> Self {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(path)
                    .create_if_missing(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        Self {
            db: SqliteAppDb::new(pool.clone()),
            pool,
        }
    }

    fn kinds(&self) -> CoreRecordKinds<mimux_infra::workspace::store::SqliteWorkspaceStore> {
        CoreRecordKinds::new(self.db.workspace()).unwrap()
    }

    async fn run(&self, statements: &str) {
        sqlx::raw_sql(sqlx::AssertSqlSafe(statements.to_owned()))
            .execute(&self.pool)
            .await
            .unwrap();
    }

    async fn upgrade(&self) {
        sqlx::migrate::Migrator::new(Path::new(MIGRATIONS))
            .await
            .unwrap()
            .run(&self.pool)
            .await
            .unwrap();
    }

    /// Applies every record `source` holds, page by page, as its peer would pull them.
    async fn pull_from(&self, source: &Replica) {
        let identity = get_replica_store::execute(GetReplicaStore, &source.db)
            .await
            .unwrap();
        let kinds = source.kinds();
        let mut after = ReplicaSyncRevision::default();
        while after < identity.sync_rev {
            let page = list_replica_records::execute(
                ListReplicaRecords {
                    after,
                    through: identity.sync_rev,
                },
                &source.db,
                &kinds,
            )
            .await
            .unwrap();
            after = page.through();
            apply_replica_records::execute(
                ApplyReplicaRecords {
                    peer: identity.machine.clone(),
                    incarnation: identity.incarnation,
                    page,
                    caught_up: after == identity.sync_rev,
                    now: NOW,
                },
                &self.db,
                &self.kinds(),
            )
            .await
            .unwrap();
        }
    }

    /// Every placed action and widget, named by the record holding it, its place, and its label.
    async fn places(&self) -> Vec<Place> {
        sqlx::query_as(
            "SELECT 'controls', controls.shared_id, placement.keyboard_shown, placement.position, \
                 coalesce(built_in.built_in_action, action.display_name, control.widget), \
                 placement.x, placement.y \
             FROM terminal_control_placement AS placement \
             JOIN terminal_controls AS controls USING (terminal_controls_id) \
             JOIN terminal_control AS control USING (terminal_control_id) \
             LEFT JOIN terminal_action AS action \
                 ON action.terminal_action_id = control.terminal_action_id \
             LEFT JOIN terminal_action_built_in AS built_in \
                 ON built_in.terminal_action_id = control.terminal_action_id \
             UNION ALL \
             SELECT 'keybar', keybar.shared_id, 0, slot.position, \
                 coalesce(built_in.built_in_action, action.display_name, action.shared_id), 0.0, 0.0 \
             FROM terminal_keybar_action AS slot \
             JOIN terminal_keybar AS keybar USING (terminal_keybar_id) \
             JOIN terminal_action AS action USING (terminal_action_id) \
             LEFT JOIN terminal_action_built_in AS built_in USING (terminal_action_id) \
             UNION ALL \
             SELECT 'menu', root.shared_id || '/' || menu.display_name, 0, entry.position, \
                 coalesce(built_in.built_in_action, action.display_name, action.shared_id, \
                     'submenu'), 0.0, 0.0 \
             FROM cmd_palette_menu_entry AS entry \
             JOIN cmd_palette_menu AS menu ON menu.cmd_palette_menu_id = entry.cmd_palette_menu_id \
             JOIN cmd_palette_menu AS root \
                 ON root.cmd_palette_menu_id = entry.root_cmd_palette_menu_id \
             LEFT JOIN terminal_action AS action USING (terminal_action_id) \
             LEFT JOIN terminal_action_built_in AS built_in USING (terminal_action_id) \
             ORDER BY 1, 2, 3, 4",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    /// The fixture's text actions still held.
    async fn launchers(&self) -> Vec<String> {
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT display_name FROM terminal_action \
             WHERE display_name IN {LAUNCHER_NAMES} ORDER BY 1"
        )))
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    /// Each record of `kind` with its version and whether it is a tombstone.
    async fn versions(&self, kind: &str) -> Vec<(String, i64, String, bool)> {
        sqlx::query_as(
            "SELECT key, version_hlc, version_machine, deleted FROM replica_record \
             WHERE kind = ?1 ORDER BY key",
        )
        .bind(kind)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }
}

type Place = (String, String, i64, i64, String, f64, f64);

/// A replicating box migrated to just before launchers give way, holding the fixture's actions.
async fn tower_before_upgrade(path: &Path) -> Replica {
    let replica = Replica::connect(path).await;
    let mut previous = sqlx::migrate::Migrator::new(Path::new(MIGRATIONS))
        .await
        .unwrap();
    previous.migrations = previous
        .migrations
        .iter()
        .filter(|migration| {
            migration.version <= TOOL_LAUNCHERS_PREVIOUS
                || REPLICATED_TABLES_LATER.contains(&migration.version)
        })
        .cloned()
        .collect::<Vec<_>>()
        .into();
    previous.run(&replica.pool).await.unwrap();
    replica
        .run("INSERT INTO local_machine (local_machine_id, name) VALUES (1, 'tower')")
        .await;
    open_replica_store::execute(
        OpenReplicaStore {
            fresh_incarnation: ReplicaStoreIncarnation::new(1),
        },
        &replica.db,
        &replica.kinds(),
    )
    .await
    .unwrap();
    replica.run(LAUNCHERS).await;
    replica
}

/// `places` with each launcher's label replaced by its tool's action.
fn with_tool_actions(places: Vec<Place>) -> Vec<Place> {
    places
        .into_iter()
        .map(|mut place| {
            place.4 = match place.4.as_str() {
                "gtl" => "toggle_gtl".to_owned(),
                "pwf" => "toggle_pwf".to_owned(),
                _ => place.4,
            };
            place
        })
        .collect()
}

#[tokio::test]
async fn each_launcher_place_goes_to_its_tools_action_and_the_unplaced_launchers_go() {
    let directory = tempfile::tempdir().unwrap();
    let tower = tower_before_upgrade(&directory.path().join("tower.db")).await;
    let places_before = tower.places().await;
    let arrangements_before = tower.versions("core.terminal_controls").await;
    let keybars_before = tower.versions("core.terminal_keybar").await;
    let launcher_ids: Vec<String> = sqlx::query_scalar(
        "SELECT shared_id FROM terminal_action WHERE display_name IN ('gtl', 'pwf', 'git tools') \
         ORDER BY shared_id",
    )
    .fetch_all(&tower.pool)
    .await
    .unwrap();

    tower.upgrade().await;

    // Later migrations can seed independent layouts. Compare the setups that held the launchers.
    let mut places = tower.places().await;
    places.retain(|place| {
        places_before
            .iter()
            .any(|before| before.0 == place.0 && before.1 == place.1)
    });
    assert_eq!(places, with_tool_actions(places_before));
    assert_eq!(tower.launchers().await, ["pwf draft"]);
    let mut arrangements = tower.versions("core.terminal_controls").await;
    arrangements.retain(|entry| arrangements_before.iter().any(|before| before.0 == entry.0));
    assert_eq!(
        arrangements, arrangements_before,
        "a changed arrangement keeps its version"
    );
    let mut keybars = tower.versions("core.terminal_keybar").await;
    keybars.retain(|entry| keybars_before.iter().any(|before| before.0 == entry.0));
    assert_eq!(keybars, keybars_before);
    let newest_before = arrangements_before
        .iter()
        .chain(&keybars_before)
        .map(|record| record.1)
        .max()
        .unwrap();
    let tombstones: Vec<(String, bool, bool)> = tower
        .versions("core.terminal_action")
        .await
        .into_iter()
        .filter(|record| launcher_ids.contains(&record.0))
        .map(|record| (record.0, record.3, record.1 > newest_before))
        .collect();
    assert_eq!(
        tombstones,
        launcher_ids
            .iter()
            .map(|id| (id.clone(), true, true))
            .collect::<Vec<_>>(),
        "each launcher leaves a tombstone newer than anything it held"
    );
}

/// When the tower pulls gus's records relative to upgrading itself.
#[derive(Clone, Copy)]
enum TowerPull {
    BeforeUpgrading,
    AfterUpgrading,
}

/// gus upgrades a copy of the tower, moves the gtl action and removes the pwf key, then the
/// tower upgrades and both sync, with the tower pulling first at `tower_pull`. Both boxes end
/// holding one value that keeps gus's edits.
async fn assert_boxes_converge_keeping_the_edit(tower_pull: TowerPull) {
    let directory = tempfile::tempdir().unwrap();
    let tower = tower_before_upgrade(&directory.path().join("tower.db")).await;
    let gus_path = directory.path().join("gus.db");
    tower
        .run(&format!("VACUUM INTO '{}'", gus_path.display()))
        .await;
    let gus = Replica::connect(&gus_path).await;
    gus.run("UPDATE local_machine SET name = 'gus'; UPDATE replica_store SET incarnation = 2")
        .await;
    let original = tower.places().await;
    let launcher = |kind: &str, name: &str| {
        &original
            .iter()
            .find(|place| place.0 == kind && place.4 == name)
            .unwrap()
            .1
    };
    let edited_keybar = launcher("keybar", "pwf");
    let edited_controls = launcher("controls", "gtl");
    let edited_menu = launcher("menu", "pwf");

    gus.upgrade().await;
    gus.run(&format!(
        "UPDATE terminal_control_placement SET x = 40.0 WHERE terminal_control_id = \
             (SELECT terminal_control_id FROM terminal_control \
              JOIN terminal_action_built_in USING (terminal_action_id) \
              WHERE built_in_action = 'toggle_gtl') \
           AND terminal_controls_id = \
             (SELECT terminal_controls_id FROM terminal_controls WHERE shared_id = '{edited_controls}') \
           AND keyboard_shown = 0 AND y = 388.0; \
         DELETE FROM terminal_keybar_action WHERE terminal_action_id = \
             (SELECT terminal_action_id FROM terminal_action_built_in \
              WHERE built_in_action = 'toggle_pwf') \
           AND terminal_keybar_id = \
             (SELECT terminal_keybar_id FROM terminal_keybar WHERE shared_id = '{edited_keybar}');"
    ))
    .await;
    match tower_pull {
        TowerPull::BeforeUpgrading => {
            tower.pull_from(&gus).await;
            tower.upgrade().await;
        }
        TowerPull::AfterUpgrading => {
            tower.upgrade().await;
            tower.pull_from(&gus).await;
        }
    }
    gus.pull_from(&tower).await;
    tower.pull_from(&gus).await;

    let places = gus.places().await;
    assert_eq!(tower.places().await, places, "both boxes hold one value");
    assert_eq!(tower.launchers().await, ["pwf draft"]);
    assert_eq!(gus.launchers().await, ["pwf draft"]);
    let tool_places: Vec<(&str, &str, f64)> = places
        .iter()
        .filter(|place| place.4.starts_with("toggle_") && place.0 != "menu")
        .filter(|place| place.0 != "keybar" || &place.1 == edited_keybar)
        .filter(|place| place.0 != "controls" || &place.1 == edited_controls)
        .map(|place| (place.0.as_str(), place.4.as_str(), place.5))
        .collect();
    assert_eq!(
        tool_places,
        [("controls", "toggle_gtl", 40.0)],
        "the moved gtl control stays moved and the pwf key stays removed"
    );
    let pwf_menu_entries = places
        .iter()
        .filter(|place| place.0 == "menu" && &place.1 == edited_menu && place.4 == "toggle_pwf")
        .count();
    let pwf_menu_entries_seeded = original
        .iter()
        .filter(|place| place.0 == "menu" && &place.1 == edited_menu && place.4 == "toggle_pwf")
        .count();
    assert_eq!(
        pwf_menu_entries,
        pwf_menu_entries_seeded + 1,
        "the launcher's menu entry became the pwf action once"
    );
}

#[tokio::test]
async fn a_box_upgrading_before_it_syncs_keeps_the_other_boxs_later_edit() {
    assert_boxes_converge_keeping_the_edit(TowerPull::AfterUpgrading).await;
}

#[tokio::test]
async fn a_box_syncing_before_it_upgrades_converges_without_reviving_launchers() {
    assert_boxes_converge_keeping_the_edit(TowerPull::BeforeUpgrading).await;
}
