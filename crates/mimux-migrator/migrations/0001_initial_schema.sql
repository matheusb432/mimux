CREATE TABLE "cmd_palette_menu" (
    cmd_palette_menu_id INTEGER PRIMARY KEY,
    root_cmd_palette_menu_id INTEGER NOT NULL
        REFERENCES "cmd_palette_menu" (cmd_palette_menu_id) DEFERRABLE INITIALLY DEFERRED,
    display_name        TEXT NOT NULL
        CHECK (
            length(CAST(display_name AS BLOB)) BETWEEN 1 AND 64
            AND display_name = trim(display_name)
        ),
    icon_id             TEXT NOT NULL
        CHECK (
            length(icon_id) BETWEEN 1 AND 64
            AND icon_id = lower(icon_id)
            AND icon_id NOT GLOB '*[^a-z0-9-]*'
            AND icon_id NOT LIKE '-%'
            AND icon_id NOT LIKE '%-'
            AND icon_id NOT LIKE '%--%'
        ),
    UNIQUE (root_cmd_palette_menu_id, cmd_palette_menu_id),
    UNIQUE (root_cmd_palette_menu_id, display_name)
) STRICT;

CREATE TABLE "cmd_palette_menu_entry" (
    cmd_palette_menu_entry_id INTEGER PRIMARY KEY,
    root_cmd_palette_menu_id                INTEGER NOT NULL,
    cmd_palette_menu_id       INTEGER NOT NULL,
    position                  INTEGER NOT NULL CHECK (position >= 0),
    terminal_action_id     INTEGER
        REFERENCES "terminal_action" (terminal_action_id) ON DELETE RESTRICT,
    child_cmd_palette_menu_id INTEGER,
    FOREIGN KEY (root_cmd_palette_menu_id, cmd_palette_menu_id)
        REFERENCES "cmd_palette_menu" (root_cmd_palette_menu_id, cmd_palette_menu_id)
        ON DELETE CASCADE,
    FOREIGN KEY (root_cmd_palette_menu_id, child_cmd_palette_menu_id)
        REFERENCES "cmd_palette_menu" (root_cmd_palette_menu_id, cmd_palette_menu_id)
        ON DELETE RESTRICT,
    CHECK (
        (terminal_action_id IS NOT NULL)
        + (child_cmd_palette_menu_id IS NOT NULL)
        = 1
    ),
    CHECK (
        child_cmd_palette_menu_id IS NULL
        OR child_cmd_palette_menu_id <> cmd_palette_menu_id
    ),
    UNIQUE (cmd_palette_menu_id, position)
) STRICT;

CREATE TABLE lan_configuration (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    port INTEGER NOT NULL CHECK (port BETWEEN 0 AND 65535)) STRICT;

CREATE TABLE paired_device (
    device_id TEXT PRIMARY KEY NOT NULL CHECK (length(device_id) = 32),
    credential_hash BLOB UNIQUE NOT NULL CHECK (length(credential_hash) = 32),
    label TEXT NOT NULL CHECK (length(label) BETWEEN 1 AND 80),
    origin TEXT NOT NULL CHECK (length(origin) BETWEEN 1 AND 256),
    created_at INTEGER NOT NULL CHECK (created_at >= 0)
) STRICT;

CREATE TABLE pairing_grant (
    credential_hash BLOB PRIMARY KEY NOT NULL CHECK (length(credential_hash) = 32),
    origin TEXT NOT NULL CHECK (length(origin) BETWEEN 1 AND 256),
    expires_at INTEGER NOT NULL CHECK (expires_at >= 0)
, paired_device_id TEXT
    CHECK (paired_device_id IS NULL OR length(paired_device_id) = 32), paired_device_label TEXT
    CHECK (
        (paired_device_id IS NULL AND paired_device_label IS NULL)
        OR (paired_device_id IS NOT NULL AND paired_device_label IS NOT NULL
            AND length(paired_device_label) BETWEEN 1 AND 80)
    )) STRICT;

CREATE TABLE profile (
    profile_id INTEGER PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    position    INTEGER NOT NULL UNIQUE CHECK (position >= 0),
    file_filter TEXT NOT NULL DEFAULT 'profile_projects'
        CHECK (file_filter IN ('profile_projects', 'all_files'))
, appearance_icon TEXT NOT NULL DEFAULT 'folder-git-2', appearance_color TEXT NOT NULL DEFAULT '#f47700') STRICT;

CREATE TABLE profile_project (
    profile_project_id INTEGER PRIMARY KEY,
    profile_id         INTEGER NOT NULL REFERENCES profile (profile_id) ON DELETE CASCADE,
    project_id         TEXT NOT NULL REFERENCES project (project_id) ON DELETE CASCADE,
    position           INTEGER CHECK (position IS NULL OR position >= 0),
    UNIQUE (profile_id, position),
    UNIQUE (profile_id, project_id)
) STRICT;

CREATE TABLE profile_state (
    profile_state_id  INTEGER PRIMARY KEY CHECK (profile_state_id = 1),
    active_profile_id INTEGER REFERENCES profile (profile_id) ON DELETE SET NULL
) STRICT;

CREATE TABLE profile_terminal_tab (
    profile_id   INTEGER NOT NULL,
    project_id   TEXT NOT NULL,
    session_name TEXT NOT NULL,
    PRIMARY KEY (profile_id, session_name),
    FOREIGN KEY (profile_id, project_id)
        REFERENCES profile_project (profile_id, project_id) ON DELETE CASCADE
) STRICT;

CREATE TABLE project (
    project_id                TEXT PRIMARY KEY
        CHECK (
            length(project_id) BETWEEN 2 AND 4
            AND project_id NOT GLOB '*[^A-Z]*'
        ),
    display_name              TEXT NOT NULL COLLATE NOCASE UNIQUE
        CHECK (display_name = trim(display_name) AND length(display_name) > 0),
    directory                 TEXT NOT NULL UNIQUE
        CHECK (substr(directory, 1, 1) = '/'),
    mux_session_name          TEXT NOT NULL UNIQUE
        CHECK (length(mux_session_name) BETWEEN 1 AND 64),
    color                     TEXT
        CHECK (
            color IS NULL
            OR (
                length(color) = 7
                AND substr(color, 1, 1) = '#'
                AND substr(color, 2) NOT GLOB '*[^0-9a-f]*'
            )
        ),
    appearance_icon           TEXT NOT NULL DEFAULT 'folder-git-2'
        CHECK (
            length(appearance_icon) BETWEEN 1 AND 64
            AND appearance_icon = lower(appearance_icon)
            AND appearance_icon NOT GLOB '*[^a-z0-9-]*'
            AND appearance_icon NOT LIKE '-%'
            AND appearance_icon NOT LIKE '%-'
            AND appearance_icon NOT LIKE '%--%'
        ),
    appearance_color_override TEXT
        CHECK (
            appearance_color_override IS NULL
            OR (
                length(appearance_color_override) = 7
                AND substr(appearance_color_override, 1, 1) = '#'
                AND appearance_color_override = lower(appearance_color_override)
                AND substr(appearance_color_override, 2) NOT GLOB '*[^0-9a-f]*'
            )
        ),
    created_at                TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        CHECK (strftime('%Y-%m-%dT%H:%M:%fZ', created_at) IS created_at),
    disabled_at               TEXT
        CHECK (strftime('%Y-%m-%dT%H:%M:%fZ', disabled_at) IS disabled_at)
, viewable_extensions TEXT NOT NULL DEFAULT '["md"]'
CHECK (
    json_valid(viewable_extensions)
    AND json_type(viewable_extensions) = 'array'
    AND json_array_length(viewable_extensions) <= 32
), file_ignore_mode TEXT NOT NULL DEFAULT 'gitignore'
CHECK (file_ignore_mode IN ('show_all', 'gitignore')), upload_directory_kind TEXT NOT NULL DEFAULT 'relative'
    CHECK (upload_directory_kind IN ('relative', 'absolute')), upload_directory TEXT NOT NULL DEFAULT '.mimux/uploaded'
    CHECK (
        length(upload_directory) BETWEEN 1 AND 4096
        AND (substr(upload_directory, 1, 1) = '/') = (upload_directory_kind = 'absolute')
    ), push_notifications_enabled INTEGER
CHECK (push_notifications_enabled IN (0, 1)), terminal_tab_title TEXT NOT NULL DEFAULT 'icon_session_name'
    CHECK (terminal_tab_title IN ('icon_session_name', 'icon_project_name', 'session_name', 'project_name', 'icon')), terminal_layout_id INTEGER REFERENCES terminal_layout ON DELETE SET NULL) STRICT;

CREATE TABLE push_subscription (
    endpoint   TEXT NOT NULL PRIMARY KEY CHECK (length(endpoint) BETWEEN 1 AND 2048),
    app_origin TEXT NOT NULL CHECK (length(app_origin) BETWEEN 1 AND 256),
    p256dh     BLOB NOT NULL CHECK (length(p256dh) = 65),
    auth       BLOB NOT NULL CHECK (length(auth) = 16),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE TABLE push_vapid_key (
    push_vapid_key_id INTEGER PRIMARY KEY CHECK (push_vapid_key_id = 1),
    private_key       BLOB NOT NULL CHECK (length(private_key) = 32),
    public_key        BLOB NOT NULL CHECK (length(public_key) = 65)
) STRICT;

CREATE TABLE "system_settings" (
    system_settings_id INTEGER PRIMARY KEY CHECK (system_settings_id = 1),
    terminal_shell_lifecycle TEXT NOT NULL DEFAULT 'shell' CHECK (terminal_shell_lifecycle IN ('tmux', 'shell')),
    autostart_enabled INTEGER NOT NULL DEFAULT 0 CHECK (autostart_enabled IN (0, 1)),
    file_icon_theme TEXT NOT NULL DEFAULT 'catppuccin_latte'
        CHECK (file_icon_theme IN ('catppuccin_latte', 'catppuccin_macchiato', 'material')),
    default_terminal_layout_id INTEGER NOT NULL REFERENCES terminal_layout ON DELETE RESTRICT
) STRICT;

CREATE TABLE terminal_action (
    terminal_action_id INTEGER PRIMARY KEY,
    terminal_action_kind TEXT NOT NULL REFERENCES terminal_action_kind,
    display_name TEXT CHECK (display_name IS NULL OR (
        length(CAST(display_name AS BLOB)) BETWEEN 1 AND 64 AND display_name = trim(display_name)
    )),
    icon_id TEXT CHECK (icon_id IS NULL OR (
        length(icon_id) BETWEEN 1 AND 64 AND icon_id = lower(icon_id)
        AND icon_id NOT GLOB '*[^a-z0-9-]*' AND icon_id NOT LIKE '-%'
        AND icon_id NOT LIKE '%-' AND icon_id NOT LIKE '%--%'
    )),
    color_override TEXT CHECK (color_override IS NULL OR (
        length(color_override) = 7 AND substr(color_override, 1, 1) = '#'
        AND substr(color_override, 2) NOT GLOB '*[^0-9a-f]*'
    )),
    -- Deferred references require exactly one matching payload at commit.
    text_id INTEGER GENERATED ALWAYS AS (CASE WHEN terminal_action_kind = 'text' THEN terminal_action_id END)
        REFERENCES terminal_action_text (terminal_action_id) DEFERRABLE INITIALLY DEFERRED,
    key_combination_id INTEGER GENERATED ALWAYS AS (CASE WHEN terminal_action_kind = 'key_combination' THEN terminal_action_id END)
        REFERENCES terminal_action_key_combination (terminal_action_id) DEFERRABLE INITIALLY DEFERRED,
    built_in_id INTEGER GENERATED ALWAYS AS (CASE WHEN terminal_action_kind = 'built_in' THEN terminal_action_id END)
        REFERENCES terminal_action_built_in (terminal_action_id) DEFERRABLE INITIALLY DEFERRED,
    CHECK (icon_id IS NOT NULL OR (display_name IS NULL AND color_override IS NULL)),
    UNIQUE (terminal_action_id, terminal_action_kind)
) STRICT;

CREATE TABLE terminal_action_built_in (
    terminal_action_id INTEGER PRIMARY KEY,
    terminal_action_kind TEXT GENERATED ALWAYS AS ('built_in'),
    built_in_action TEXT NOT NULL UNIQUE CHECK (built_in_action IN (
        'escape',
        'tab',
        'control',
        'alt',
        'interrupt',
        'backspace',
        'left',
        'up',
        'down',
        'right',
        'home',
        'end',
        'open_terminal_picker',
        'create_project_session',
        'paste_clipboard',
        'begin_selection',
        'open_settings',
        'cycle_theme',
        'quick_upload'
    )),
    FOREIGN KEY (terminal_action_id, terminal_action_kind)
        REFERENCES terminal_action (terminal_action_id, terminal_action_kind)
        ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE terminal_action_key_combination (
    terminal_action_id INTEGER PRIMARY KEY,
    terminal_action_kind TEXT GENERATED ALWAYS AS ('key_combination'),
    key TEXT NOT NULL CHECK (
        (length(key) = 1 AND unicode(key) BETWEEN 32 AND 126)
        OR key IN ('enter', 'escape', 'tab', 'backspace', 'arrow_up', 'arrow_down', 'arrow_left', 'arrow_right', 'home', 'end')
    ),
    modifier TEXT CHECK (modifier IS NULL OR modifier IN ('control', 'alt')),
    CHECK (modifier IS NULL OR (length(key) = 1 AND unicode(key) BETWEEN 32 AND 126)),
    CHECK (modifier IS NULL OR modifier <> 'control' OR key GLOB '[A-Za-z]'),
    FOREIGN KEY (terminal_action_id, terminal_action_kind)
        REFERENCES terminal_action (terminal_action_id, terminal_action_kind)
        ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE terminal_action_kind (
    terminal_action_kind TEXT PRIMARY KEY NOT NULL
        CHECK (terminal_action_kind IN ('text', 'key_combination', 'built_in'))
) STRICT;

CREATE TABLE terminal_action_text (
    terminal_action_id INTEGER PRIMARY KEY,
    terminal_action_kind TEXT GENERATED ALWAYS AS ('text'),
    terminal_text TEXT NOT NULL CHECK (length(CAST(terminal_text AS BLOB)) BETWEEN 1 AND 512),
    submit INTEGER NOT NULL CHECK (submit IN (0, 1)),
    FOREIGN KEY (terminal_action_id, terminal_action_kind)
        REFERENCES terminal_action (terminal_action_id, terminal_action_kind)
        ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE terminal_control (
    terminal_control_id INTEGER PRIMARY KEY,
    widget TEXT UNIQUE CHECK (widget IN (
        'keyboard_joystick',
        'keyboard_dpad',
        'arrow_keys',
        'scroll_roller',
        'command_menu',
        'quick_read'
    )),
    terminal_action_id INTEGER UNIQUE REFERENCES terminal_action ON DELETE CASCADE,
    opacity_behavior TEXT NOT NULL CHECK (opacity_behavior IN (
        'opaque',
        'translucent_until_interaction',
        'translucent'
    )),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    CHECK ((widget IS NOT NULL) + (terminal_action_id IS NOT NULL) = 1)
) STRICT;

CREATE TABLE "terminal_control_placement" (
    terminal_controls_id INTEGER NOT NULL,
    keyboard_shown INTEGER NOT NULL,
    position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 11),
    terminal_control_id INTEGER NOT NULL REFERENCES terminal_control ON DELETE RESTRICT,
    x REAL NOT NULL CHECK (x BETWEEN 0 AND 16384),
    y REAL NOT NULL CHECK (y BETWEEN 0 AND 16384),
    PRIMARY KEY (terminal_controls_id, keyboard_shown, position),
    UNIQUE (terminal_controls_id, keyboard_shown, terminal_control_id),
    FOREIGN KEY (terminal_controls_id, keyboard_shown)
        REFERENCES terminal_control_variant ON DELETE CASCADE
) STRICT;

CREATE TABLE terminal_control_variant (
    terminal_controls_id INTEGER NOT NULL REFERENCES terminal_controls ON DELETE CASCADE,
    keyboard_shown INTEGER NOT NULL CHECK (keyboard_shown IN (0, 1)),
    viewport_width REAL NOT NULL CHECK (viewport_width BETWEEN 1 AND 16384),
    viewport_height REAL NOT NULL CHECK (viewport_height BETWEEN 1 AND 16384),
    screen_width REAL NOT NULL CHECK (screen_width BETWEEN 1 AND 16384),
    screen_height REAL NOT NULL CHECK (screen_height BETWEEN 1 AND 16384),
    PRIMARY KEY (terminal_controls_id, keyboard_shown)
) STRICT;

CREATE TABLE terminal_controls (
    terminal_controls_id INTEGER PRIMARY KEY,
    title TEXT NOT NULL COLLATE NOCASE UNIQUE
        CHECK (length(CAST(title AS BLOB)) BETWEEN 1 AND 64 AND title = trim(title)),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0)
) STRICT;

CREATE TABLE terminal_keybar (
    terminal_keybar_id INTEGER PRIMARY KEY,
    title TEXT NOT NULL CHECK (length(CAST(title AS BLOB)) BETWEEN 1 AND 64 AND title = trim(title))
) STRICT;

CREATE TABLE terminal_keybar_action (
    terminal_keybar_action_id INTEGER PRIMARY KEY,
    terminal_keybar_id INTEGER NOT NULL REFERENCES terminal_keybar ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 31),
    terminal_action_id INTEGER NOT NULL REFERENCES terminal_action ON DELETE RESTRICT,
    UNIQUE (terminal_keybar_id, position),
    UNIQUE (terminal_keybar_id, terminal_action_id)
) STRICT;

CREATE TABLE terminal_layout (
    terminal_layout_id INTEGER PRIMARY KEY,
    title TEXT NOT NULL COLLATE NOCASE UNIQUE
        CHECK (length(CAST(title AS BLOB)) BETWEEN 1 AND 64 AND title = trim(title)),
    icon_id TEXT NOT NULL CHECK (
        length(icon_id) BETWEEN 1 AND 64 AND icon_id = lower(icon_id)
        AND icon_id NOT GLOB '*[^a-z0-9-]*' AND icon_id NOT LIKE '-%'
        AND icon_id NOT LIKE '%-' AND icon_id NOT LIKE '%--%'
    ),
    color TEXT NOT NULL CHECK (
        length(color) = 7 AND substr(color, 1, 1) = '#'
        AND substr(color, 2) NOT GLOB '*[^0-9a-f]*'
    ),
    cmd_palette_menu_id INTEGER NOT NULL REFERENCES cmd_palette_menu ON DELETE RESTRICT,
    terminal_keybar_id INTEGER NOT NULL REFERENCES terminal_keybar ON DELETE RESTRICT
) STRICT;

CREATE TABLE terminal_layout_controls (
    terminal_layout_id INTEGER PRIMARY KEY REFERENCES terminal_layout ON DELETE CASCADE,
    terminal_controls_id INTEGER NOT NULL REFERENCES terminal_controls ON DELETE RESTRICT
) STRICT;

CREATE INDEX cmd_palette_menu_entry_action ON cmd_palette_menu_entry (terminal_action_id);

CREATE UNIQUE INDEX cmd_palette_menu_entry_action_unique ON cmd_palette_menu_entry (cmd_palette_menu_id, terminal_action_id);

CREATE UNIQUE INDEX cmd_palette_menu_entry_child_unique ON cmd_palette_menu_entry (cmd_palette_menu_id, child_cmd_palette_menu_id);

CREATE UNIQUE INDEX profile_appearance_unique ON profile (appearance_icon, appearance_color);

CREATE UNIQUE INDEX terminal_action_custom_label_unique ON terminal_action (display_name)
WHERE terminal_action_kind <> 'built_in';

CREATE INDEX terminal_action_display_name_nocase ON terminal_action (display_name COLLATE NOCASE, terminal_action_id);

CREATE INDEX terminal_control_placement_control
ON terminal_control_placement (terminal_control_id);

CREATE INDEX terminal_keybar_action_action ON terminal_keybar_action (terminal_action_id);

CREATE INDEX terminal_layout_controls_arrangement ON terminal_layout_controls (terminal_controls_id);

CREATE TRIGGER cmd_palette_menu_display_name_control_insert
BEFORE INSERT ON cmd_palette_menu
BEGIN
    SELECT RAISE(ABORT, 'command palette menu label contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.display_name)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.display_name, position, 1)) < 32
            OR unicode(substr(NEW.display_name, position, 1)) = 127
            OR unicode(substr(NEW.display_name, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER cmd_palette_menu_display_name_control_update
BEFORE UPDATE OF display_name ON cmd_palette_menu
BEGIN
    SELECT RAISE(ABORT, 'command palette menu label contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.display_name)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.display_name, position, 1)) < 32
            OR unicode(substr(NEW.display_name, position, 1)) = 127
            OR unicode(substr(NEW.display_name, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER cmd_palette_menu_entry_cycle_insert
BEFORE INSERT ON cmd_palette_menu_entry
WHEN NEW.child_cmd_palette_menu_id IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette menu cycle')
    WHERE EXISTS (
        WITH RECURSIVE descendant(cmd_palette_menu_id) AS (
            SELECT NEW.child_cmd_palette_menu_id
            UNION
            SELECT cmd_palette_menu_entry.child_cmd_palette_menu_id
            FROM cmd_palette_menu_entry
            JOIN descendant
              ON descendant.cmd_palette_menu_id = cmd_palette_menu_entry.cmd_palette_menu_id
            WHERE cmd_palette_menu_entry.child_cmd_palette_menu_id IS NOT NULL
        )
        SELECT 1
        FROM descendant
        WHERE cmd_palette_menu_id = NEW.cmd_palette_menu_id
    );
END;

CREATE TRIGGER cmd_palette_menu_entry_cycle_update
BEFORE UPDATE OF root_cmd_palette_menu_id, cmd_palette_menu_id, child_cmd_palette_menu_id ON cmd_palette_menu_entry
WHEN NEW.child_cmd_palette_menu_id IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette menu cycle')
    WHERE EXISTS (
        WITH RECURSIVE descendant(cmd_palette_menu_id) AS (
            SELECT NEW.child_cmd_palette_menu_id
            UNION
            SELECT cmd_palette_menu_entry.child_cmd_palette_menu_id
            FROM cmd_palette_menu_entry
            JOIN descendant
              ON descendant.cmd_palette_menu_id = cmd_palette_menu_entry.cmd_palette_menu_id
            WHERE
                cmd_palette_menu_entry.child_cmd_palette_menu_id IS NOT NULL
                AND cmd_palette_menu_entry.cmd_palette_menu_entry_id <> OLD.cmd_palette_menu_entry_id
        )
        SELECT 1
        FROM descendant
        WHERE cmd_palette_menu_id = NEW.cmd_palette_menu_id
    );
END;

CREATE TRIGGER system_settings_prevent_delete BEFORE DELETE ON system_settings
BEGIN SELECT RAISE(ABORT, 'system settings cannot be deleted'); END;

CREATE TRIGGER terminal_action_display_name_control_insert
BEFORE INSERT ON terminal_action
WHEN NEW.display_name IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'terminal action label contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.display_name)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.display_name, position, 1)) < 32
            OR unicode(substr(NEW.display_name, position, 1)) = 127
            OR unicode(substr(NEW.display_name, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER terminal_action_display_name_control_update
BEFORE UPDATE OF display_name ON terminal_action
WHEN NEW.display_name IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'terminal action label contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.display_name)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.display_name, position, 1)) < 32
            OR unicode(substr(NEW.display_name, position, 1)) = 127
            OR unicode(substr(NEW.display_name, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER terminal_action_terminal_text_control_insert
BEFORE INSERT ON terminal_action_text
WHEN NEW.terminal_text IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'terminal action text contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.terminal_text)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.terminal_text, position, 1)) < 32
            OR unicode(substr(NEW.terminal_text, position, 1)) = 127
            OR unicode(substr(NEW.terminal_text, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER terminal_action_terminal_text_control_update
BEFORE UPDATE OF terminal_text ON terminal_action_text
WHEN NEW.terminal_text IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'terminal action text contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.terminal_text)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.terminal_text, position, 1)) < 32
            OR unicode(substr(NEW.terminal_text, position, 1)) = 127
            OR unicode(substr(NEW.terminal_text, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER terminal_layout_root_menu_insert
BEFORE INSERT ON terminal_layout
BEGIN
    SELECT RAISE(ABORT, 'terminal layout requires a root menu')
    WHERE NOT EXISTS (
        SELECT 1 FROM cmd_palette_menu WHERE cmd_palette_menu_id = NEW.cmd_palette_menu_id
        AND root_cmd_palette_menu_id = cmd_palette_menu_id
    );
END;

CREATE TRIGGER terminal_layout_root_menu_update
BEFORE UPDATE OF cmd_palette_menu_id ON terminal_layout
BEGIN
    SELECT RAISE(ABORT, 'terminal layout requires a root menu')
    WHERE NOT EXISTS (
        SELECT 1 FROM cmd_palette_menu WHERE cmd_palette_menu_id = NEW.cmd_palette_menu_id
        AND root_cmd_palette_menu_id = cmd_palette_menu_id
    );
END;

INSERT INTO profile_state VALUES(1,NULL);
INSERT INTO terminal_action_kind VALUES('text');
INSERT INTO terminal_action_kind VALUES('key_combination');
INSERT INTO terminal_action_kind VALUES('built_in');
INSERT INTO terminal_action VALUES(1,'key_combination','Reverse search','history',NULL);
INSERT INTO terminal_action VALUES(2,'key_combination','CTRL-L','eraser',NULL);
INSERT INTO terminal_action VALUES(3,'key_combination','Suspend','pause',NULL);
INSERT INTO terminal_action VALUES(4,'key_combination','End of file','log-out',NULL);
INSERT INTO terminal_action VALUES(5,'key_combination','Pipe','split',NULL);
INSERT INTO terminal_action VALUES(6,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(7,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(8,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(9,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(10,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(11,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(12,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(13,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(14,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(15,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(16,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(17,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(18,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(19,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(20,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(21,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(22,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(23,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action VALUES(24,'built_in',NULL,NULL,NULL);
INSERT INTO terminal_action_key_combination VALUES(1,'r','control');
INSERT INTO terminal_action_key_combination VALUES(2,'l','control');
INSERT INTO terminal_action_key_combination VALUES(3,'z','control');
INSERT INTO terminal_action_key_combination VALUES(4,'d','control');
INSERT INTO terminal_action_key_combination VALUES(5,'|',NULL);
INSERT INTO terminal_action_built_in VALUES(9,'alt');
INSERT INTO terminal_action_built_in VALUES(11,'backspace');
INSERT INTO terminal_action_built_in VALUES(21,'begin_selection');
INSERT INTO terminal_action_built_in VALUES(8,'control');
INSERT INTO terminal_action_built_in VALUES(19,'create_project_session');
INSERT INTO terminal_action_built_in VALUES(23,'cycle_theme');
INSERT INTO terminal_action_built_in VALUES(14,'down');
INSERT INTO terminal_action_built_in VALUES(17,'end');
INSERT INTO terminal_action_built_in VALUES(6,'escape');
INSERT INTO terminal_action_built_in VALUES(16,'home');
INSERT INTO terminal_action_built_in VALUES(10,'interrupt');
INSERT INTO terminal_action_built_in VALUES(12,'left');
INSERT INTO terminal_action_built_in VALUES(22,'open_settings');
INSERT INTO terminal_action_built_in VALUES(18,'open_terminal_picker');
INSERT INTO terminal_action_built_in VALUES(20,'paste_clipboard');
INSERT INTO terminal_action_built_in VALUES(24,'quick_upload');
INSERT INTO terminal_action_built_in VALUES(15,'right');
INSERT INTO terminal_action_built_in VALUES(7,'tab');
INSERT INTO terminal_action_built_in VALUES(13,'up');
INSERT INTO cmd_palette_menu VALUES(1,1,'Main','circle-dot');
INSERT INTO cmd_palette_menu_entry VALUES(1,1,1,0,18,NULL);
INSERT INTO cmd_palette_menu_entry VALUES(2,1,1,1,20,NULL);
INSERT INTO cmd_palette_menu_entry VALUES(3,1,1,2,21,NULL);
INSERT INTO cmd_palette_menu_entry VALUES(4,1,1,3,22,NULL);
INSERT INTO cmd_palette_menu_entry VALUES(5,1,1,4,23,NULL);
INSERT INTO terminal_keybar VALUES(1,'personal');
INSERT INTO terminal_keybar_action VALUES(1,1,0,6);
INSERT INTO terminal_keybar_action VALUES(2,1,1,7);
INSERT INTO terminal_keybar_action VALUES(3,1,2,8);
INSERT INTO terminal_keybar_action VALUES(4,1,3,9);
INSERT INTO terminal_keybar_action VALUES(5,1,4,10);
INSERT INTO terminal_keybar_action VALUES(6,1,5,11);
INSERT INTO terminal_keybar_action VALUES(7,1,6,12);
INSERT INTO terminal_keybar_action VALUES(8,1,7,13);
INSERT INTO terminal_keybar_action VALUES(9,1,8,14);
INSERT INTO terminal_keybar_action VALUES(10,1,9,15);
INSERT INTO terminal_keybar_action VALUES(11,1,10,16);
INSERT INTO terminal_keybar_action VALUES(12,1,11,17);
INSERT INTO terminal_layout VALUES(1,'personal','terminal','#f47700',1,1);
INSERT INTO system_settings VALUES(1,'shell',0,'catppuccin_latte',1);
INSERT INTO terminal_controls VALUES(1,'Default',1);
INSERT INTO terminal_control_variant VALUES(1,0,390.0,520.0,390.0,844.0);
INSERT INTO terminal_control_variant VALUES(1,1,390.0,256.0,390.0,844.0);
INSERT INTO terminal_layout_controls VALUES(1,1);
INSERT INTO terminal_control VALUES(1,'keyboard_joystick',NULL,'translucent',1);
INSERT INTO terminal_control VALUES(2,'keyboard_dpad',NULL,'translucent',1);
INSERT INTO terminal_control VALUES(3,'arrow_keys',NULL,'translucent',1);
INSERT INTO terminal_control VALUES(4,'scroll_roller',NULL,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(5,'command_menu',NULL,'opaque',1);
INSERT INTO terminal_control VALUES(6,'quick_read',NULL,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(7,NULL,1,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(8,NULL,2,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(9,NULL,3,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(10,NULL,4,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(11,NULL,5,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(12,NULL,6,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(13,NULL,7,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(14,NULL,8,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(15,NULL,9,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(16,NULL,10,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(17,NULL,11,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(18,NULL,12,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(19,NULL,13,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(20,NULL,14,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(21,NULL,15,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(22,NULL,16,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(23,NULL,17,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(24,NULL,18,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(25,NULL,19,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(26,NULL,20,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(27,NULL,21,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(28,NULL,22,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(29,NULL,23,'translucent_until_interaction',1);
INSERT INTO terminal_control VALUES(30,NULL,24,'translucent_until_interaction',1);
INSERT INTO terminal_control_placement VALUES(1,0,0,1,8.0,208.0);
INSERT INTO terminal_control_placement VALUES(1,0,1,4,316.0,208.0);
INSERT INTO terminal_control_placement VALUES(1,0,2,5,332.0,464.0);
INSERT INTO terminal_control_placement VALUES(1,0,3,6,332.0,8.0);
INSERT INTO terminal_control_placement VALUES(1,1,0,1,8.0,104.0);
INSERT INTO terminal_control_placement VALUES(1,1,1,4,316.0,104.0);
INSERT INTO terminal_control_placement VALUES(1,1,2,5,332.0,200.0);
INSERT INTO terminal_control_placement VALUES(1,1,3,6,332.0,8.0);
