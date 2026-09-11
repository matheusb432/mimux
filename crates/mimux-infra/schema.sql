CREATE TABLE "cmd_palette_action" (
    cmd_palette_action_id   INTEGER PRIMARY KEY,
    cmd_palette_action_kind TEXT NOT NULL
        REFERENCES cmd_palette_action_kind (cmd_palette_action_kind),
    display_name            TEXT UNIQUE
        CHECK (
            display_name IS NULL
            OR (
                length(CAST(display_name AS BLOB)) BETWEEN 1 AND 64
                AND display_name = trim(display_name)
            )
        ),
    icon_id                 TEXT NOT NULL
        CHECK (
            length(icon_id) BETWEEN 1 AND 64
            AND icon_id = lower(icon_id)
            AND icon_id NOT GLOB '*[^a-z0-9-]*'
            AND icon_id NOT LIKE '-%'
            AND icon_id NOT LIKE '%-'
            AND icon_id NOT LIKE '%--%'
        ),
    keypress_key            TEXT
        CHECK (
            keypress_key IS NULL
            OR (
                length(keypress_key) = 1
                AND unicode(keypress_key) BETWEEN 32 AND 126
            )
            OR keypress_key IN (
                'enter',
                'escape',
                'tab',
                'backspace',
                'arrow_up',
                'arrow_down',
                'arrow_left',
                'arrow_right',
                'home',
                'end'
            )
        ),
    keypress_modifier       TEXT
        CHECK (keypress_modifier IS NULL OR keypress_modifier IN ('control', 'alt')),
    terminal_text           TEXT
        CHECK (
            terminal_text IS NULL
            OR length(CAST(terminal_text AS BLOB)) BETWEEN 1 AND 512
        ),
    terminal_text_submit    INTEGER NOT NULL DEFAULT 0
        CHECK (
            terminal_text_submit IN (0, 1)
            AND (
                terminal_text_submit = 0
                OR cmd_palette_action_kind = 'text'
            )
        ), color_override TEXT
CHECK (
    color_override IS NULL
    OR (
        length(color_override) = 7
        AND substr(color_override, 1, 1) = '#'
        AND substr(color_override, 2) NOT GLOB '*[^0-9a-f]*'
    )
),
    CHECK (
        (cmd_palette_action_kind = 'keypress'
            AND keypress_key IS NOT NULL
            AND terminal_text IS NULL)
        OR
        (cmd_palette_action_kind = 'text'
            AND keypress_key IS NULL
            AND keypress_modifier IS NULL
            AND terminal_text IS NOT NULL)
    ),
    CHECK (
        keypress_modifier IS NULL
        OR (
            length(keypress_key) = 1
            AND unicode(keypress_key) BETWEEN 32 AND 126
        )
    ),
    CHECK (
        keypress_modifier IS NULL
        OR keypress_modifier <> 'control'
        OR keypress_key GLOB '[A-Za-z]'
    )
) STRICT;

CREATE TABLE cmd_palette_action_kind (
    cmd_palette_action_kind TEXT PRIMARY KEY
        CHECK (cmd_palette_action_kind IN ('keypress', 'text'))
) STRICT;

CREATE TABLE cmd_palette_menu (
    cmd_palette_menu_id INTEGER PRIMARY KEY,
    profile_id          INTEGER NOT NULL
        REFERENCES profile (profile_id) ON DELETE CASCADE,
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
    UNIQUE (profile_id, cmd_palette_menu_id),
    UNIQUE (profile_id, display_name)
) STRICT;

CREATE TABLE "cmd_palette_menu_entry" (
    cmd_palette_menu_entry_id INTEGER PRIMARY KEY,
    profile_id                INTEGER NOT NULL,
    cmd_palette_menu_id       INTEGER NOT NULL,
    position                  INTEGER NOT NULL CHECK (position >= 0),
    cmd_palette_action_id     INTEGER
        REFERENCES "cmd_palette_action" (cmd_palette_action_id) ON DELETE RESTRICT,
    built_in_action           TEXT
        CHECK (
            built_in_action IS NULL
            OR built_in_action IN (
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
            )
        ),
    child_cmd_palette_menu_id INTEGER,
    FOREIGN KEY (profile_id, cmd_palette_menu_id)
        REFERENCES cmd_palette_menu (profile_id, cmd_palette_menu_id)
        ON DELETE CASCADE,
    FOREIGN KEY (profile_id, child_cmd_palette_menu_id)
        REFERENCES cmd_palette_menu (profile_id, cmd_palette_menu_id)
        ON DELETE RESTRICT,
    CHECK (
        (cmd_palette_action_id IS NOT NULL)
        + (built_in_action IS NOT NULL)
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
) STRICT;

CREATE TABLE profile_cmd_palette (
    profile_id          INTEGER PRIMARY KEY
        REFERENCES profile (profile_id) ON DELETE CASCADE,
    cmd_palette_menu_id INTEGER NOT NULL UNIQUE,
    FOREIGN KEY (profile_id, cmd_palette_menu_id)
        REFERENCES cmd_palette_menu (profile_id, cmd_palette_menu_id)
        ON DELETE CASCADE
) STRICT;

CREATE TABLE "profile_keybar_action" (
    profile_keybar_action_id INTEGER PRIMARY KEY,
    profile_id               INTEGER NOT NULL
        REFERENCES profile (profile_id) ON DELETE CASCADE,
    position                 INTEGER NOT NULL CHECK (position BETWEEN 0 AND 31),
    cmd_palette_action_id    INTEGER
        REFERENCES "cmd_palette_action" (cmd_palette_action_id) ON DELETE RESTRICT,
    built_in_action          TEXT
        CHECK (
            built_in_action IS NULL
            OR built_in_action IN (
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
            )
        ),
    CHECK (
        (cmd_palette_action_id IS NOT NULL)
        + (built_in_action IS NOT NULL)
        = 1
    ),
    UNIQUE (profile_id, position)
) STRICT;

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
CHECK (push_notifications_enabled IN (0, 1))) STRICT;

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
    system_settings_id       INTEGER PRIMARY KEY CHECK (system_settings_id = 1),
    terminal_shell_lifecycle TEXT NOT NULL DEFAULT 'shell'
        CHECK (terminal_shell_lifecycle IN ('tmux', 'shell')),
    autostart_enabled        INTEGER NOT NULL DEFAULT 0
        CHECK (autostart_enabled IN (0, 1))
, file_icon_theme TEXT NOT NULL DEFAULT 'catppuccin_latte'
CHECK (
    file_icon_theme IN (
        'catppuccin_latte',
        'catppuccin_macchiato',
        'material'
    )
)) STRICT;

CREATE INDEX cmd_palette_action_display_name_nocase
ON cmd_palette_action (display_name COLLATE NOCASE, cmd_palette_action_id);

CREATE INDEX cmd_palette_menu_entry_action
ON cmd_palette_menu_entry (cmd_palette_action_id)
WHERE cmd_palette_action_id IS NOT NULL;

CREATE UNIQUE INDEX cmd_palette_menu_entry_action_unique
ON cmd_palette_menu_entry (cmd_palette_menu_id, cmd_palette_action_id)
WHERE cmd_palette_action_id IS NOT NULL;

CREATE UNIQUE INDEX cmd_palette_menu_entry_built_in_unique
ON cmd_palette_menu_entry (cmd_palette_menu_id, built_in_action)
WHERE built_in_action IS NOT NULL;

CREATE INDEX cmd_palette_menu_entry_child
ON cmd_palette_menu_entry (child_cmd_palette_menu_id)
WHERE child_cmd_palette_menu_id IS NOT NULL;

CREATE UNIQUE INDEX cmd_palette_menu_entry_child_unique
ON cmd_palette_menu_entry (cmd_palette_menu_id, child_cmd_palette_menu_id)
WHERE child_cmd_palette_menu_id IS NOT NULL;

CREATE INDEX cmd_palette_menu_entry_profile_order
ON cmd_palette_menu_entry (profile_id, cmd_palette_menu_id, position);

CREATE UNIQUE INDEX profile_keybar_action_built_in_unique
ON profile_keybar_action (profile_id, built_in_action)
WHERE built_in_action IS NOT NULL;

CREATE INDEX profile_keybar_action_custom
ON profile_keybar_action (cmd_palette_action_id)
WHERE cmd_palette_action_id IS NOT NULL;

CREATE UNIQUE INDEX profile_keybar_action_custom_unique
ON profile_keybar_action (profile_id, cmd_palette_action_id)
WHERE cmd_palette_action_id IS NOT NULL;

CREATE TRIGGER cmd_palette_action_display_name_control_insert
BEFORE INSERT ON cmd_palette_action
WHEN NEW.display_name IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette action label contains a control character')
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

CREATE TRIGGER cmd_palette_action_display_name_control_update
BEFORE UPDATE OF display_name ON cmd_palette_action
WHEN NEW.display_name IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette action label contains a control character')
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

CREATE TRIGGER cmd_palette_action_terminal_text_control_insert
BEFORE INSERT ON cmd_palette_action
WHEN NEW.terminal_text IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette action text contains a control character')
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

CREATE TRIGGER cmd_palette_action_terminal_text_control_update
BEFORE UPDATE OF terminal_text ON cmd_palette_action
WHEN NEW.terminal_text IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette action text contains a control character')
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
BEFORE UPDATE OF profile_id, cmd_palette_menu_id, child_cmd_palette_menu_id ON cmd_palette_menu_entry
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

CREATE TRIGGER system_settings_prevent_delete
BEFORE DELETE ON system_settings
BEGIN
    SELECT RAISE(ABORT, 'system settings row cannot be deleted');
END;
