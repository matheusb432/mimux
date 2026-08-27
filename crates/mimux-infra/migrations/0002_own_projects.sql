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
) STRICT;

DROP TABLE profile_project;
DROP TABLE project_appearance;

CREATE TABLE profile_project (
    profile_project_id INTEGER PRIMARY KEY,
    profile_id         INTEGER NOT NULL REFERENCES profile (profile_id) ON DELETE CASCADE,
    project_id         TEXT NOT NULL REFERENCES project (project_id) ON DELETE CASCADE,
    position           INTEGER CHECK (position IS NULL OR position >= 0),
    UNIQUE (profile_id, position),
    UNIQUE (profile_id, project_id)
) STRICT;
