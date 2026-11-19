-- Core's `project` becomes the one project list: it owns each project's title, directory, pause,
-- and creation time, and the tasks module reads them through its project catalogue port. The
-- module keeps only its own settings, keyed by project ID; no foreign key crosses into core.
--
-- `tasks_legacy_projects` keeps what core needs to register the projects it lacks: each row's
-- title, its source directory as stored (`~/...` or absolute, NULL when it had none), its task
-- directory, which core takes for a project without a source, and its creation and pause times.
-- mimux-server's startup registration reads the table and empties it.
--
-- The groups, members, and fold choices are rebuilt to reference the settings table, and
-- `tasks.project_pause` retires with the pause it carried.

CREATE TABLE tasks_project_settings (
    project_id        TEXT PRIMARY KEY CHECK (
        length(project_id) BETWEEN 2 AND 4
        AND project_id NOT GLOB '*[^A-Z]*'
    ),
    tasks_kind        TEXT NOT NULL CHECK (tasks_kind IN ('directory')),
    tasks_path        TEXT NOT NULL,
    obsidian_vault    TEXT CHECK (obsidian_vault IS NULL OR length(trim(obsidian_vault)) > 0),
    snapshot_enabled  INTEGER NOT NULL DEFAULT 0 CHECK (snapshot_enabled IN (0, 1)),
    last_task_number  INTEGER CHECK (last_task_number BETWEEN 0 AND 9999),
    landing_mode      TEXT NOT NULL DEFAULT 'off'
        CHECK (landing_mode IN ('off', 'builtin', 'command')),
    landing_command   TEXT CHECK (
        (landing_mode = 'command') = (landing_command IS NOT NULL)
        AND (landing_command IS NULL OR length(trim(landing_command)) > 0)
    ),
    UNIQUE (tasks_kind, tasks_path)
) STRICT;

INSERT INTO tasks_project_settings (
    project_id, tasks_kind, tasks_path, obsidian_vault, snapshot_enabled, last_task_number,
    landing_mode, landing_command
)
SELECT
    id, tasks_kind, tasks_path, obsidian_vault, snapshot_enabled, last_task_number, landing_mode,
    landing_command
FROM tasks_projects;

CREATE TABLE tasks_legacy_projects (
    project_id        TEXT PRIMARY KEY CHECK (
        length(project_id) BETWEEN 2 AND 4
        AND project_id NOT GLOB '*[^A-Z]*'
    ),
    title             TEXT NOT NULL,
    source_directory  TEXT,
    tasks_path        TEXT NOT NULL,
    created_at        TEXT NOT NULL,
    paused_at         TEXT
) STRICT;

INSERT INTO tasks_legacy_projects (
    project_id, title, source_directory, tasks_path, created_at, paused_at
)
SELECT project.id, project.title, source.value, project.tasks_path, project.created_at,
    project.paused_at
FROM tasks_projects AS project
LEFT JOIN tasks_project_sources AS source ON source.id = project.project_source_id;

CREATE TABLE tasks_task_groups_next (
    id          INTEGER PRIMARY KEY,
    project_id  TEXT NOT NULL REFERENCES tasks_project_settings (project_id)
        ON UPDATE CASCADE ON DELETE CASCADE,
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
    FOREIGN KEY (project_id, parent_id) REFERENCES tasks_task_groups_next (project_id, id)
        ON UPDATE CASCADE
) STRICT;

CREATE TABLE tasks_task_group_members_next (
    project_id   TEXT NOT NULL REFERENCES tasks_project_settings (project_id)
        ON UPDATE CASCADE ON DELETE CASCADE,
    task_number  INTEGER NOT NULL CHECK (task_number BETWEEN 0 AND 9999),
    group_id     INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_number),
    FOREIGN KEY (project_id, group_id) REFERENCES tasks_task_groups_next (project_id, id)
        ON UPDATE CASCADE ON DELETE CASCADE
) STRICT;

CREATE TABLE tasks_task_fold_choices_next (
    project_id   TEXT NOT NULL REFERENCES tasks_project_settings (project_id)
        ON UPDATE CASCADE ON DELETE CASCADE,
    task_number  INTEGER NOT NULL CHECK (task_number BETWEEN 0 AND 9999),
    followup     INTEGER NOT NULL CHECK (followup IN (0, 1)),
    PRIMARY KEY (project_id, task_number)
) STRICT;

-- Parents before children, so each copied row's parent is already present.
INSERT INTO tasks_task_groups_next (id, project_id, parent_id, name, created_at)
WITH RECURSIVE ordered (id, depth) AS (
    SELECT id, 0 FROM tasks_task_groups WHERE parent_id IS NULL
    UNION ALL
    SELECT child.id, ordered.depth + 1
    FROM tasks_task_groups AS child
    JOIN ordered ON child.parent_id = ordered.id
)
SELECT task_group.id, task_group.project_id, task_group.parent_id, task_group.name,
    task_group.created_at
FROM tasks_task_groups AS task_group
JOIN ordered ON ordered.id = task_group.id
ORDER BY ordered.depth, task_group.id;

INSERT INTO tasks_task_group_members_next (project_id, task_number, group_id)
SELECT project_id, task_number, group_id FROM tasks_task_group_members;

INSERT INTO tasks_task_fold_choices_next (project_id, task_number, followup)
SELECT project_id, task_number, followup FROM tasks_task_fold_choices;

DROP VIEW tasks_active_projects;
DROP TABLE tasks_task_fold_choices;
DROP TABLE tasks_task_group_members;
DROP TABLE tasks_task_groups;
DROP TABLE tasks_projects;
DROP TABLE tasks_project_sources;

ALTER TABLE tasks_task_groups_next RENAME TO tasks_task_groups;
ALTER TABLE tasks_task_group_members_next RENAME TO tasks_task_group_members;
ALTER TABLE tasks_task_fold_choices_next RENAME TO tasks_task_fold_choices;

CREATE INDEX tasks_task_group_members_by_group ON tasks_task_group_members (project_id, group_id);
CREATE INDEX tasks_task_groups_by_parent ON tasks_task_groups (project_id, parent_id);

DELETE FROM replica_record WHERE kind = 'tasks.project_pause';
DELETE FROM replica_parked WHERE kind = 'tasks.project_pause';

-- Capture. A project's settings row carries four records: its task location, its snapshot
-- setting, its landing, which is absent while off, and its task-number counter once allocated. A
-- group is keyed `<project ID>/<name>`, and a member or fold choice by its task's ID; a group's
-- name is part of its children's and members' values, so renaming one stamps them too.

CREATE TRIGGER tasks_project_settings_replica_insert AFTER INSERT ON tasks_project_settings
BEGIN
    INSERT INTO replica_touch (kind, key, deleted) VALUES
        ('tasks.project', NEW.project_id, 0),
        ('tasks.project_snapshot', NEW.project_id, 0);
    INSERT INTO replica_touch SELECT 'tasks.project_landing', NEW.project_id, 0
    WHERE NEW.landing_mode <> 'off';
    INSERT INTO replica_touch SELECT 'tasks.task_number', NEW.project_id, 0
    WHERE NEW.last_task_number IS NOT NULL;
END;

CREATE TRIGGER tasks_project_settings_replica_update AFTER UPDATE ON tasks_project_settings
BEGIN
    INSERT INTO replica_touch SELECT kind, OLD.project_id, 1 FROM (
        SELECT 'tasks.project' AS kind
        UNION ALL SELECT 'tasks.project_snapshot'
        UNION ALL SELECT 'tasks.project_landing' WHERE OLD.landing_mode <> 'off'
        UNION ALL SELECT 'tasks.task_number' WHERE OLD.last_task_number IS NOT NULL
    ) WHERE OLD.project_id <> NEW.project_id;
    INSERT INTO replica_touch SELECT 'tasks.project', NEW.project_id, 0
    WHERE OLD.project_id <> NEW.project_id
        OR OLD.tasks_kind IS NOT NEW.tasks_kind
        OR OLD.tasks_path IS NOT NEW.tasks_path
        OR OLD.obsidian_vault IS NOT NEW.obsidian_vault;
    INSERT INTO replica_touch SELECT 'tasks.project_snapshot', NEW.project_id, 0
    WHERE OLD.project_id <> NEW.project_id OR OLD.snapshot_enabled <> NEW.snapshot_enabled;
    INSERT INTO replica_touch SELECT 'tasks.project_landing', NEW.project_id, NEW.landing_mode = 'off'
    WHERE (OLD.project_id <> NEW.project_id AND NEW.landing_mode <> 'off')
        OR (OLD.project_id = NEW.project_id AND (
            OLD.landing_mode <> NEW.landing_mode
            OR OLD.landing_command IS NOT NEW.landing_command
        ));
    INSERT INTO replica_touch SELECT 'tasks.task_number', NEW.project_id, 0
    WHERE NEW.last_task_number IS NOT NULL
        AND (OLD.project_id <> NEW.project_id OR OLD.last_task_number IS NOT NEW.last_task_number);
END;

CREATE TRIGGER tasks_project_settings_replica_delete AFTER DELETE ON tasks_project_settings
BEGIN
    INSERT INTO replica_touch (kind, key, deleted) VALUES
        ('tasks.project', OLD.project_id, 1),
        ('tasks.project_snapshot', OLD.project_id, 1);
    INSERT INTO replica_touch SELECT 'tasks.project_landing', OLD.project_id, 1
    WHERE OLD.landing_mode <> 'off';
    INSERT INTO replica_touch SELECT 'tasks.task_number', OLD.project_id, 1
    WHERE OLD.last_task_number IS NOT NULL;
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
