-- The replica module takes over workspace replication, so every module replicates through one
-- layer. Its tables take the `replica_` prefix, core's record kinds take core's module name, and
-- core's triggers stamp through `replica_touch`. Parked records keep the value their module
-- encoded rather than the old stream's record, so the ones parked here are dropped and every
-- peer's cursor rewinds: each peer sends its records again in the new format, and the newer
-- version of each record stands.

DROP TRIGGER cmd_palette_menu_entry_workspace_delete;
DROP TRIGGER cmd_palette_menu_entry_workspace_insert;
DROP TRIGGER cmd_palette_menu_entry_workspace_update;
DROP TRIGGER cmd_palette_menu_workspace_delete;
DROP TRIGGER cmd_palette_menu_workspace_insert;
DROP TRIGGER cmd_palette_menu_workspace_update;
DROP TRIGGER paired_device_workspace_delete;
DROP TRIGGER paired_device_workspace_insert;
DROP TRIGGER paired_device_workspace_update;
DROP TRIGGER profile_project_workspace_delete;
DROP TRIGGER profile_project_workspace_insert;
DROP TRIGGER profile_project_workspace_update;
DROP TRIGGER profile_workspace_delete;
DROP TRIGGER profile_workspace_insert;
DROP TRIGGER profile_workspace_position;
DROP TRIGGER profile_workspace_update;
DROP TRIGGER project_terminal_tab_workspace_delete;
DROP TRIGGER project_terminal_tab_workspace_insert;
DROP TRIGGER project_terminal_tab_workspace_update;
DROP TRIGGER project_workspace_delete;
DROP TRIGGER project_workspace_insert;
DROP TRIGGER project_workspace_update;
DROP TRIGGER system_settings_workspace_update;
DROP TRIGGER terminal_action_built_in_workspace_insert;
DROP TRIGGER terminal_action_key_combination_workspace_delete;
DROP TRIGGER terminal_action_key_combination_workspace_insert;
DROP TRIGGER terminal_action_key_combination_workspace_update;
DROP TRIGGER terminal_action_text_workspace_delete;
DROP TRIGGER terminal_action_text_workspace_insert;
DROP TRIGGER terminal_action_text_workspace_update;
DROP TRIGGER terminal_action_workspace_delete;
DROP TRIGGER terminal_action_workspace_insert;
DROP TRIGGER terminal_action_workspace_update;
DROP TRIGGER terminal_control_placement_workspace_delete;
DROP TRIGGER terminal_control_placement_workspace_insert;
DROP TRIGGER terminal_control_placement_workspace_update;
DROP TRIGGER terminal_control_variant_workspace_delete;
DROP TRIGGER terminal_control_variant_workspace_insert;
DROP TRIGGER terminal_control_variant_workspace_update;
DROP TRIGGER terminal_control_workspace_insert;
DROP TRIGGER terminal_control_workspace_update;
DROP TRIGGER terminal_controls_workspace_delete;
DROP TRIGGER terminal_controls_workspace_insert;
DROP TRIGGER terminal_controls_workspace_update;
DROP TRIGGER terminal_keybar_action_workspace_delete;
DROP TRIGGER terminal_keybar_action_workspace_insert;
DROP TRIGGER terminal_keybar_action_workspace_update;
DROP TRIGGER terminal_keybar_workspace_delete;
DROP TRIGGER terminal_keybar_workspace_insert;
DROP TRIGGER terminal_keybar_workspace_update;
DROP TRIGGER terminal_layout_controls_workspace_delete;
DROP TRIGGER terminal_layout_controls_workspace_insert;
DROP TRIGGER terminal_layout_controls_workspace_update;
DROP TRIGGER terminal_layout_workspace_delete;
DROP TRIGGER terminal_layout_workspace_insert;
DROP TRIGGER terminal_layout_workspace_update;
DROP TRIGGER workspace_touch_stamp;
DROP VIEW workspace_touch;

ALTER TABLE workspace_store RENAME TO replica_store;
ALTER TABLE replica_store RENAME COLUMN workspace_store_id TO replica_store_id;
ALTER TABLE workspace_record RENAME TO replica_record;
ALTER TABLE workspace_peer RENAME TO replica_peer;
DROP TABLE workspace_parked;

UPDATE replica_record SET kind = 'core.' || kind;
UPDATE replica_peer SET sync_rev = 0;

-- Records from a peer that wait to apply, each with the value its module encoded, or none for a
-- tombstone: a reference they need has not arrived, a value they hold clashes with another
-- record here, or this build cannot read them yet.
CREATE TABLE replica_parked (
    kind            TEXT NOT NULL CHECK (length(kind) BETWEEN 1 AND 64),
    key             TEXT NOT NULL CHECK (length(key) <= 64),
    version_hlc     INTEGER NOT NULL CHECK (version_hlc >= 0),
    version_machine TEXT NOT NULL CHECK (length(version_machine) BETWEEN 1 AND 253),
    value           BLOB,
    reason          TEXT NOT NULL,
    parked_at       INTEGER NOT NULL,
    PRIMARY KEY (kind, key)
) STRICT;

-- Writing a row here stamps its record: the clock advances past both its last reading and the
-- wall clock, and the change sequence moves on. Each module's triggers write here for every
-- replicated table, naming their kinds `<module>.<kind>`.
CREATE VIEW replica_touch (kind, key, deleted) AS SELECT NULL, NULL, NULL WHERE 0;

CREATE TRIGGER replica_touch_stamp INSTEAD OF INSERT ON replica_touch
WHEN EXISTS (SELECT 1 FROM replica_store WHERE applying = 0)
    AND EXISTS (SELECT 1 FROM local_machine)
BEGIN
    UPDATE replica_store SET
        sync_rev = sync_rev + 1,
        clock_hlc = max(clock_hlc + 1, CAST(unixepoch('subsec') * 1000 AS INTEGER) << 16);
    INSERT INTO replica_record (kind, key, version_hlc, version_machine, sync_rev, deleted)
    SELECT NEW.kind, NEW.key, clock_hlc, (SELECT name FROM local_machine), sync_rev, NEW.deleted
    FROM replica_store WHERE true
    ON CONFLICT (kind, key) DO UPDATE SET
        version_hlc = excluded.version_hlc,
        version_machine = excluded.version_machine,
        sync_rev = excluded.sync_rev,
        deleted = excluded.deleted;
END;

CREATE TRIGGER cmd_palette_menu_entry_replica_delete AFTER DELETE ON cmd_palette_menu_entry
BEGIN
    INSERT INTO replica_touch SELECT 'core.cmd_palette_menu', shared_id, 0 FROM cmd_palette_menu
    WHERE cmd_palette_menu_id = OLD.root_cmd_palette_menu_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER cmd_palette_menu_entry_replica_insert AFTER INSERT ON cmd_palette_menu_entry
BEGIN
    INSERT INTO replica_touch SELECT 'core.cmd_palette_menu', shared_id, 0 FROM cmd_palette_menu
    WHERE cmd_palette_menu_id = NEW.root_cmd_palette_menu_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER cmd_palette_menu_entry_replica_update AFTER UPDATE ON cmd_palette_menu_entry
BEGIN
    INSERT INTO replica_touch SELECT 'core.cmd_palette_menu', shared_id, 0 FROM cmd_palette_menu
    WHERE cmd_palette_menu_id IN (OLD.root_cmd_palette_menu_id, NEW.root_cmd_palette_menu_id)
      AND shared_id IS NOT NULL;
END;

CREATE TRIGGER cmd_palette_menu_replica_delete AFTER DELETE ON cmd_palette_menu
BEGIN
    INSERT INTO replica_touch SELECT 'core.cmd_palette_menu', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL;
    INSERT INTO replica_touch SELECT 'core.cmd_palette_menu', shared_id, 0 FROM cmd_palette_menu
    WHERE cmd_palette_menu_id = OLD.root_cmd_palette_menu_id
      AND OLD.shared_id IS NULL AND shared_id IS NOT NULL;
END;

CREATE TRIGGER cmd_palette_menu_replica_insert AFTER INSERT ON cmd_palette_menu
BEGIN
    INSERT INTO replica_touch SELECT 'core.cmd_palette_menu', shared_id, 0 FROM cmd_palette_menu
    WHERE cmd_palette_menu_id = NEW.root_cmd_palette_menu_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER cmd_palette_menu_replica_update AFTER UPDATE ON cmd_palette_menu
BEGIN
    INSERT INTO replica_touch SELECT 'core.cmd_palette_menu', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO replica_touch SELECT 'core.cmd_palette_menu', shared_id, 0 FROM cmd_palette_menu
    WHERE cmd_palette_menu_id = NEW.root_cmd_palette_menu_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER paired_device_replica_delete AFTER DELETE ON paired_device
BEGIN
    INSERT INTO replica_touch VALUES ('core.paired_device', OLD.device_id, 1);
END;

CREATE TRIGGER paired_device_replica_insert AFTER INSERT ON paired_device
BEGIN
    INSERT INTO replica_touch VALUES ('core.paired_device', NEW.device_id, 0);
END;

CREATE TRIGGER paired_device_replica_update AFTER UPDATE ON paired_device
BEGIN
    INSERT INTO replica_touch SELECT 'core.paired_device', OLD.device_id, 1
    WHERE OLD.device_id IS NOT NEW.device_id;
    INSERT INTO replica_touch VALUES ('core.paired_device', NEW.device_id, 0);
END;

CREATE TRIGGER profile_project_replica_delete AFTER DELETE ON profile_project
BEGIN
    INSERT INTO replica_touch SELECT 'core.profile_projects', shared_id, 0 FROM profile
    WHERE profile_id = OLD.profile_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER profile_project_replica_insert AFTER INSERT ON profile_project
BEGIN
    INSERT INTO replica_touch SELECT 'core.profile_projects', shared_id, 0 FROM profile
    WHERE profile_id = NEW.profile_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER profile_project_replica_update AFTER UPDATE ON profile_project
BEGIN
    INSERT INTO replica_touch SELECT 'core.profile_projects', shared_id, 0 FROM profile
    WHERE profile_id IN (OLD.profile_id, NEW.profile_id) AND shared_id IS NOT NULL;
END;

CREATE TRIGGER profile_replica_delete AFTER DELETE ON profile
WHEN OLD.shared_id IS NOT NULL
BEGIN
    INSERT INTO replica_touch VALUES ('core.profile', OLD.shared_id, 1);
    INSERT INTO replica_touch VALUES ('core.profile_projects', OLD.shared_id, 1);
    INSERT INTO replica_touch VALUES ('core.profile_order', '', 0);
END;

CREATE TRIGGER profile_replica_insert AFTER INSERT ON profile
WHEN NEW.shared_id IS NOT NULL
BEGIN
    INSERT INTO replica_touch VALUES ('core.profile', NEW.shared_id, 0);
    INSERT INTO replica_touch VALUES ('core.profile_projects', NEW.shared_id, 0);
    INSERT INTO replica_touch VALUES ('core.profile_order', '', 0);
END;

CREATE TRIGGER profile_replica_position AFTER UPDATE OF position ON profile
BEGIN
    INSERT INTO replica_touch VALUES ('core.profile_order', '', 0);
END;

CREATE TRIGGER profile_replica_update
AFTER UPDATE OF name, file_filter, appearance_icon, appearance_color, terminal_layout_id, shared_id
ON profile
BEGIN
    INSERT INTO replica_touch SELECT 'core.profile', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO replica_touch SELECT 'core.profile_projects', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO replica_touch SELECT 'core.profile', NEW.shared_id, 0
    WHERE NEW.shared_id IS NOT NULL;
    INSERT INTO replica_touch SELECT 'core.profile_projects', NEW.shared_id, 0
    WHERE NEW.shared_id IS NOT NULL AND NEW.shared_id IS NOT OLD.shared_id;
    INSERT INTO replica_touch SELECT 'core.profile_order', '', 0
    WHERE NEW.shared_id IS NOT OLD.shared_id;
END;

CREATE TRIGGER project_terminal_tab_replica_delete AFTER DELETE ON project_terminal_tab
BEGIN
    INSERT INTO replica_touch SELECT 'core.project_tabs', project_id, 0 FROM project
    WHERE project_id = OLD.project_id;
END;

CREATE TRIGGER project_terminal_tab_replica_insert AFTER INSERT ON project_terminal_tab
BEGIN
    INSERT INTO replica_touch SELECT 'core.project_tabs', project_id, 0 FROM project
    WHERE project_id = NEW.project_id;
END;

CREATE TRIGGER project_terminal_tab_replica_update AFTER UPDATE ON project_terminal_tab
BEGIN
    INSERT INTO replica_touch SELECT 'core.project_tabs', project_id, 0 FROM project
    WHERE project_id IN (OLD.project_id, NEW.project_id);
END;

CREATE TRIGGER project_replica_delete AFTER DELETE ON project
BEGIN
    INSERT INTO replica_touch VALUES ('core.project', OLD.project_id, 1);
    INSERT INTO replica_touch VALUES ('core.project_tabs', OLD.project_id, 1);
END;

CREATE TRIGGER project_replica_insert AFTER INSERT ON project
BEGIN
    INSERT INTO replica_touch VALUES ('core.project', NEW.project_id, 0);
    INSERT INTO replica_touch VALUES ('core.project_tabs', NEW.project_id, 0);
END;

CREATE TRIGGER project_replica_update AFTER UPDATE ON project
BEGIN
    INSERT INTO replica_touch VALUES ('core.project', NEW.project_id, 0);
END;

CREATE TRIGGER system_settings_replica_update
AFTER UPDATE OF file_icon_theme, terminal_tab_title_mode, default_terminal_layout_id
ON system_settings
BEGIN
    INSERT INTO replica_touch VALUES ('core.system_settings', '', 0);
END;

CREATE TRIGGER terminal_action_built_in_replica_insert AFTER INSERT ON terminal_action_built_in
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_built_in_action', NEW.built_in_action, 0);
END;

CREATE TRIGGER terminal_action_key_combination_replica_delete
AFTER DELETE ON terminal_action_key_combination
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = OLD.terminal_action_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_action_key_combination_replica_insert
AFTER INSERT ON terminal_action_key_combination
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = NEW.terminal_action_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_action_key_combination_replica_update
AFTER UPDATE ON terminal_action_key_combination
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = NEW.terminal_action_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_action_text_replica_delete AFTER DELETE ON terminal_action_text
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = OLD.terminal_action_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_action_text_replica_insert AFTER INSERT ON terminal_action_text
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = NEW.terminal_action_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_action_text_replica_update AFTER UPDATE ON terminal_action_text
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = NEW.terminal_action_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_action_replica_delete AFTER DELETE ON terminal_action
WHEN OLD.shared_id IS NOT NULL
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_action', OLD.shared_id, 1);
END;

CREATE TRIGGER terminal_action_replica_insert AFTER INSERT ON terminal_action
WHEN NEW.shared_id IS NOT NULL
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_action', NEW.shared_id, 0);
END;

CREATE TRIGGER terminal_action_replica_update AFTER UPDATE ON terminal_action
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_action', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO replica_touch SELECT 'core.terminal_action', NEW.shared_id, 0
    WHERE NEW.shared_id IS NOT NULL;
    INSERT INTO replica_touch SELECT 'core.terminal_built_in_action', built_in_action, 0
    FROM terminal_action_built_in WHERE terminal_action_id = NEW.terminal_action_id;
END;

CREATE TRIGGER terminal_control_placement_replica_delete
AFTER DELETE ON terminal_control_placement
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_controls', shared_id, 0 FROM terminal_controls
    WHERE terminal_controls_id = OLD.terminal_controls_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_control_placement_replica_insert
AFTER INSERT ON terminal_control_placement
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_controls', shared_id, 0 FROM terminal_controls
    WHERE terminal_controls_id = NEW.terminal_controls_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_control_placement_replica_update
AFTER UPDATE ON terminal_control_placement
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_controls', shared_id, 0 FROM terminal_controls
    WHERE terminal_controls_id IN (OLD.terminal_controls_id, NEW.terminal_controls_id)
      AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_control_variant_replica_delete AFTER DELETE ON terminal_control_variant
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_controls', shared_id, 0 FROM terminal_controls
    WHERE terminal_controls_id = OLD.terminal_controls_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_control_variant_replica_insert AFTER INSERT ON terminal_control_variant
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_controls', shared_id, 0 FROM terminal_controls
    WHERE terminal_controls_id = NEW.terminal_controls_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_control_variant_replica_update AFTER UPDATE ON terminal_control_variant
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_controls', shared_id, 0 FROM terminal_controls
    WHERE terminal_controls_id IN (OLD.terminal_controls_id, NEW.terminal_controls_id)
      AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_control_replica_insert AFTER INSERT ON terminal_control
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_widget_control', NEW.widget, 0
    WHERE NEW.widget IS NOT NULL;
    INSERT INTO replica_touch SELECT 'core.terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = NEW.terminal_action_id AND shared_id IS NOT NULL;
    INSERT INTO replica_touch SELECT 'core.terminal_built_in_action', built_in_action, 0
    FROM terminal_action_built_in WHERE terminal_action_id = NEW.terminal_action_id;
END;

CREATE TRIGGER terminal_control_replica_update AFTER UPDATE OF opacity_behavior ON terminal_control
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_widget_control', NEW.widget, 0
    WHERE NEW.widget IS NOT NULL;
    INSERT INTO replica_touch SELECT 'core.terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = NEW.terminal_action_id AND shared_id IS NOT NULL;
    INSERT INTO replica_touch SELECT 'core.terminal_built_in_action', built_in_action, 0
    FROM terminal_action_built_in WHERE terminal_action_id = NEW.terminal_action_id;
END;

CREATE TRIGGER terminal_controls_replica_delete AFTER DELETE ON terminal_controls
WHEN OLD.shared_id IS NOT NULL
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_controls', OLD.shared_id, 1);
END;

CREATE TRIGGER terminal_controls_replica_insert AFTER INSERT ON terminal_controls
WHEN NEW.shared_id IS NOT NULL
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_controls', NEW.shared_id, 0);
END;

CREATE TRIGGER terminal_controls_replica_update AFTER UPDATE OF title, shared_id
ON terminal_controls
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_controls', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO replica_touch SELECT 'core.terminal_controls', NEW.shared_id, 0
    WHERE NEW.shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_keybar_action_replica_delete AFTER DELETE ON terminal_keybar_action
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_keybar', shared_id, 0 FROM terminal_keybar
    WHERE terminal_keybar_id = OLD.terminal_keybar_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_keybar_action_replica_insert AFTER INSERT ON terminal_keybar_action
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_keybar', shared_id, 0 FROM terminal_keybar
    WHERE terminal_keybar_id = NEW.terminal_keybar_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_keybar_action_replica_update AFTER UPDATE ON terminal_keybar_action
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_keybar', shared_id, 0 FROM terminal_keybar
    WHERE terminal_keybar_id IN (OLD.terminal_keybar_id, NEW.terminal_keybar_id)
      AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_keybar_replica_delete AFTER DELETE ON terminal_keybar
WHEN OLD.shared_id IS NOT NULL
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_keybar', OLD.shared_id, 1);
END;

CREATE TRIGGER terminal_keybar_replica_insert AFTER INSERT ON terminal_keybar
WHEN NEW.shared_id IS NOT NULL
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_keybar', NEW.shared_id, 0);
END;

CREATE TRIGGER terminal_keybar_replica_update AFTER UPDATE ON terminal_keybar
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_keybar', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO replica_touch SELECT 'core.terminal_keybar', NEW.shared_id, 0
    WHERE NEW.shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_layout_controls_replica_delete AFTER DELETE ON terminal_layout_controls
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_layout', shared_id, 0 FROM terminal_layout
    WHERE terminal_layout_id = OLD.terminal_layout_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_layout_controls_replica_insert AFTER INSERT ON terminal_layout_controls
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_layout', shared_id, 0 FROM terminal_layout
    WHERE terminal_layout_id = NEW.terminal_layout_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_layout_controls_replica_update AFTER UPDATE ON terminal_layout_controls
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_layout', shared_id, 0 FROM terminal_layout
    WHERE terminal_layout_id IN (OLD.terminal_layout_id, NEW.terminal_layout_id)
      AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_layout_replica_delete AFTER DELETE ON terminal_layout
WHEN OLD.shared_id IS NOT NULL
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_layout', OLD.shared_id, 1);
END;

CREATE TRIGGER terminal_layout_replica_insert AFTER INSERT ON terminal_layout
WHEN NEW.shared_id IS NOT NULL
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_layout', NEW.shared_id, 0);
END;

CREATE TRIGGER terminal_layout_replica_update AFTER UPDATE ON terminal_layout
BEGIN
    INSERT INTO replica_touch SELECT 'core.terminal_layout', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO replica_touch SELECT 'core.terminal_layout', NEW.shared_id, 0
    WHERE NEW.shared_id IS NOT NULL;
END;
