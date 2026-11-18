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

CREATE INDEX task_groups_by_parent ON task_groups (project_id, parent_id);

CREATE TABLE task_group_members (
    project_id   TEXT NOT NULL REFERENCES projects (id) ON UPDATE CASCADE ON DELETE CASCADE,
    task_number  INTEGER NOT NULL CHECK (task_number BETWEEN 0 AND 9999),
    group_id     INTEGER NOT NULL,
    PRIMARY KEY (project_id, task_number),
    FOREIGN KEY (project_id, group_id) REFERENCES task_groups (project_id, id)
        ON UPDATE CASCADE ON DELETE CASCADE
) STRICT;

CREATE INDEX task_group_members_by_group ON task_group_members (project_id, group_id);

CREATE TABLE task_fold_choices (
    project_id   TEXT NOT NULL REFERENCES projects (id) ON UPDATE CASCADE ON DELETE CASCADE,
    task_number  INTEGER NOT NULL CHECK (task_number BETWEEN 0 AND 9999),
    followup     INTEGER NOT NULL CHECK (followup IN (0, 1)),
    PRIMARY KEY (project_id, task_number)
) STRICT;
