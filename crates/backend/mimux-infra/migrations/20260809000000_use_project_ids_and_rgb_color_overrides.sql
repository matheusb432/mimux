CREATE TABLE profile_project_with_project_ids (
    profile_project_id INTEGER PRIMARY KEY,
    profile_id         INTEGER NOT NULL REFERENCES profile (profile_id) ON DELETE CASCADE,
    project_id         TEXT NOT NULL
        CHECK (
            length(project_id) BETWEEN 2 AND 4
            AND project_id = upper(project_id)
            AND project_id NOT GLOB '*[^A-Z]*'
        ),
    position           INTEGER NOT NULL CHECK (position >= 0),
    appearance_icon    TEXT NOT NULL DEFAULT 'folder-git-2',
    appearance_color   TEXT
        CHECK (
            appearance_color IS NULL
            OR (
                length(appearance_color) = 7
                AND substr(appearance_color, 1, 1) = '#'
                AND appearance_color = lower(appearance_color)
                AND substr(appearance_color, 2) NOT GLOB '*[^0-9a-f]*'
            )
        ),
    UNIQUE (profile_id, position),
    UNIQUE (profile_id, project_id)
) STRICT;

WITH valid_project_ids AS (
    SELECT
        profile_project_id,
        profile_id,
        upper(project_session_name) AS project_id,
        position,
        appearance_icon,
        appearance_color,
        row_number() OVER (
            PARTITION BY profile_id, upper(project_session_name)
            ORDER BY position, profile_project_id
        ) AS identity_rank
    FROM profile_project
    WHERE
        length(project_session_name) BETWEEN 2 AND 4
        AND upper(project_session_name) NOT GLOB '*[^A-Z]*'
), ordered_project_ids AS (
    SELECT
        profile_project_id,
        profile_id,
        project_id,
        row_number() OVER (
            PARTITION BY profile_id
            ORDER BY position, profile_project_id
        ) - 1 AS position,
        appearance_icon,
        appearance_color
    FROM valid_project_ids
    WHERE identity_rank = 1
)
INSERT INTO profile_project_with_project_ids (
    profile_project_id,
    profile_id,
    project_id,
    position,
    appearance_icon,
    appearance_color
)
SELECT
    profile_project_id,
    profile_id,
    project_id,
    position,
    appearance_icon,
    CASE appearance_color
        WHEN 'orange' THEN '#f47700'
        WHEN 'pink' THEN '#ef72a8'
        WHEN 'red' THEN '#ef625c'
        WHEN 'amber' THEN '#e6a23c'
        WHEN 'lime' THEN '#9ac53f'
        WHEN 'green' THEN '#49ae68'
        WHEN 'teal' THEN '#39a89f'
        WHEN 'cyan' THEN '#47b7cf'
        WHEN 'blue' THEN '#628ee8'
        WHEN 'violet' THEN '#9a7be8'
    END
FROM ordered_project_ids;

DROP TABLE profile_project;
ALTER TABLE profile_project_with_project_ids RENAME TO profile_project;
