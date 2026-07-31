CREATE TABLE profile_project_without_icon_check (
    profile_project_id   INTEGER PRIMARY KEY,
    profile_id           INTEGER NOT NULL REFERENCES profile (profile_id) ON DELETE CASCADE,
    project_session_name TEXT NOT NULL,
    position             INTEGER NOT NULL CHECK (position >= 0),
    appearance_icon      TEXT NOT NULL DEFAULT 'folder-git-2',
    appearance_color     TEXT NOT NULL DEFAULT 'orange'
        CHECK (appearance_color IN (
            'orange',
            'pink',
            'red',
            'amber',
            'lime',
            'green',
            'teal',
            'cyan',
            'blue',
            'violet'
        )),
    UNIQUE (profile_id, position),
    UNIQUE (profile_id, project_session_name)
) STRICT;

INSERT INTO profile_project_without_icon_check (
    profile_project_id,
    profile_id,
    project_session_name,
    position,
    appearance_icon,
    appearance_color
)
SELECT
    profile_project_id,
    profile_id,
    project_session_name,
    position,
    appearance_icon,
    appearance_color
FROM profile_project;

DROP TABLE profile_project;
ALTER TABLE profile_project_without_icon_check RENAME TO profile_project;
