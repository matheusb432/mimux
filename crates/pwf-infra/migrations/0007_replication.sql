CREATE TABLE replica_entries (
    collection      TEXT NOT NULL CHECK (
        collection IN (
            'project', 'project_pause', 'project_snapshot',
            'task_group', 'task_group_member', 'task_fold_choice'
        )
    ),
    resource_key    TEXT NOT NULL CHECK (length(resource_key) BETWEEN 1 AND 128),
    value           TEXT CHECK (value IS NULL OR json_valid(value)),
    version_clock   INTEGER NOT NULL CHECK (version_clock >= 0),
    version_origin  TEXT CHECK (length(version_origin) BETWEEN 1 AND 64),
    PRIMARY KEY (collection, resource_key)
) STRICT;

CREATE TABLE replica_clock (
    id                  INTEGER PRIMARY KEY CHECK (id = 1),
    reading             INTEGER NOT NULL CHECK (reading >= 0),
    baseline_recorded   INTEGER NOT NULL CHECK (baseline_recorded IN (0, 1))
) STRICT;

INSERT INTO replica_clock (id, reading, baseline_recorded) VALUES (1, 0, 0);

CREATE TABLE replica_peers (
    box_name         TEXT PRIMARY KEY CHECK (length(box_name) BETWEEN 1 AND 64),
    first_synced_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
) STRICT;
