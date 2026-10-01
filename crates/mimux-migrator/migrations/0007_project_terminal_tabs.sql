CREATE TABLE project_terminal_tab (
    project_id   TEXT NOT NULL REFERENCES project (project_id) ON DELETE CASCADE,
    session_name TEXT PRIMARY KEY NOT NULL
) STRICT;

INSERT INTO project_terminal_tab (project_id, session_name)
SELECT project_id, session_name
FROM (
    SELECT
        old.project_id,
        old.session_name,
        row_number() OVER (
            PARTITION BY old.session_name
            ORDER BY (old.session_name = project.mux_session_name) DESC,
                     old.profile_id,
                     old.project_id
        ) AS ownership_rank
    FROM profile_terminal_tab AS old
    JOIN project ON project.project_id = old.project_id
)
WHERE ownership_rank = 1;

-- A union of previously separate profile tabs can exceed the existing 16-tab browser limit.
-- Drop the tabs that fall outside any member profile's ordered capacity.
DELETE FROM project_terminal_tab
WHERE session_name IN (
    SELECT session_name
    FROM (
        SELECT
            project_terminal_tab.session_name,
            row_number() OVER (
                PARTITION BY profile_project.profile_id
                ORDER BY profile_project.position,
                         CASE
                             WHEN project_terminal_tab.session_name = project.mux_session_name THEN 0
                             WHEN project_terminal_tab.session_name = project.mux_session_name || '-1' THEN 1
                             ELSE 2
                         END
            ) AS profile_tab_rank
        FROM project_terminal_tab
        JOIN profile_project
          ON profile_project.project_id = project_terminal_tab.project_id
        JOIN project ON project.project_id = project_terminal_tab.project_id
        WHERE profile_project.position IS NOT NULL
          AND project.paused_at IS NULL
    )
    WHERE profile_tab_rank > 16
);

DROP TABLE profile_terminal_tab;
