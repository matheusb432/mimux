-- The tasks module's tables: pwf's registry at its migration 8, with each table under the
-- module's `tasks_` prefix. pwf's own replication tables give way to the replica layer, whose
-- triggers below version every replicated row as a `tasks.*` record.

CREATE TABLE tasks_project_sources (
    id          INTEGER PRIMARY KEY,
    kind        TEXT NOT NULL CHECK (kind IN ('directory')),
    value       TEXT NOT NULL,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (kind, value)
) STRICT;

CREATE TABLE tasks_projects (
    id                 TEXT PRIMARY KEY CHECK (
        length(id) BETWEEN 2 AND 4
        AND id NOT GLOB '*[^A-Z]*'
    ),
    project_source_id  INTEGER REFERENCES tasks_project_sources(id),
    title              TEXT NOT NULL COLLATE NOCASE UNIQUE,
    tasks_kind         TEXT NOT NULL CHECK (tasks_kind IN ('directory')),
    tasks_path         TEXT NOT NULL,
    created_at         TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    paused_at          TEXT,
    obsidian_vault     TEXT CHECK (obsidian_vault IS NULL OR length(trim(obsidian_vault)) > 0),
    snapshot_enabled   INTEGER NOT NULL DEFAULT 0 CHECK (snapshot_enabled IN (0, 1)),
    last_task_number   INTEGER CHECK (last_task_number BETWEEN 0 AND 9999),
    landing_mode       TEXT NOT NULL DEFAULT 'off'
        CHECK (landing_mode IN ('off', 'builtin', 'command')),
    landing_command    TEXT CHECK (
        (landing_mode = 'command') = (landing_command IS NOT NULL)
        AND (landing_command IS NULL OR length(trim(landing_command)) > 0)
    ),
    UNIQUE (tasks_kind, tasks_path)
) STRICT;

CREATE TABLE tasks_task_changes (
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

CREATE TABLE tasks_task_requests (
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

CREATE TABLE tasks_task_groups (
    id          INTEGER PRIMARY KEY,
    project_id  TEXT NOT NULL REFERENCES tasks_projects (id) ON UPDATE CASCADE ON DELETE CASCADE,
    parent_id   INTEGER CHECK (parent_id IS NULL OR parent_id <> id),
    name        TEXT NOT NULL CHECK (
        length(name) BETWEEN 1 AND 59
        AND name NOT GLOB '*[^a-z0-9_]*'
        AND name NOT GLOB '_*'
        AND name NOT GLOB '*_'
        AND name NOT GLOB '*__*'
    ),
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (project_id, name),
    UNIQUE (project_id, id),
    FOREIGN KEY (project_id, parent_id) REFERENCES tasks_task_groups (project_id, id)
        ON UPDATE CASCADE
) STRICT;

CREATE TABLE tasks_task_group_members (
    project_id   TEXT NOT NULL REFERENCES tasks_projects (id) ON UPDATE CASCADE ON DELETE CASCADE,
    task_number  INTEGER NOT NULL CHECK (task_number BETWEEN 0 AND 9999),
    group_id     INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_number),
    FOREIGN KEY (project_id, group_id) REFERENCES tasks_task_groups (project_id, id)
        ON UPDATE CASCADE ON DELETE CASCADE
) STRICT;

CREATE TABLE tasks_task_fold_choices (
    project_id   TEXT NOT NULL REFERENCES tasks_projects (id) ON UPDATE CASCADE ON DELETE CASCADE,
    task_number  INTEGER NOT NULL CHECK (task_number BETWEEN 0 AND 9999),
    followup     INTEGER NOT NULL CHECK (followup IN (0, 1)),
    PRIMARY KEY (project_id, task_number)
) STRICT;

CREATE INDEX tasks_task_changes_by_recorded_at ON tasks_task_changes (recorded_at);
CREATE INDEX tasks_task_changes_by_task ON tasks_task_changes (task_id, seq);
CREATE INDEX tasks_task_group_members_by_group ON tasks_task_group_members (project_id, group_id);
CREATE INDEX tasks_task_groups_by_parent ON tasks_task_groups (project_id, parent_id);
CREATE INDEX tasks_task_requests_by_recorded_at ON tasks_task_requests (recorded_at);

CREATE VIEW tasks_active_projects AS
SELECT
    id,
    project_source_id,
    title,
    tasks_kind,
    tasks_path,
    created_at,
    obsidian_vault
FROM tasks_projects
WHERE paused_at IS NULL;

-- Capture. A project's row carries five records: its fields, its pause, its snapshot setting, its
-- landing, which is absent while off, and its task-number counter once allocated. A group is keyed
-- `<project ID>/<name>`, and a member or fold choice by its task's ID; a group's name is part of
-- its children's and members' values, so renaming one stamps them too.

CREATE TRIGGER tasks_projects_replica_insert AFTER INSERT ON tasks_projects
BEGIN
    INSERT INTO replica_touch (kind, key, deleted) VALUES
        ('tasks.project', NEW.id, 0),
        ('tasks.project_pause', NEW.id, 0),
        ('tasks.project_snapshot', NEW.id, 0);
    INSERT INTO replica_touch SELECT 'tasks.project_landing', NEW.id, 0
    WHERE NEW.landing_mode <> 'off';
    INSERT INTO replica_touch SELECT 'tasks.task_number', NEW.id, 0
    WHERE NEW.last_task_number IS NOT NULL;
END;

CREATE TRIGGER tasks_projects_replica_update AFTER UPDATE ON tasks_projects
BEGIN
    INSERT INTO replica_touch SELECT kind, OLD.id, 1 FROM (
        SELECT 'tasks.project' AS kind
        UNION ALL SELECT 'tasks.project_pause'
        UNION ALL SELECT 'tasks.project_snapshot'
        UNION ALL SELECT 'tasks.project_landing' WHERE OLD.landing_mode <> 'off'
        UNION ALL SELECT 'tasks.task_number' WHERE OLD.last_task_number IS NOT NULL
    ) WHERE OLD.id <> NEW.id;
    INSERT INTO replica_touch SELECT 'tasks.project', NEW.id, 0
    WHERE OLD.id <> NEW.id
        OR OLD.title IS NOT NEW.title
        OR OLD.project_source_id IS NOT NEW.project_source_id
        OR OLD.tasks_kind IS NOT NEW.tasks_kind
        OR OLD.tasks_path IS NOT NEW.tasks_path
        OR OLD.obsidian_vault IS NOT NEW.obsidian_vault
        OR OLD.created_at IS NOT NEW.created_at;
    INSERT INTO replica_touch SELECT 'tasks.project_pause', NEW.id, 0
    WHERE OLD.id <> NEW.id OR (OLD.paused_at IS NULL) <> (NEW.paused_at IS NULL);
    INSERT INTO replica_touch SELECT 'tasks.project_snapshot', NEW.id, 0
    WHERE OLD.id <> NEW.id OR OLD.snapshot_enabled <> NEW.snapshot_enabled;
    INSERT INTO replica_touch SELECT 'tasks.project_landing', NEW.id, NEW.landing_mode = 'off'
    WHERE (OLD.id <> NEW.id AND NEW.landing_mode <> 'off')
        OR (OLD.id = NEW.id AND (
            OLD.landing_mode <> NEW.landing_mode
            OR OLD.landing_command IS NOT NEW.landing_command
        ));
    INSERT INTO replica_touch SELECT 'tasks.task_number', NEW.id, 0
    WHERE NEW.last_task_number IS NOT NULL
        AND (OLD.id <> NEW.id OR OLD.last_task_number IS NOT NEW.last_task_number);
END;

CREATE TRIGGER tasks_projects_replica_delete AFTER DELETE ON tasks_projects
BEGIN
    INSERT INTO replica_touch (kind, key, deleted) VALUES
        ('tasks.project', OLD.id, 1),
        ('tasks.project_pause', OLD.id, 1),
        ('tasks.project_snapshot', OLD.id, 1);
    INSERT INTO replica_touch SELECT 'tasks.project_landing', OLD.id, 1
    WHERE OLD.landing_mode <> 'off';
    INSERT INTO replica_touch SELECT 'tasks.task_number', OLD.id, 1
    WHERE OLD.last_task_number IS NOT NULL;
END;

CREATE TRIGGER tasks_project_sources_replica_update AFTER UPDATE ON tasks_project_sources
WHEN OLD.kind IS NOT NEW.kind OR OLD.value IS NOT NEW.value
BEGIN
    INSERT INTO replica_touch SELECT 'tasks.project', id, 0 FROM tasks_projects
    WHERE project_source_id = NEW.id;
END;

CREATE TRIGGER tasks_task_groups_replica_insert AFTER INSERT ON tasks_task_groups
BEGIN
    INSERT INTO replica_touch VALUES ('tasks.task_group', NEW.project_id || '/' || NEW.name, 0);
END;

CREATE TRIGGER tasks_task_groups_replica_update AFTER UPDATE ON tasks_task_groups
BEGIN
    INSERT INTO replica_touch SELECT 'tasks.task_group', OLD.project_id || '/' || OLD.name, 1
    WHERE OLD.project_id <> NEW.project_id OR OLD.name <> NEW.name;
    INSERT INTO replica_touch SELECT 'tasks.task_group', NEW.project_id || '/' || NEW.name, 0
    WHERE OLD.project_id <> NEW.project_id
        OR OLD.name <> NEW.name
        OR OLD.parent_id IS NOT NEW.parent_id;
    INSERT INTO replica_touch
    SELECT 'tasks.task_group', child.project_id || '/' || child.name, 0
    FROM tasks_task_groups AS child
    WHERE child.parent_id = NEW.id AND OLD.name <> NEW.name;
    INSERT INTO replica_touch
    SELECT 'tasks.task_group_member', member.project_id || '-' || printf('%04d', member.task_number), 0
    FROM tasks_task_group_members AS member
    WHERE member.group_id = NEW.id AND OLD.name <> NEW.name;
END;

CREATE TRIGGER tasks_task_groups_replica_delete AFTER DELETE ON tasks_task_groups
BEGIN
    INSERT INTO replica_touch VALUES ('tasks.task_group', OLD.project_id || '/' || OLD.name, 1);
END;

CREATE TRIGGER tasks_task_group_members_replica_insert AFTER INSERT ON tasks_task_group_members
BEGIN
    INSERT INTO replica_touch VALUES (
        'tasks.task_group_member', NEW.project_id || '-' || printf('%04d', NEW.task_number), 0
    );
END;

CREATE TRIGGER tasks_task_group_members_replica_update AFTER UPDATE ON tasks_task_group_members
BEGIN
    INSERT INTO replica_touch
    SELECT 'tasks.task_group_member', OLD.project_id || '-' || printf('%04d', OLD.task_number), 1
    WHERE OLD.project_id <> NEW.project_id OR OLD.task_number <> NEW.task_number;
    INSERT INTO replica_touch VALUES (
        'tasks.task_group_member', NEW.project_id || '-' || printf('%04d', NEW.task_number), 0
    );
END;

CREATE TRIGGER tasks_task_group_members_replica_delete AFTER DELETE ON tasks_task_group_members
BEGIN
    INSERT INTO replica_touch VALUES (
        'tasks.task_group_member', OLD.project_id || '-' || printf('%04d', OLD.task_number), 1
    );
END;

CREATE TRIGGER tasks_task_fold_choices_replica_insert AFTER INSERT ON tasks_task_fold_choices
BEGIN
    INSERT INTO replica_touch VALUES (
        'tasks.task_fold_choice', NEW.project_id || '-' || printf('%04d', NEW.task_number), 0
    );
END;

CREATE TRIGGER tasks_task_fold_choices_replica_update AFTER UPDATE ON tasks_task_fold_choices
BEGIN
    INSERT INTO replica_touch
    SELECT 'tasks.task_fold_choice', OLD.project_id || '-' || printf('%04d', OLD.task_number), 1
    WHERE OLD.project_id <> NEW.project_id OR OLD.task_number <> NEW.task_number;
    INSERT INTO replica_touch VALUES (
        'tasks.task_fold_choice', NEW.project_id || '-' || printf('%04d', NEW.task_number), 0
    );
END;

CREATE TRIGGER tasks_task_fold_choices_replica_delete AFTER DELETE ON tasks_task_fold_choices
BEGIN
    INSERT INTO replica_touch VALUES (
        'tasks.task_fold_choice', OLD.project_id || '-' || printf('%04d', OLD.task_number), 1
    );
END;
