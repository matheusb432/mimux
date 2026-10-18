CREATE TABLE project_terminal_tab_remote (
    project_id   TEXT NOT NULL REFERENCES project (project_id) ON DELETE CASCADE,
    host         TEXT CHECK (host IS NULL OR length(host) BETWEEN 1 AND 253),
    session_name TEXT NOT NULL
) STRICT;

INSERT INTO project_terminal_tab_remote (project_id, host, session_name)
SELECT project_id, NULL, session_name
FROM project_terminal_tab;

DROP TABLE project_terminal_tab;
ALTER TABLE project_terminal_tab_remote RENAME TO project_terminal_tab;

CREATE UNIQUE INDEX project_terminal_tab_session
    ON project_terminal_tab (ifnull(host, ''), session_name);
