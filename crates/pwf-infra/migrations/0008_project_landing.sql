ALTER TABLE projects ADD COLUMN landing_mode TEXT NOT NULL DEFAULT 'off'
    CHECK (landing_mode IN ('off', 'builtin', 'command'));

ALTER TABLE projects ADD COLUMN landing_command TEXT CHECK (
    (landing_mode = 'command') = (landing_command IS NOT NULL)
    AND (landing_command IS NULL OR length(trim(landing_command)) > 0)
);

ALTER TABLE replica_entries RENAME TO replica_entries_before_landing;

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

INSERT INTO replica_entries (collection, resource_key, value, version_clock, version_origin)
SELECT collection, resource_key, value, version_clock, version_origin
FROM replica_entries_before_landing;

DROP TABLE replica_entries_before_landing;
