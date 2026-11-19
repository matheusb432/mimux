-- Core's projects carry arca's catalogue fields, so they are the one project list: where a project's
-- repository lives, whether it is personal or work, its groups, whether full exports include it,
-- how its pause was selected, and when it left management.
--
-- `paused_by` is 'id' when a pause selected the project by its ID, which only a resume by ID ends,
-- or 'affiliation' when a pause by affiliation selected it, and NULL exactly when the project is
-- not paused. Every project paused before this column existed was paused by its ID. ADD COLUMN
-- checks its constraints against every existing row, so paused rows are unpaused while the column
-- is added and get their pause back afterwards.
CREATE TEMP TABLE paused_project AS
SELECT project_id, paused_at FROM project WHERE paused_at IS NOT NULL;

UPDATE project SET paused_at = NULL WHERE paused_at IS NOT NULL;

ALTER TABLE project ADD COLUMN paused_by TEXT
    CHECK (paused_by IN ('id', 'affiliation'))
    CHECK ((paused_by IS NULL) = (paused_at IS NULL));

UPDATE project
SET
    paused_at = (
        SELECT paused_project.paused_at FROM paused_project
        WHERE paused_project.project_id = project.project_id
    ),
    paused_by = 'id'
WHERE project_id IN (SELECT project_id FROM paused_project);

DROP TABLE paused_project;

ALTER TABLE project ADD COLUMN git_remote TEXT
    CHECK (git_remote IS NULL OR (git_remote = trim(git_remote) AND length(git_remote) > 0));

ALTER TABLE project ADD COLUMN affiliation TEXT NOT NULL DEFAULT 'personal'
    CHECK (affiliation IN ('personal', 'work'));

ALTER TABLE project ADD COLUMN include_in_full_export INTEGER NOT NULL DEFAULT 1
    CHECK (include_in_full_export IN (0, 1));

-- An unmanaged project is hidden wherever a paused one is; its pause stays independent of it.
ALTER TABLE project ADD COLUMN unmanaged_at TEXT
    CHECK (strftime('%Y-%m-%dT%H:%M:%fZ', unmanaged_at) IS unmanaged_at);

-- A project's groups, a set the project model bounds.
CREATE TABLE project_group (
    project_id TEXT NOT NULL
        REFERENCES project (project_id) ON DELETE CASCADE ON UPDATE CASCADE,
    group_name TEXT NOT NULL
        CHECK (group_name = trim(group_name) AND length(group_name) > 0),
    PRIMARY KEY (project_id, group_name)
) STRICT;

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

-- Project records now carry these fields, which a project record parked from an older stream
-- lacks, so those are dropped and every peer sends its records again.
DELETE FROM replica_parked WHERE kind = 'core.project';
UPDATE replica_peer SET sync_rev = 0;
