-- A missing row inherits this box's default. Overrides stay local to this database.
CREATE TABLE git_project_box_sync (
    project_id TEXT PRIMARY KEY REFERENCES git_project_settings(project_id) ON DELETE CASCADE,
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1))
) STRICT;

INSERT INTO git_project_box_sync (project_id, enabled)
SELECT project_id, 1 AS enabled FROM git_project_settings;
