-- no-transaction
-- Accept Windows drive and UNC roots in project paths. SQLite cannot alter a CHECK constraint, so
-- the table is rebuilt. Foreign keys stay off while `project` is replaced so dropping it does not
-- cascade into `profile_project`, which references the table by name.
PRAGMA foreign_keys = OFF;
BEGIN IMMEDIATE;

CREATE TABLE project_host_paths (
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
) STRICT;

INSERT INTO project_host_paths (
    project_id,
    display_name,
    directory,
    mux_session_name,
    color,
    appearance_icon,
    appearance_color_override,
    created_at,
    paused_at,
    viewable_extensions,
    file_ignore_mode,
    upload_directory_kind,
    upload_directory,
    push_notifications_enabled,
    terminal_tab_title,
    terminal_layout_id
)
SELECT
    project_id,
    display_name,
    directory,
    mux_session_name,
    color,
    appearance_icon,
    appearance_color_override,
    created_at,
    paused_at,
    viewable_extensions,
    file_ignore_mode,
    upload_directory_kind,
    upload_directory,
    push_notifications_enabled,
    terminal_tab_title,
    terminal_layout_id
FROM project;

DROP TABLE project;
ALTER TABLE project_host_paths RENAME TO project;

COMMIT;
PRAGMA foreign_keys = ON;
