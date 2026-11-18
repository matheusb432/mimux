CREATE INDEX task_changes_by_recorded_at ON task_changes (recorded_at);

CREATE INDEX task_changes_by_task ON task_changes (task_id, seq);

CREATE INDEX task_group_members_by_group ON task_group_members (project_id, group_id);

CREATE INDEX task_groups_by_parent ON task_groups (project_id, parent_id);

CREATE INDEX task_requests_by_recorded_at ON task_requests (recorded_at);

CREATE TABLE project_sources (
    id          INTEGER PRIMARY KEY,
    kind        TEXT NOT NULL CHECK (kind IN ('directory')),
    value       TEXT NOT NULL,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (kind, value)
) STRICT;

CREATE TABLE projects (
    id                 TEXT PRIMARY KEY CHECK (
        length(id) BETWEEN 2 AND 4
        AND id NOT GLOB '*[^A-Z]*'
    ),
    project_source_id  INTEGER REFERENCES project_sources(id),
    title              TEXT NOT NULL COLLATE NOCASE UNIQUE,
    tasks_kind         TEXT NOT NULL CHECK (tasks_kind IN ('directory')),
    tasks_path         TEXT NOT NULL,
    created_at         TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    paused_at          TEXT,
    obsidian_vault     TEXT CHECK (obsidian_vault IS NULL OR length(trim(obsidian_vault)) > 0), snapshot_enabled INTEGER NOT NULL DEFAULT 0 CHECK (snapshot_enabled IN (0, 1)), last_task_number INTEGER
    CHECK (last_task_number BETWEEN 0 AND 9999), landing_mode TEXT NOT NULL DEFAULT 'off'
    CHECK (landing_mode IN ('off', 'builtin', 'command')), landing_command TEXT CHECK (
    (landing_mode = 'command') = (landing_command IS NOT NULL)
    AND (landing_command IS NULL OR length(trim(landing_command)) > 0)
),
    UNIQUE (tasks_kind, tasks_path)
) STRICT;

CREATE TABLE replica_clock (
    id                  INTEGER PRIMARY KEY CHECK (id = 1),
    reading             INTEGER NOT NULL CHECK (reading >= 0),
    baseline_recorded   INTEGER NOT NULL CHECK (baseline_recorded IN (0, 1))
) STRICT;

CREATE TABLE replica_entries (
    collection      TEXT NOT NULL CHECK (
        collection IN (
            'project', 'project_pause', 'project_snapshot', 'project_landing',
            'task_group', 'task_group_member', 'task_fold_choice'
        )
    ),
    resource_key    TEXT NOT NULL CHECK (length(resource_key) BETWEEN 1 AND 128),
    value           TEXT CHECK (value IS NULL OR json_valid(value)),
    version_clock   INTEGER NOT NULL CHECK (version_clock >= 0),
    version_origin  TEXT CHECK (length(version_origin) BETWEEN 1 AND 64),
    PRIMARY KEY (collection, resource_key)
) STRICT;

CREATE TABLE replica_peers (
    box_name         TEXT PRIMARY KEY CHECK (length(box_name) BETWEEN 1 AND 64),
    first_synced_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE TABLE sqlite_sequence(name,seq);

CREATE TABLE task_changes (
    seq          INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id      TEXT NOT NULL CHECK (length(task_id) BETWEEN 1 AND 64),
    kind         TEXT NOT NULL CHECK (kind IN ('created', 'updated', 'deleted')),
    status       TEXT CHECK (status IN ('active', 'backlog', 'done', 'cancelled')),
    revision     TEXT CHECK (
        length(revision) = 64
        AND revision NOT GLOB '*[^0-9a-f]*'
    ),
    origin       TEXT NOT NULL CHECK (origin IN ('request', 'file')),
    box_name     TEXT CHECK (length(box_name) BETWEEN 1 AND 64),
    request_id   TEXT CHECK (length(request_id) BETWEEN 1 AND 64),
    recorded_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    CHECK (kind <> 'deleted' OR revision IS NULL),
    CHECK (origin = 'request' OR (box_name IS NULL AND request_id IS NULL))
) STRICT;

CREATE TABLE task_fold_choices (
    project_id   TEXT NOT NULL REFERENCES projects (id) ON UPDATE CASCADE ON DELETE CASCADE,
    task_number  INTEGER NOT NULL CHECK (task_number BETWEEN 0 AND 9999),
    followup     INTEGER NOT NULL CHECK (followup IN (0, 1)),
    PRIMARY KEY (project_id, task_number)
) STRICT;

CREATE TABLE task_group_members (
    project_id   TEXT NOT NULL REFERENCES projects (id) ON UPDATE CASCADE ON DELETE CASCADE,
    task_number  INTEGER NOT NULL CHECK (task_number BETWEEN 0 AND 9999),
    group_id     INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_number),
    FOREIGN KEY (project_id, group_id) REFERENCES task_groups (project_id, id)
        ON UPDATE CASCADE ON DELETE CASCADE
) STRICT;

CREATE TABLE task_groups (
    id          INTEGER PRIMARY KEY,
    project_id  TEXT NOT NULL REFERENCES projects (id) ON UPDATE CASCADE ON DELETE CASCADE,
    parent_id   INTEGER CHECK (parent_id IS NULL OR parent_id <> id),
    name        TEXT NOT NULL CHECK (
        length(name) BETWEEN 1 AND 64
        AND name NOT GLOB '*[^a-z0-9_]*'
        AND name NOT GLOB '_*'
        AND name NOT GLOB '*_'
        AND name NOT GLOB '*__*'
    ),
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (project_id, name),
    UNIQUE (project_id, id),
    FOREIGN KEY (project_id, parent_id) REFERENCES task_groups (project_id, id)
        ON UPDATE CASCADE
) STRICT;

CREATE TABLE task_requests (
    request_id   TEXT PRIMARY KEY CHECK (length(request_id) BETWEEN 1 AND 64),
    fingerprint  TEXT NOT NULL CHECK (
        length(fingerprint) = 64
        AND fingerprint NOT GLOB '*[^0-9a-f]*'
    ),
    task_id      TEXT NOT NULL CHECK (length(task_id) BETWEEN 1 AND 64),
    task_title   TEXT NOT NULL,
    task_status  TEXT NOT NULL CHECK (task_status IN ('active', 'backlog', 'done', 'cancelled')),
    recorded_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;

CREATE VIEW active_projects AS
SELECT
    id,
    project_source_id,
    title,
    tasks_kind,
    tasks_path,
    created_at,
    obsidian_vault
FROM projects
WHERE paused_at IS NULL;
