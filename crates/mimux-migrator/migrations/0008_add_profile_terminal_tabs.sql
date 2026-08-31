CREATE TABLE profile_terminal_tab (
    profile_id   INTEGER NOT NULL,
    project_id   TEXT NOT NULL,
    session_name TEXT NOT NULL,
    PRIMARY KEY (profile_id, session_name),
    FOREIGN KEY (profile_id, project_id)
        REFERENCES profile_project (profile_id, project_id) ON DELETE CASCADE
) STRICT;
