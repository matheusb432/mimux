-- no-transaction
-- Core's project table becomes the one project list: the git module keeps only its settings for
-- each core project, keyed by project ID, and reads titles, directories, remotes, colors, groups
-- and pause from core through its project catalogue port. A git project is a core project with a
-- settings row; no foreign key crosses to core.
--
-- `git_legacy_projects` keeps what core needs to register, once, the projects this catalogue held
-- that core lacks: mimux-server's startup registration reads the table and empties it. Its
-- `source_value` is the directory as gtl stored it, and `groups_json` the project's groups as a
-- JSON array.
--
-- Foreign keys stay off while `git_recent_renders` is rebuilt without its reference to
-- `git_projects`, so dropping the old table does not cascade into the rows that reference it by
-- name.
PRAGMA foreign_keys = OFF;
BEGIN IMMEDIATE;

CREATE TABLE git_project_settings (
    project_id TEXT PRIMARY KEY
        CHECK (length(project_id) BETWEEN 2 AND 4 AND project_id NOT GLOB '*[^A-Z]*'),
    comparison_branch TEXT NOT NULL DEFAULT 'main'
        CHECK (
            length(comparison_branch) BETWEEN 1 AND 1024
            AND comparison_branch = trim(comparison_branch)
        ),
    favorite INTEGER NOT NULL DEFAULT 0 CHECK (favorite IN (0, 1)),
    excluded_from_push_all INTEGER NOT NULL DEFAULT 0 CHECK (excluded_from_push_all IN (0, 1)),
    -- The project's tag patterns as gtl's settings model them: an object whose `patterns` maps
    -- each pattern name to its template and whose optional `default` names one of them.
    tag_patterns_json TEXT
        CHECK (
            tag_patterns_json IS NULL
            OR (json_valid(tag_patterns_json) AND json_type(tag_patterns_json) = 'object')
        )
) STRICT;

INSERT INTO git_project_settings (project_id, comparison_branch, favorite)
SELECT id, comparison_branch, favorite FROM git_projects;

CREATE TABLE git_legacy_projects (
    id TEXT PRIMARY KEY
        CHECK (length(id) BETWEEN 2 AND 4 AND id NOT GLOB '*[^A-Z]*'),
    title TEXT NOT NULL,
    source_value TEXT NOT NULL,
    git_remote TEXT,
    color TEXT,
    export_include_in_all INTEGER CHECK (export_include_in_all IS NULL OR export_include_in_all IN (0, 1)),
    groups_json TEXT NOT NULL DEFAULT '[]'
        CHECK (json_valid(groups_json) AND json_type(groups_json) = 'array'),
    created_at TEXT NOT NULL,
    paused_at TEXT,
    unmanaged_at TEXT
) STRICT;

INSERT INTO git_legacy_projects (
    id, title, source_value, git_remote, color, export_include_in_all, groups_json, created_at,
    paused_at, unmanaged_at
)
SELECT
    project.id,
    project.title,
    source.source_value,
    project.git_remote,
    project.color,
    project.export_include_in_all,
    (
        SELECT json_group_array(group_name) FROM (
            SELECT group_name FROM git_project_groups
            WHERE project_id = project.id ORDER BY group_name
        )
    ),
    project.created_at,
    project.paused_at,
    project.unmanaged_at
FROM git_projects AS project
JOIN git_project_sources AS source USING (source_id);

-- Each project's status keeps the directory it was read from, so a moved project reads again.
CREATE TABLE git_project_status_index_rebuilt (
    project_id TEXT PRIMARY KEY
        REFERENCES git_project_settings (project_id) ON DELETE CASCADE,
    source_value TEXT NOT NULL,
    comparison_branch TEXT NOT NULL,
    branch TEXT,
    commits_ahead INTEGER CHECK (commits_ahead >= 0),
    tracked_changes INTEGER CHECK (tracked_changes IN (0, 1)),
    untracked_changes INTEGER CHECK (untracked_changes IN (0, 1)),
    checked_at INTEGER NOT NULL
) STRICT;

INSERT INTO git_project_status_index_rebuilt (
    project_id, source_value, comparison_branch, branch, commits_ahead, tracked_changes,
    untracked_changes, checked_at
)
SELECT
    status.project_id, source.source_value, status.comparison_branch, status.branch,
    status.commits_ahead, status.tracked_changes, status.untracked_changes, status.checked_at
FROM git_project_status_index AS status
JOIN git_project_sources AS source USING (source_id);

DROP TABLE git_project_status_index;
ALTER TABLE git_project_status_index_rebuilt RENAME TO git_project_status_index;

CREATE TABLE git_recent_renders_rebuilt (
    id              INTEGER PRIMARY KEY,
    source_id       INTEGER NOT NULL REFERENCES git_render_sources (id),
    operation_id    INTEGER NOT NULL REFERENCES git_render_operations (id),
    target_id       INTEGER REFERENCES git_render_targets (id),
    argument        TEXT,
    pinned_base     TEXT,
    pinned_head     TEXT,
    recipe_name     TEXT,
    repo_name       TEXT NOT NULL,
    range_label     TEXT,
    commit_count    INTEGER,
    merge_branch    TEXT,
    merge_upstream  TEXT,
    rendered_at     TEXT NOT NULL,
    -- The core project whose directory the render read, kept when the project leaves.
    project_id      TEXT
        CHECK (project_id IS NULL OR (length(project_id) BETWEEN 2 AND 4 AND project_id NOT GLOB '*[^A-Z]*')),
    render_status   TEXT NOT NULL DEFAULT 'success'
        CHECK (render_status IN ('pending', 'success', 'error')),
    comparison_name TEXT
        CHECK (comparison_name IS NULL OR length(trim(comparison_name)) > 0),
    CHECK ((pinned_base IS NULL) = (pinned_head IS NULL)),
    -- Only the diff operation (seeded id 1) takes a target.
    CHECK ((operation_id = 1) = (target_id IS NOT NULL)),
    -- Only a successful render knows its Git range and label parts.
    CHECK ((render_status = 'success') = (range_label IS NOT NULL)),
    CHECK (render_status = 'success' OR (commit_count IS NULL AND merge_branch IS NULL)),
    -- Unpushed diffs (seeded target id 1) label their commit count.
    CHECK (commit_count IS NULL OR (commit_count >= 0 AND target_id = 1)),
    -- Merge diffs (seeded operation id 2 or target id 4) label both merged heads.
    CHECK ((merge_branch IS NULL) = (merge_upstream IS NULL)),
    CHECK (merge_branch IS NULL OR (
        (operation_id = 2 OR target_id = 4)
        AND length(trim(merge_branch)) > 0
        AND length(trim(merge_upstream)) > 0
    ))
) STRICT;

INSERT INTO git_recent_renders_rebuilt SELECT * FROM git_recent_renders;

DROP TABLE git_recent_renders;
ALTER TABLE git_recent_renders_rebuilt RENAME TO git_recent_renders;

CREATE UNIQUE INDEX git_recent_renders_fingerprint_idx
ON git_recent_renders (
    source_id,
    repo_name,
    coalesce(pinned_base, X''),
    coalesce(pinned_head, X'')
)
WHERE render_status = 'success';

CREATE INDEX git_recent_renders_project_id_idx ON git_recent_renders (project_id, id DESC);

CREATE INDEX git_recent_renders_repo_name_idx ON git_recent_renders (repo_name);

DROP VIEW git_active_projects;
DROP TABLE git_project_groups;
DROP TABLE git_projects;
DROP TABLE git_project_sources;

-- One row once the module moved the `[[projects]]` entries of gtl's config.toml into
-- `git_project_settings`.
CREATE TABLE git_project_settings_config_imports (
    imported_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    entries INTEGER NOT NULL CHECK (entries >= 0)
) STRICT;

-- Capture: each settings row is one `git.project_settings` record keyed by its project ID.
CREATE TRIGGER git_project_settings_replica_insert AFTER INSERT ON git_project_settings
BEGIN
    INSERT INTO replica_touch (kind, key, deleted)
    VALUES ('git.project_settings', NEW.project_id, 0);
END;

CREATE TRIGGER git_project_settings_replica_update AFTER UPDATE ON git_project_settings
BEGIN
    INSERT INTO replica_touch SELECT 'git.project_settings', OLD.project_id, 1
    WHERE OLD.project_id <> NEW.project_id;
    INSERT INTO replica_touch (kind, key, deleted)
    VALUES ('git.project_settings', NEW.project_id, 0);
END;

CREATE TRIGGER git_project_settings_replica_delete AFTER DELETE ON git_project_settings
BEGIN
    INSERT INTO replica_touch (kind, key, deleted)
    VALUES ('git.project_settings', OLD.project_id, 1);
END;

COMMIT;
PRAGMA foreign_keys = ON;
