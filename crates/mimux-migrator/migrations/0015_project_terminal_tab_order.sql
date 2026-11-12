CREATE TABLE project_terminal_tab_ordered (
    project_id   TEXT NOT NULL REFERENCES project (project_id) ON DELETE CASCADE,
    host         TEXT CHECK (host IS NULL OR length(host) BETWEEN 1 AND 253),
    session_name TEXT NOT NULL,
    position     INTEGER NOT NULL CHECK (position >= 0),
    UNIQUE (project_id, position)
) STRICT;

-- Keep the order clients showed before positions existed: this machine's tabs first, then each
-- host's by name, each by session index, so `base-2` stays before `base-10`.
INSERT INTO project_terminal_tab_ordered (project_id, host, session_name, position)
SELECT
    tab.project_id,
    tab.host,
    tab.session_name,
    row_number() OVER (
        PARTITION BY tab.project_id
        ORDER BY tab.host IS NOT NULL,
                 tab.host,
                 CASE
                     WHEN tab.session_name = project.mux_session_name THEN 0
                     ELSE CAST(substr(tab.session_name, length(project.mux_session_name) + 2) AS INTEGER)
                 END,
                 tab.session_name
    ) - 1
FROM project_terminal_tab AS tab
JOIN project ON project.project_id = tab.project_id;

DROP TABLE project_terminal_tab;
ALTER TABLE project_terminal_tab_ordered RENAME TO project_terminal_tab;

CREATE UNIQUE INDEX project_terminal_tab_session
    ON project_terminal_tab (ifnull(host, ''), session_name);
