CREATE TABLE agent_store (
    agent_store_id INTEGER PRIMARY KEY NOT NULL CHECK (agent_store_id = 1),
    host_name      TEXT NOT NULL CHECK (length(host_name) BETWEEN 1 AND 253),
    incarnation    INTEGER NOT NULL,
    sync_rev       INTEGER NOT NULL CHECK (sync_rev >= 0)
) STRICT;

CREATE TABLE agent_sync_peer (
    peer_host   TEXT PRIMARY KEY NOT NULL CHECK (length(peer_host) BETWEEN 1 AND 253),
    incarnation INTEGER NOT NULL,
    sync_rev    INTEGER NOT NULL CHECK (sync_rev >= 0),
    synced_at   INTEGER NOT NULL
) STRICT;

CREATE TABLE agent_thread (
    harness           TEXT NOT NULL CHECK (harness IN ('claude_code', 'codex')),
    conversation_id   TEXT NOT NULL CHECK (length(conversation_id) BETWEEN 1 AND 128),
    owner_host        TEXT NOT NULL CHECK (length(owner_host) BETWEEN 1 AND 253),
    owner_epoch       INTEGER NOT NULL CHECK (owner_epoch >= 0),
    activity_revision INTEGER NOT NULL CHECK (activity_revision >= 0),
    sync_rev          INTEGER NOT NULL CHECK (sync_rev > 0),
    ended_at          INTEGER,
    -- When the thread counts as closed while nothing new happens to it, or NULL while it cannot.
    settles_at        INTEGER,
    last_activity_at  INTEGER NOT NULL,
    -- The rest of the thread's durable state, in infrastructure's encoding.
    state             TEXT NOT NULL CHECK (json_valid(state)),
    PRIMARY KEY (harness, conversation_id)
) STRICT;

CREATE TABLE agent_thread_review (
    harness           TEXT NOT NULL CHECK (harness IN ('claude_code', 'codex')),
    conversation_id   TEXT NOT NULL CHECK (length(conversation_id) BETWEEN 1 AND 128),
    author_host       TEXT NOT NULL CHECK (length(author_host) BETWEEN 1 AND 253),
    review_epoch      INTEGER NOT NULL CHECK (review_epoch > 0),
    decision          TEXT NOT NULL CHECK (decision IN ('closed', 'reopened')),
    owner_epoch       INTEGER NOT NULL CHECK (owner_epoch >= 0),
    activity_revision INTEGER NOT NULL CHECK (activity_revision >= 0),
    decided_at        INTEGER NOT NULL,
    sync_rev          INTEGER NOT NULL CHECK (sync_rev > 0),
    PRIMARY KEY (harness, conversation_id)
) STRICT;

CREATE TABLE client_event (
    client_event_id INTEGER PRIMARY KEY,
    -- NULL for a report no paired device made, such as one over the local socket.
    device_id TEXT,
    -- The browser's random identifier for the event, so a repeated report records it once.
    event_key INTEGER NOT NULL,
    -- Unix milliseconds by the device's clock.
    occurred_at_unix_ms INTEGER NOT NULL,
    -- Unix milliseconds by this box's clock.
    received_at_unix_ms INTEGER NOT NULL,
    page_visible INTEGER NOT NULL CHECK (page_visible IN (0, 1)),
    -- The box the event concerns, by its `[remote] name`.
    gateway TEXT,
    -- Readers skip kinds they do not know, so a new kind needs no migration.
    kind TEXT NOT NULL,
    -- The kind's own fields.
    detail TEXT NOT NULL CHECK (JSON_VALID(detail))
);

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
        ), shared_id TEXT
    CHECK (shared_id IS NULL OR (length(shared_id) = 32 AND shared_id NOT GLOB '*[^0-9a-f]*')),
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

CREATE TABLE local_machine (
    local_machine_id INTEGER PRIMARY KEY NOT NULL CHECK (local_machine_id = 1),
    name             TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 253)
) STRICT;

CREATE TABLE paired_device (
    device_id TEXT PRIMARY KEY NOT NULL CHECK (length(device_id) = 32),
    credential_hash BLOB UNIQUE NOT NULL CHECK (length(credential_hash) = 32),
    label TEXT NOT NULL CHECK (length(label) BETWEEN 1 AND 80),
    origin TEXT NOT NULL CHECK (length(origin) BETWEEN 1 AND 256),
    created_at INTEGER NOT NULL CHECK (created_at >= 0)
) STRICT;

CREATE TABLE paired_device_passcode (
    device_id TEXT PRIMARY KEY NOT NULL
    REFERENCES paired_device(device_id) ON DELETE CASCADE,
    -- Argon2id's salt and output for the passcode.
    passcode_salt BLOB CHECK (passcode_salt IS NULL OR LENGTH(passcode_salt) = 16),
    passcode_hash BLOB CHECK (passcode_hash IS NULL OR LENGTH(passcode_hash) = 32),
    -- The key that signs the device's unlock tokens, made when its passcode was set.
    unlock_key BLOB CHECK (unlock_key IS NULL OR LENGTH(unlock_key) = 32),
    -- Unix seconds of the latest set or clear.
    changed_at INTEGER NOT NULL CHECK (changed_at >= 0),
    CHECK (
        (passcode_salt IS NULL) = (passcode_hash IS NULL)
        AND (passcode_salt IS NULL) = (unlock_key IS NULL)
    )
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
    ), passcode_salt BLOB
CHECK (passcode_salt IS NULL OR LENGTH(passcode_salt) = 16), passcode_hash BLOB
CHECK (passcode_hash IS NULL OR LENGTH(passcode_hash) = 32), unlock_key BLOB
CHECK (
    (unlock_key IS NULL OR LENGTH(unlock_key) = 32)
    AND (passcode_salt IS NULL) = (passcode_hash IS NULL)
    AND (passcode_salt IS NULL) = (unlock_key IS NULL)
)) STRICT;

CREATE TABLE profile (
    profile_id INTEGER PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    position    INTEGER NOT NULL UNIQUE CHECK (position >= 0),
    file_filter TEXT NOT NULL DEFAULT 'profile_projects'
        CHECK (file_filter IN ('profile_projects', 'all_files'))
, appearance_icon TEXT NOT NULL DEFAULT 'folder-git-2', appearance_color TEXT NOT NULL DEFAULT '#f47700', terminal_layout_id INTEGER
    REFERENCES terminal_layout(terminal_layout_id) ON DELETE SET NULL, shared_id TEXT
    CHECK (shared_id IS NULL OR (length(shared_id) = 32 AND shared_id NOT GLOB '*[^0-9a-f]*'))) STRICT;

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

CREATE TABLE "project" (
    project_id                TEXT PRIMARY KEY
        CHECK (
            length(project_id) BETWEEN 2 AND 4
            AND project_id NOT GLOB '*[^A-Z]*'
        ),
    display_name              TEXT NOT NULL COLLATE NOCASE UNIQUE
        CHECK (display_name = trim(display_name) AND length(display_name) > 0),
    directory                 TEXT NOT NULL UNIQUE
        CHECK (
            directory GLOB '/*'
            OR directory GLOB '\\*'
            OR directory GLOB '[A-Za-z]:[\/]*'
        ),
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
    paused_at                 TEXT
        CHECK (strftime('%Y-%m-%dT%H:%M:%fZ', paused_at) IS paused_at),
    viewable_extensions       TEXT NOT NULL DEFAULT '["md"]'
        CHECK (
            json_valid(viewable_extensions)
            AND json_type(viewable_extensions) = 'array'
            AND json_array_length(viewable_extensions) <= 32
        ),
    file_ignore_mode          TEXT NOT NULL DEFAULT 'gitignore'
        CHECK (file_ignore_mode IN ('show_all', 'gitignore')),
    upload_directory_kind     TEXT NOT NULL DEFAULT 'relative'
        CHECK (upload_directory_kind IN ('relative', 'absolute')),
    upload_directory          TEXT NOT NULL DEFAULT '.mimux/uploaded'
        CHECK (
            length(upload_directory) BETWEEN 1 AND 4096
            AND (
                upload_directory GLOB '/*'
                OR upload_directory GLOB '\\*'
                OR upload_directory GLOB '[A-Za-z]:[\/]*'
            ) = (upload_directory_kind = 'absolute')
        ),
    push_notifications_enabled INTEGER
        CHECK (push_notifications_enabled IN (0, 1)),
    terminal_tab_title        TEXT NOT NULL DEFAULT 'icon_session_name'
        CHECK (
            terminal_tab_title IN (
                'icon_session_name', 'icon_project_name', 'session_name', 'project_name', 'icon'
            )
        ),
    terminal_layout_id        INTEGER REFERENCES terminal_layout ON DELETE SET NULL
, quick_read_mode TEXT NOT NULL DEFAULT 'all'
CHECK (quick_read_mode IN ('all', 'include', 'exclude', 'disabled')), paused_by TEXT
    CHECK (paused_by IN ('id', 'affiliation'))
    CHECK ((paused_by IS NULL) = (paused_at IS NULL)), git_remote TEXT
    CHECK (git_remote IS NULL OR (git_remote = trim(git_remote) AND length(git_remote) > 0)), affiliation TEXT NOT NULL DEFAULT 'personal'
    CHECK (affiliation IN ('personal', 'work')), include_in_full_export INTEGER NOT NULL DEFAULT 1
    CHECK (include_in_full_export IN (0, 1)), unmanaged_at TEXT
    CHECK (strftime('%Y-%m-%dT%H:%M:%fZ', unmanaged_at) IS unmanaged_at), build_delivery TEXT NOT NULL DEFAULT 'on'
    CHECK (build_delivery IN ('on', 'off'))) STRICT;

CREATE TABLE project_group (
    project_id TEXT NOT NULL
        REFERENCES project (project_id) ON DELETE CASCADE ON UPDATE CASCADE,
    group_name TEXT NOT NULL
        CHECK (group_name = trim(group_name) AND length(group_name) > 0),
    PRIMARY KEY (project_id, group_name)
) STRICT;

CREATE TABLE "project_terminal_tab" (
    project_id   TEXT NOT NULL REFERENCES project (project_id) ON DELETE CASCADE,
    host         TEXT CHECK (host IS NULL OR length(host) BETWEEN 1 AND 253),
    session_name TEXT NOT NULL,
    position     INTEGER NOT NULL CHECK (position >= 0),
    UNIQUE (project_id, position)
) STRICT;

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

CREATE TABLE "replica_peer" (
    peer_machine TEXT PRIMARY KEY NOT NULL CHECK (length(peer_machine) BETWEEN 1 AND 253),
    incarnation  INTEGER,
    sync_rev     INTEGER NOT NULL CHECK (sync_rev >= 0),
    joined_at    INTEGER NOT NULL,
    synced_at    INTEGER
) STRICT;

CREATE TABLE "replica_record" (
    kind            TEXT NOT NULL CHECK (length(kind) BETWEEN 1 AND 64),
    key             TEXT NOT NULL CHECK (length(key) <= 64),
    version_hlc     INTEGER NOT NULL CHECK (version_hlc >= 0),
    version_machine TEXT NOT NULL CHECK (length(version_machine) BETWEEN 1 AND 253),
    sync_rev        INTEGER NOT NULL UNIQUE CHECK (sync_rev > 0),
    deleted         INTEGER NOT NULL CHECK (deleted IN (0, 1)),
    PRIMARY KEY (kind, key)
) STRICT;

CREATE TABLE "replica_store" (
    replica_store_id INTEGER PRIMARY KEY NOT NULL CHECK (replica_store_id = 1),
    incarnation        INTEGER NOT NULL,
    sync_rev           INTEGER NOT NULL CHECK (sync_rev >= 0),
    clock_hlc          INTEGER NOT NULL CHECK (clock_hlc >= 0),
    restamp            INTEGER NOT NULL DEFAULT 0 CHECK (restamp IN (0, 1)),
    applying           INTEGER NOT NULL DEFAULT 0 CHECK (applying IN (0, 1))
) STRICT;

CREATE TABLE "system_settings" (
    system_settings_id INTEGER PRIMARY KEY CHECK (system_settings_id = 1),
    terminal_shell_lifecycle TEXT NOT NULL DEFAULT 'shell'
        CHECK (terminal_shell_lifecycle IN ('tmux', 'herdr-core', 'shell')),
    autostart_enabled INTEGER NOT NULL DEFAULT 0 CHECK (autostart_enabled IN (0, 1)),
    file_icon_theme TEXT NOT NULL DEFAULT 'catppuccin_latte'
        CHECK (file_icon_theme IN ('catppuccin_latte', 'catppuccin_macchiato', 'material')),
    default_terminal_layout_id INTEGER NOT NULL REFERENCES terminal_layout ON DELETE RESTRICT,
    terminal_tab_title_mode TEXT NOT NULL DEFAULT 'name'
        CHECK (terminal_tab_title_mode IN ('name', 'terminal', 'name_and_terminal'))
, keep_awake TEXT NOT NULL DEFAULT 'agents_and_terminals'
CHECK (keep_awake IN ('agents_and_terminals', 'terminals', 'off')), keep_awake_on_battery TEXT NOT NULL DEFAULT 'terminals'
CHECK (keep_awake_on_battery IN ('agents_and_terminals', 'terminals', 'off'))) STRICT;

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
        REFERENCES terminal_action_built_in (terminal_action_id) DEFERRABLE INITIALLY DEFERRED, shared_id TEXT
    CHECK (shared_id IS NULL OR (length(shared_id) = 32 AND shared_id NOT GLOB '*[^0-9a-f]*')),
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
        'quick_upload',
        'previous_session',
        'next_session',
        'toggle_tasks',
        'toggle_pwf',
        'toggle_gtl'
    )),
    FOREIGN KEY (terminal_action_id, terminal_action_kind)
        REFERENCES terminal_action (terminal_action_id, terminal_action_kind)
        ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE "terminal_action_key_combination" (
    terminal_action_id INTEGER PRIMARY KEY,
    terminal_action_kind TEXT GENERATED ALWAYS AS ('key_combination'),
    key TEXT NOT NULL CHECK (
        (length(key) = 1 AND unicode(key) BETWEEN 32 AND 126)
        OR key IN (
            'enter', 'escape', 'tab', 'backspace',
            'arrow_up', 'arrow_down', 'arrow_left', 'arrow_right',
            'home', 'end', 'page_up', 'page_down', 'insert', 'delete',
            'f1', 'f2', 'f3', 'f4', 'f5', 'f6', 'f7', 'f8', 'f9', 'f10', 'f11', 'f12'
        )
    ),
    modifier TEXT CHECK (modifier IS NULL OR modifier IN ('control', 'alt')),
    CHECK (
        modifier IS NULL
        OR modifier <> 'control'
        OR key GLOB '[A-Za-z]'
        OR key IN (' ', '@', '2', '[', '3', '\', '4', ']', '5', '^', '6', '_', '/', '7', '?', '8')
        OR (length(key) > 1 AND key NOT IN ('enter', 'escape', 'tab'))
    ),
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

CREATE TABLE "terminal_control" (
    terminal_control_id INTEGER PRIMARY KEY,
    widget TEXT UNIQUE CHECK (widget IN (
        'keyboard_joystick',
        'keyboard_dpad',
        'arrow_keys',
        'scroll_roller',
        'command_menu',
        'quick_read',
        'session_navigation'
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
, shared_id TEXT
    CHECK (shared_id IS NULL OR (length(shared_id) = 32 AND shared_id NOT GLOB '*[^0-9a-f]*'))) STRICT;

CREATE TABLE terminal_keybar (
    terminal_keybar_id INTEGER PRIMARY KEY,
    title TEXT NOT NULL CHECK (length(CAST(title AS BLOB)) BETWEEN 1 AND 64 AND title = trim(title))
, shared_id TEXT
    CHECK (shared_id IS NULL OR (length(shared_id) = 32 AND shared_id NOT GLOB '*[^0-9a-f]*'))) STRICT;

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
, shared_id TEXT
    CHECK (shared_id IS NULL OR (length(shared_id) = 32 AND shared_id NOT GLOB '*[^0-9a-f]*'))) STRICT;

CREATE TABLE terminal_layout_controls (
    terminal_layout_id INTEGER PRIMARY KEY REFERENCES terminal_layout ON DELETE CASCADE,
    terminal_controls_id INTEGER NOT NULL REFERENCES terminal_controls ON DELETE RESTRICT
) STRICT;

CREATE TABLE terminal_tool_layout (
    terminal_tool TEXT PRIMARY KEY CHECK (terminal_tool IN ('pwf', 'gtl')),
    terminal_layout_id INTEGER REFERENCES terminal_layout ON DELETE SET NULL
) STRICT;

CREATE INDEX agent_thread_owner_settled
    ON agent_thread (owner_host, settles_at DESC, harness, conversation_id);

CREATE INDEX agent_thread_owner_sync ON agent_thread (owner_host, sync_rev);

CREATE INDEX agent_thread_review_author_sync ON agent_thread_review (author_host, sync_rev);

CREATE INDEX agent_thread_settled ON agent_thread (settles_at DESC, harness, conversation_id);

CREATE UNIQUE INDEX client_event_device_event_key
ON client_event (IFNULL(device_id, ''), event_key);

CREATE INDEX client_event_occurred_at
ON client_event (occurred_at_unix_ms, client_event_id);

CREATE INDEX client_event_received_at
ON client_event (received_at_unix_ms);

CREATE INDEX cmd_palette_menu_entry_action ON cmd_palette_menu_entry (terminal_action_id);

CREATE UNIQUE INDEX cmd_palette_menu_entry_action_unique ON cmd_palette_menu_entry (cmd_palette_menu_id, terminal_action_id);

CREATE UNIQUE INDEX cmd_palette_menu_entry_child_unique ON cmd_palette_menu_entry (cmd_palette_menu_id, child_cmd_palette_menu_id);

CREATE UNIQUE INDEX cmd_palette_menu_shared_id ON cmd_palette_menu (shared_id);

CREATE UNIQUE INDEX profile_appearance_unique ON profile (appearance_icon, appearance_color);

CREATE UNIQUE INDEX profile_shared_id ON profile (shared_id);

CREATE UNIQUE INDEX project_terminal_tab_session
    ON project_terminal_tab (ifnull(host, ''), session_name);

CREATE UNIQUE INDEX terminal_action_custom_label_unique ON terminal_action (display_name)
WHERE terminal_action_kind <> 'built_in';

CREATE INDEX terminal_action_display_name_nocase ON terminal_action (display_name COLLATE NOCASE, terminal_action_id);

CREATE UNIQUE INDEX terminal_action_shared_id ON terminal_action (shared_id);

CREATE INDEX terminal_control_placement_control
ON terminal_control_placement (terminal_control_id);

CREATE UNIQUE INDEX terminal_controls_shared_id ON terminal_controls (shared_id);

CREATE INDEX terminal_keybar_action_action ON terminal_keybar_action (terminal_action_id);

CREATE UNIQUE INDEX terminal_keybar_shared_id ON terminal_keybar (shared_id);

CREATE INDEX terminal_layout_controls_arrangement ON terminal_layout_controls (terminal_controls_id);

CREATE UNIQUE INDEX terminal_layout_shared_id ON terminal_layout (shared_id);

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

CREATE TRIGGER cmd_palette_menu_shared_id_mint AFTER INSERT ON cmd_palette_menu
WHEN NEW.shared_id IS NULL AND NEW.root_cmd_palette_menu_id = NEW.cmd_palette_menu_id
BEGIN
    UPDATE cmd_palette_menu SET shared_id = lower(hex(randomblob(16)))
    WHERE cmd_palette_menu_id = NEW.cmd_palette_menu_id;
END;

CREATE TRIGGER paired_device_passcode_replica_delete AFTER DELETE ON paired_device_passcode
BEGIN
    INSERT INTO replica_touch VALUES ('core.paired_device_passcode', old.device_id, 1);
END;

CREATE TRIGGER paired_device_passcode_replica_insert AFTER INSERT ON paired_device_passcode
BEGIN
    INSERT INTO replica_touch VALUES ('core.paired_device_passcode', new.device_id, 0);
END;

CREATE TRIGGER paired_device_passcode_replica_update AFTER UPDATE ON paired_device_passcode
BEGIN
    INSERT INTO replica_touch (kind, key, deleted)
    SELECT
        'core.paired_device_passcode' AS kind,
        old.device_id AS key,
        1 AS deleted
    WHERE old.device_id IS NOT new.device_id;
    INSERT INTO replica_touch (kind, key, deleted)
    VALUES ('core.paired_device_passcode', new.device_id, 0);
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

CREATE TRIGGER profile_shared_id_mint AFTER INSERT ON profile
WHEN NEW.shared_id IS NULL
BEGIN
    UPDATE profile SET shared_id = lower(hex(randomblob(16))) WHERE profile_id = NEW.profile_id;
END;

CREATE TRIGGER project_group_replica_delete AFTER DELETE ON project_group
BEGIN
    INSERT INTO replica_touch SELECT 'core.project', project_id, 0 FROM project
    WHERE project_id = OLD.project_id;
END;

CREATE TRIGGER project_group_replica_insert AFTER INSERT ON project_group
BEGIN
    INSERT INTO replica_touch SELECT 'core.project', project_id, 0 FROM project
    WHERE project_id = NEW.project_id;
END;

CREATE TRIGGER project_group_replica_update AFTER UPDATE ON project_group
BEGIN
    INSERT INTO replica_touch SELECT 'core.project', project_id, 0 FROM project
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

CREATE TRIGGER system_settings_prevent_delete BEFORE DELETE ON system_settings
BEGIN SELECT RAISE(ABORT, 'system settings cannot be deleted'); END;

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

CREATE TRIGGER terminal_action_shared_id_mint AFTER INSERT ON terminal_action
WHEN NEW.shared_id IS NULL AND NEW.terminal_action_kind <> 'built_in'
BEGIN
    UPDATE terminal_action SET shared_id = lower(hex(randomblob(16)))
    WHERE terminal_action_id = NEW.terminal_action_id;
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

CREATE TRIGGER terminal_controls_shared_id_mint AFTER INSERT ON terminal_controls
WHEN NEW.shared_id IS NULL
BEGIN
    UPDATE terminal_controls SET shared_id = lower(hex(randomblob(16)))
    WHERE terminal_controls_id = NEW.terminal_controls_id;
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

CREATE TRIGGER terminal_keybar_shared_id_mint AFTER INSERT ON terminal_keybar
WHEN NEW.shared_id IS NULL
BEGIN
    UPDATE terminal_keybar SET shared_id = lower(hex(randomblob(16)))
    WHERE terminal_keybar_id = NEW.terminal_keybar_id;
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

CREATE TRIGGER terminal_layout_shared_id_mint AFTER INSERT ON terminal_layout
WHEN NEW.shared_id IS NULL
BEGIN
    UPDATE terminal_layout SET shared_id = lower(hex(randomblob(16)))
    WHERE terminal_layout_id = NEW.terminal_layout_id;
END;

CREATE TRIGGER terminal_tool_layout_replica_insert AFTER INSERT ON terminal_tool_layout
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_tool_layout', NEW.terminal_tool, 0);
END;

CREATE TRIGGER terminal_tool_layout_replica_update AFTER UPDATE ON terminal_tool_layout
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_tool_layout', NEW.terminal_tool, 0);
END;

CREATE VIEW replica_touch (kind, key, deleted) AS SELECT NULL, NULL, NULL WHERE 0;
