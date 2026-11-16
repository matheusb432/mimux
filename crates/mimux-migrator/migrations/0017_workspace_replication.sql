-- Replicate the workspace between boxes. Each replicated aggregate is a record that every box
-- names alike: projects, built-in actions, widgets, and devices by their natural keys, and the
-- other roots by a minted `shared_id`, since each database numbers its rows on its own. Triggers
-- stamp the record of every write, whichever process makes it, with a hybrid logical clock
-- reading and the local sequence peers' cursors follow.

ALTER TABLE profile ADD COLUMN shared_id TEXT
    CHECK (shared_id IS NULL OR (length(shared_id) = 32 AND shared_id NOT GLOB '*[^0-9a-f]*'));
ALTER TABLE terminal_layout ADD COLUMN shared_id TEXT
    CHECK (shared_id IS NULL OR (length(shared_id) = 32 AND shared_id NOT GLOB '*[^0-9a-f]*'));
ALTER TABLE terminal_keybar ADD COLUMN shared_id TEXT
    CHECK (shared_id IS NULL OR (length(shared_id) = 32 AND shared_id NOT GLOB '*[^0-9a-f]*'));
ALTER TABLE terminal_action ADD COLUMN shared_id TEXT
    CHECK (shared_id IS NULL OR (length(shared_id) = 32 AND shared_id NOT GLOB '*[^0-9a-f]*'));
ALTER TABLE terminal_controls ADD COLUMN shared_id TEXT
    CHECK (shared_id IS NULL OR (length(shared_id) = 32 AND shared_id NOT GLOB '*[^0-9a-f]*'));
ALTER TABLE cmd_palette_menu ADD COLUMN shared_id TEXT
    CHECK (shared_id IS NULL OR (length(shared_id) = 32 AND shared_id NOT GLOB '*[^0-9a-f]*'));

UPDATE profile SET shared_id = lower(hex(randomblob(16)));
UPDATE terminal_layout SET shared_id = lower(hex(randomblob(16)));
UPDATE terminal_keybar SET shared_id = lower(hex(randomblob(16)));
UPDATE terminal_action SET shared_id = lower(hex(randomblob(16)))
WHERE terminal_action_kind <> 'built_in';
UPDATE terminal_controls SET shared_id = lower(hex(randomblob(16)));
UPDATE cmd_palette_menu SET shared_id = lower(hex(randomblob(16)))
WHERE root_cmd_palette_menu_id = cmd_palette_menu_id;

CREATE UNIQUE INDEX profile_shared_id ON profile (shared_id);
CREATE UNIQUE INDEX terminal_layout_shared_id ON terminal_layout (shared_id);
CREATE UNIQUE INDEX terminal_keybar_shared_id ON terminal_keybar (shared_id);
CREATE UNIQUE INDEX terminal_action_shared_id ON terminal_action (shared_id);
CREATE UNIQUE INDEX terminal_controls_shared_id ON terminal_controls (shared_id);
CREATE UNIQUE INDEX cmd_palette_menu_shared_id ON cmd_palette_menu (shared_id);

-- A row inserted without a shared ID takes a fresh one, so every writer mints alike.
CREATE TRIGGER profile_shared_id_mint AFTER INSERT ON profile
WHEN NEW.shared_id IS NULL
BEGIN
    UPDATE profile SET shared_id = lower(hex(randomblob(16))) WHERE profile_id = NEW.profile_id;
END;

CREATE TRIGGER terminal_layout_shared_id_mint AFTER INSERT ON terminal_layout
WHEN NEW.shared_id IS NULL
BEGIN
    UPDATE terminal_layout SET shared_id = lower(hex(randomblob(16)))
    WHERE terminal_layout_id = NEW.terminal_layout_id;
END;

CREATE TRIGGER terminal_keybar_shared_id_mint AFTER INSERT ON terminal_keybar
WHEN NEW.shared_id IS NULL
BEGIN
    UPDATE terminal_keybar SET shared_id = lower(hex(randomblob(16)))
    WHERE terminal_keybar_id = NEW.terminal_keybar_id;
END;

CREATE TRIGGER terminal_action_shared_id_mint AFTER INSERT ON terminal_action
WHEN NEW.shared_id IS NULL AND NEW.terminal_action_kind <> 'built_in'
BEGIN
    UPDATE terminal_action SET shared_id = lower(hex(randomblob(16)))
    WHERE terminal_action_id = NEW.terminal_action_id;
END;

CREATE TRIGGER terminal_controls_shared_id_mint AFTER INSERT ON terminal_controls
WHEN NEW.shared_id IS NULL
BEGIN
    UPDATE terminal_controls SET shared_id = lower(hex(randomblob(16)))
    WHERE terminal_controls_id = NEW.terminal_controls_id;
END;

CREATE TRIGGER cmd_palette_menu_shared_id_mint AFTER INSERT ON cmd_palette_menu
WHEN NEW.shared_id IS NULL AND NEW.root_cmd_palette_menu_id = NEW.cmd_palette_menu_id
BEGIN
    UPDATE cmd_palette_menu SET shared_id = lower(hex(randomblob(16)))
    WHERE cmd_palette_menu_id = NEW.cmd_palette_menu_id;
END;

-- The box's replication state: one life of its store, its clock, and its change sequence. The
-- triggers stay inert until the server opens the store, which also marks a store an import
-- replaced for restamping, and while a page from a peer applies, which versions its records as
-- the peer did; `applying` is set only within that page's transaction.
CREATE TABLE workspace_store (
    workspace_store_id INTEGER PRIMARY KEY NOT NULL CHECK (workspace_store_id = 1),
    incarnation        INTEGER NOT NULL,
    sync_rev           INTEGER NOT NULL CHECK (sync_rev >= 0),
    clock_hlc          INTEGER NOT NULL CHECK (clock_hlc >= 0),
    restamp            INTEGER NOT NULL DEFAULT 0 CHECK (restamp IN (0, 1)),
    applying           INTEGER NOT NULL DEFAULT 0 CHECK (applying IN (0, 1))
) STRICT;

-- Each record's latest version, and its place in the change sequence; `deleted` marks a
-- tombstone, kept so a deletion reaches a peer that was away.
CREATE TABLE workspace_record (
    kind            TEXT NOT NULL CHECK (length(kind) BETWEEN 1 AND 64),
    key             TEXT NOT NULL CHECK (length(key) <= 64),
    version_hlc     INTEGER NOT NULL CHECK (version_hlc >= 0),
    version_machine TEXT NOT NULL CHECK (length(version_machine) BETWEEN 1 AND 253),
    sync_rev        INTEGER NOT NULL UNIQUE CHECK (sync_rev > 0),
    deleted         INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    PRIMARY KEY (kind, key)
) STRICT;

-- The peers this box replicates with, which a join adds and a leave removes, and how far it
-- pulled each one.
CREATE TABLE workspace_peer (
    peer_machine TEXT PRIMARY KEY NOT NULL CHECK (length(peer_machine) BETWEEN 1 AND 253),
    incarnation  INTEGER,
    sync_rev     INTEGER NOT NULL CHECK (sync_rev >= 0),
    joined_at    INTEGER NOT NULL,
    synced_at    INTEGER
) STRICT;

-- Records from a peer that wait to apply: a reference they need has not arrived, or a value
-- they hold clashes with another record here.
CREATE TABLE workspace_parked (
    kind            TEXT NOT NULL CHECK (length(kind) BETWEEN 1 AND 64),
    key             TEXT NOT NULL CHECK (length(key) <= 64),
    version_hlc     INTEGER NOT NULL CHECK (version_hlc >= 0),
    version_machine TEXT NOT NULL CHECK (length(version_machine) BETWEEN 1 AND 253),
    record          BLOB NOT NULL,
    reason          TEXT NOT NULL,
    parked_at       INTEGER NOT NULL,
    PRIMARY KEY (kind, key)
) STRICT;

-- Writing a row here stamps its record: the clock advances past both its last reading and the
-- wall clock, and the change sequence moves on.
CREATE VIEW workspace_touch (kind, key, deleted) AS SELECT NULL, NULL, NULL WHERE 0;

CREATE TRIGGER workspace_touch_stamp INSTEAD OF INSERT ON workspace_touch
WHEN EXISTS (SELECT 1 FROM workspace_store WHERE applying = 0)
    AND EXISTS (SELECT 1 FROM local_machine)
BEGIN
    UPDATE workspace_store SET
        sync_rev = sync_rev + 1,
        clock_hlc = max(clock_hlc + 1, CAST(unixepoch('subsec') * 1000 AS INTEGER) << 16);
    INSERT INTO workspace_record (kind, key, version_hlc, version_machine, sync_rev, deleted)
    SELECT NEW.kind, NEW.key, clock_hlc, (SELECT name FROM local_machine), sync_rev, NEW.deleted
    FROM workspace_store WHERE true
    ON CONFLICT (kind, key) DO UPDATE SET
        version_hlc = excluded.version_hlc,
        version_machine = excluded.version_machine,
        sync_rev = excluded.sync_rev,
        deleted = excluded.deleted;
END;

-- Profiles: the profile, its place in the profile order, and its projects.
CREATE TRIGGER profile_workspace_insert AFTER INSERT ON profile
WHEN NEW.shared_id IS NOT NULL
BEGIN
    INSERT INTO workspace_touch VALUES ('profile', NEW.shared_id, 0);
    INSERT INTO workspace_touch VALUES ('profile_projects', NEW.shared_id, 0);
    INSERT INTO workspace_touch VALUES ('profile_order', '', 0);
END;

CREATE TRIGGER profile_workspace_update
AFTER UPDATE OF name, file_filter, appearance_icon, appearance_color, terminal_layout_id, shared_id
ON profile
BEGIN
    INSERT INTO workspace_touch SELECT 'profile', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO workspace_touch SELECT 'profile_projects', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO workspace_touch SELECT 'profile', NEW.shared_id, 0
    WHERE NEW.shared_id IS NOT NULL;
    INSERT INTO workspace_touch SELECT 'profile_projects', NEW.shared_id, 0
    WHERE NEW.shared_id IS NOT NULL AND NEW.shared_id IS NOT OLD.shared_id;
    INSERT INTO workspace_touch SELECT 'profile_order', '', 0
    WHERE NEW.shared_id IS NOT OLD.shared_id;
END;

CREATE TRIGGER profile_workspace_position AFTER UPDATE OF position ON profile
BEGIN
    INSERT INTO workspace_touch VALUES ('profile_order', '', 0);
END;

CREATE TRIGGER profile_workspace_delete AFTER DELETE ON profile
WHEN OLD.shared_id IS NOT NULL
BEGIN
    INSERT INTO workspace_touch VALUES ('profile', OLD.shared_id, 1);
    INSERT INTO workspace_touch VALUES ('profile_projects', OLD.shared_id, 1);
    INSERT INTO workspace_touch VALUES ('profile_order', '', 0);
END;

CREATE TRIGGER profile_project_workspace_insert AFTER INSERT ON profile_project
BEGIN
    INSERT INTO workspace_touch SELECT 'profile_projects', shared_id, 0 FROM profile
    WHERE profile_id = NEW.profile_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER profile_project_workspace_update AFTER UPDATE ON profile_project
BEGIN
    INSERT INTO workspace_touch SELECT 'profile_projects', shared_id, 0 FROM profile
    WHERE profile_id IN (OLD.profile_id, NEW.profile_id) AND shared_id IS NOT NULL;
END;

CREATE TRIGGER profile_project_workspace_delete AFTER DELETE ON profile_project
BEGIN
    INSERT INTO workspace_touch SELECT 'profile_projects', shared_id, 0 FROM profile
    WHERE profile_id = OLD.profile_id AND shared_id IS NOT NULL;
END;

-- Projects and their saved tabs.
CREATE TRIGGER project_workspace_insert AFTER INSERT ON project
BEGIN
    INSERT INTO workspace_touch VALUES ('project', NEW.project_id, 0);
    INSERT INTO workspace_touch VALUES ('project_tabs', NEW.project_id, 0);
END;

CREATE TRIGGER project_workspace_update AFTER UPDATE ON project
BEGIN
    INSERT INTO workspace_touch VALUES ('project', NEW.project_id, 0);
END;

CREATE TRIGGER project_workspace_delete AFTER DELETE ON project
BEGIN
    INSERT INTO workspace_touch VALUES ('project', OLD.project_id, 1);
    INSERT INTO workspace_touch VALUES ('project_tabs', OLD.project_id, 1);
END;

CREATE TRIGGER project_terminal_tab_workspace_insert AFTER INSERT ON project_terminal_tab
BEGIN
    INSERT INTO workspace_touch SELECT 'project_tabs', project_id, 0 FROM project
    WHERE project_id = NEW.project_id;
END;

CREATE TRIGGER project_terminal_tab_workspace_update AFTER UPDATE ON project_terminal_tab
BEGIN
    INSERT INTO workspace_touch SELECT 'project_tabs', project_id, 0 FROM project
    WHERE project_id IN (OLD.project_id, NEW.project_id);
END;

CREATE TRIGGER project_terminal_tab_workspace_delete AFTER DELETE ON project_terminal_tab
BEGIN
    INSERT INTO workspace_touch SELECT 'project_tabs', project_id, 0 FROM project
    WHERE project_id = OLD.project_id;
END;

-- Terminal actions: custom actions by shared ID, built-in actions by name, each with its
-- control's opacity.
CREATE TRIGGER terminal_action_workspace_insert AFTER INSERT ON terminal_action
WHEN NEW.shared_id IS NOT NULL
BEGIN
    INSERT INTO workspace_touch VALUES ('terminal_action', NEW.shared_id, 0);
END;

CREATE TRIGGER terminal_action_workspace_update AFTER UPDATE ON terminal_action
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_action', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO workspace_touch SELECT 'terminal_action', NEW.shared_id, 0
    WHERE NEW.shared_id IS NOT NULL;
    INSERT INTO workspace_touch SELECT 'terminal_built_in_action', built_in_action, 0
    FROM terminal_action_built_in WHERE terminal_action_id = NEW.terminal_action_id;
END;

CREATE TRIGGER terminal_action_workspace_delete AFTER DELETE ON terminal_action
WHEN OLD.shared_id IS NOT NULL
BEGIN
    INSERT INTO workspace_touch VALUES ('terminal_action', OLD.shared_id, 1);
END;

CREATE TRIGGER terminal_action_built_in_workspace_insert AFTER INSERT ON terminal_action_built_in
BEGIN
    INSERT INTO workspace_touch VALUES ('terminal_built_in_action', NEW.built_in_action, 0);
END;

CREATE TRIGGER terminal_action_text_workspace_insert AFTER INSERT ON terminal_action_text
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = NEW.terminal_action_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_action_text_workspace_update AFTER UPDATE ON terminal_action_text
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = NEW.terminal_action_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_action_text_workspace_delete AFTER DELETE ON terminal_action_text
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = OLD.terminal_action_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_action_key_combination_workspace_insert
AFTER INSERT ON terminal_action_key_combination
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = NEW.terminal_action_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_action_key_combination_workspace_update
AFTER UPDATE ON terminal_action_key_combination
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = NEW.terminal_action_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_action_key_combination_workspace_delete
AFTER DELETE ON terminal_action_key_combination
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = OLD.terminal_action_id AND shared_id IS NOT NULL;
END;

-- Controls: a widget's opacity is its own record; an action control's belongs to its action.
CREATE TRIGGER terminal_control_workspace_insert AFTER INSERT ON terminal_control
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_widget_control', NEW.widget, 0
    WHERE NEW.widget IS NOT NULL;
    INSERT INTO workspace_touch SELECT 'terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = NEW.terminal_action_id AND shared_id IS NOT NULL;
    INSERT INTO workspace_touch SELECT 'terminal_built_in_action', built_in_action, 0
    FROM terminal_action_built_in WHERE terminal_action_id = NEW.terminal_action_id;
END;

CREATE TRIGGER terminal_control_workspace_update AFTER UPDATE OF opacity_behavior ON terminal_control
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_widget_control', NEW.widget, 0
    WHERE NEW.widget IS NOT NULL;
    INSERT INTO workspace_touch SELECT 'terminal_action', shared_id, 0 FROM terminal_action
    WHERE terminal_action_id = NEW.terminal_action_id AND shared_id IS NOT NULL;
    INSERT INTO workspace_touch SELECT 'terminal_built_in_action', built_in_action, 0
    FROM terminal_action_built_in WHERE terminal_action_id = NEW.terminal_action_id;
END;

-- Keybars and their actions.
CREATE TRIGGER terminal_keybar_workspace_insert AFTER INSERT ON terminal_keybar
WHEN NEW.shared_id IS NOT NULL
BEGIN
    INSERT INTO workspace_touch VALUES ('terminal_keybar', NEW.shared_id, 0);
END;

CREATE TRIGGER terminal_keybar_workspace_update AFTER UPDATE ON terminal_keybar
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_keybar', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO workspace_touch SELECT 'terminal_keybar', NEW.shared_id, 0
    WHERE NEW.shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_keybar_workspace_delete AFTER DELETE ON terminal_keybar
WHEN OLD.shared_id IS NOT NULL
BEGIN
    INSERT INTO workspace_touch VALUES ('terminal_keybar', OLD.shared_id, 1);
END;

CREATE TRIGGER terminal_keybar_action_workspace_insert AFTER INSERT ON terminal_keybar_action
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_keybar', shared_id, 0 FROM terminal_keybar
    WHERE terminal_keybar_id = NEW.terminal_keybar_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_keybar_action_workspace_update AFTER UPDATE ON terminal_keybar_action
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_keybar', shared_id, 0 FROM terminal_keybar
    WHERE terminal_keybar_id IN (OLD.terminal_keybar_id, NEW.terminal_keybar_id)
      AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_keybar_action_workspace_delete AFTER DELETE ON terminal_keybar_action
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_keybar', shared_id, 0 FROM terminal_keybar
    WHERE terminal_keybar_id = OLD.terminal_keybar_id AND shared_id IS NOT NULL;
END;

-- Command menu graphs, by their root.
CREATE TRIGGER cmd_palette_menu_workspace_insert AFTER INSERT ON cmd_palette_menu
BEGIN
    INSERT INTO workspace_touch SELECT 'cmd_palette_menu', shared_id, 0 FROM cmd_palette_menu
    WHERE cmd_palette_menu_id = NEW.root_cmd_palette_menu_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER cmd_palette_menu_workspace_update AFTER UPDATE ON cmd_palette_menu
BEGIN
    INSERT INTO workspace_touch SELECT 'cmd_palette_menu', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO workspace_touch SELECT 'cmd_palette_menu', shared_id, 0 FROM cmd_palette_menu
    WHERE cmd_palette_menu_id = NEW.root_cmd_palette_menu_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER cmd_palette_menu_workspace_delete AFTER DELETE ON cmd_palette_menu
BEGIN
    INSERT INTO workspace_touch SELECT 'cmd_palette_menu', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL;
    INSERT INTO workspace_touch SELECT 'cmd_palette_menu', shared_id, 0 FROM cmd_palette_menu
    WHERE cmd_palette_menu_id = OLD.root_cmd_palette_menu_id
      AND OLD.shared_id IS NULL AND shared_id IS NOT NULL;
END;

CREATE TRIGGER cmd_palette_menu_entry_workspace_insert AFTER INSERT ON cmd_palette_menu_entry
BEGIN
    INSERT INTO workspace_touch SELECT 'cmd_palette_menu', shared_id, 0 FROM cmd_palette_menu
    WHERE cmd_palette_menu_id = NEW.root_cmd_palette_menu_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER cmd_palette_menu_entry_workspace_update AFTER UPDATE ON cmd_palette_menu_entry
BEGIN
    INSERT INTO workspace_touch SELECT 'cmd_palette_menu', shared_id, 0 FROM cmd_palette_menu
    WHERE cmd_palette_menu_id IN (OLD.root_cmd_palette_menu_id, NEW.root_cmd_palette_menu_id)
      AND shared_id IS NOT NULL;
END;

CREATE TRIGGER cmd_palette_menu_entry_workspace_delete AFTER DELETE ON cmd_palette_menu_entry
BEGIN
    INSERT INTO workspace_touch SELECT 'cmd_palette_menu', shared_id, 0 FROM cmd_palette_menu
    WHERE cmd_palette_menu_id = OLD.root_cmd_palette_menu_id AND shared_id IS NOT NULL;
END;

-- Control arrangements with their variants and placements.
CREATE TRIGGER terminal_controls_workspace_insert AFTER INSERT ON terminal_controls
WHEN NEW.shared_id IS NOT NULL
BEGIN
    INSERT INTO workspace_touch VALUES ('terminal_controls', NEW.shared_id, 0);
END;

CREATE TRIGGER terminal_controls_workspace_update AFTER UPDATE OF title, shared_id
ON terminal_controls
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_controls', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO workspace_touch SELECT 'terminal_controls', NEW.shared_id, 0
    WHERE NEW.shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_controls_workspace_delete AFTER DELETE ON terminal_controls
WHEN OLD.shared_id IS NOT NULL
BEGIN
    INSERT INTO workspace_touch VALUES ('terminal_controls', OLD.shared_id, 1);
END;

CREATE TRIGGER terminal_control_variant_workspace_insert AFTER INSERT ON terminal_control_variant
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_controls', shared_id, 0 FROM terminal_controls
    WHERE terminal_controls_id = NEW.terminal_controls_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_control_variant_workspace_update AFTER UPDATE ON terminal_control_variant
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_controls', shared_id, 0 FROM terminal_controls
    WHERE terminal_controls_id IN (OLD.terminal_controls_id, NEW.terminal_controls_id)
      AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_control_variant_workspace_delete AFTER DELETE ON terminal_control_variant
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_controls', shared_id, 0 FROM terminal_controls
    WHERE terminal_controls_id = OLD.terminal_controls_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_control_placement_workspace_insert
AFTER INSERT ON terminal_control_placement
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_controls', shared_id, 0 FROM terminal_controls
    WHERE terminal_controls_id = NEW.terminal_controls_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_control_placement_workspace_update
AFTER UPDATE ON terminal_control_placement
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_controls', shared_id, 0 FROM terminal_controls
    WHERE terminal_controls_id IN (OLD.terminal_controls_id, NEW.terminal_controls_id)
      AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_control_placement_workspace_delete
AFTER DELETE ON terminal_control_placement
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_controls', shared_id, 0 FROM terminal_controls
    WHERE terminal_controls_id = OLD.terminal_controls_id AND shared_id IS NOT NULL;
END;

-- Layouts and the controls they show.
CREATE TRIGGER terminal_layout_workspace_insert AFTER INSERT ON terminal_layout
WHEN NEW.shared_id IS NOT NULL
BEGIN
    INSERT INTO workspace_touch VALUES ('terminal_layout', NEW.shared_id, 0);
END;

CREATE TRIGGER terminal_layout_workspace_update AFTER UPDATE ON terminal_layout
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_layout', OLD.shared_id, 1
    WHERE OLD.shared_id IS NOT NULL AND OLD.shared_id IS NOT NEW.shared_id;
    INSERT INTO workspace_touch SELECT 'terminal_layout', NEW.shared_id, 0
    WHERE NEW.shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_layout_workspace_delete AFTER DELETE ON terminal_layout
WHEN OLD.shared_id IS NOT NULL
BEGIN
    INSERT INTO workspace_touch VALUES ('terminal_layout', OLD.shared_id, 1);
END;

CREATE TRIGGER terminal_layout_controls_workspace_insert AFTER INSERT ON terminal_layout_controls
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_layout', shared_id, 0 FROM terminal_layout
    WHERE terminal_layout_id = NEW.terminal_layout_id AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_layout_controls_workspace_update AFTER UPDATE ON terminal_layout_controls
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_layout', shared_id, 0 FROM terminal_layout
    WHERE terminal_layout_id IN (OLD.terminal_layout_id, NEW.terminal_layout_id)
      AND shared_id IS NOT NULL;
END;

CREATE TRIGGER terminal_layout_controls_workspace_delete AFTER DELETE ON terminal_layout_controls
BEGIN
    INSERT INTO workspace_touch SELECT 'terminal_layout', shared_id, 0 FROM terminal_layout
    WHERE terminal_layout_id = OLD.terminal_layout_id AND shared_id IS NOT NULL;
END;

-- The shared settings; the terminal lifecycle and autostart stay with each box.
CREATE TRIGGER system_settings_workspace_update
AFTER UPDATE OF file_icon_theme, terminal_tab_title_mode, default_terminal_layout_id
ON system_settings
BEGIN
    INSERT INTO workspace_touch VALUES ('system_settings', '', 0);
END;

-- Paired devices; a deleted device's tombstone carries its revocation.
CREATE TRIGGER paired_device_workspace_insert AFTER INSERT ON paired_device
BEGIN
    INSERT INTO workspace_touch VALUES ('paired_device', NEW.device_id, 0);
END;

CREATE TRIGGER paired_device_workspace_update AFTER UPDATE ON paired_device
BEGIN
    INSERT INTO workspace_touch SELECT 'paired_device', OLD.device_id, 1
    WHERE OLD.device_id IS NOT NEW.device_id;
    INSERT INTO workspace_touch VALUES ('paired_device', NEW.device_id, 0);
END;

CREATE TRIGGER paired_device_workspace_delete AFTER DELETE ON paired_device
BEGIN
    INSERT INTO workspace_touch VALUES ('paired_device', OLD.device_id, 1);
END;
