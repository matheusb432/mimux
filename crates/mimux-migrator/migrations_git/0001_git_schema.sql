-- The git module's tables: gtl-server's schema at its frozen release (user_version 28), each name
-- prefixed with `git_`. Column order matches the release's, so its rows copy across by name.

CREATE TABLE git_render_operations (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
) STRICT;

INSERT INTO git_render_operations (id, name) VALUES
    (1, 'diff'),
    (2, 'merge_diff'),
    (3, 'text');

CREATE TABLE git_render_targets (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
) STRICT;

INSERT INTO git_render_targets (id, name) VALUES
    (1, 'unpushed'),
    (2, 'base'),
    (3, 'range'),
    (4, 'merge'),
    (5, 'last'),
    (6, 'commit');

CREATE TABLE git_project_sources (
    [source_id] INTEGER PRIMARY KEY,
    [source_kind] TEXT NOT NULL,
    [source_value] TEXT NOT NULL,
    UNIQUE ([source_kind], [source_value]),
    CHECK ([source_kind] = 'directory')
) STRICT;

CREATE TABLE git_projects (
    [id] TEXT PRIMARY KEY
        CHECK (length([id]) BETWEEN 2 AND 4 AND [id] NOT GLOB '*[^A-Z]*'),
    [source_id] INTEGER NOT NULL UNIQUE
        REFERENCES git_project_sources ([source_id]),
    [title] TEXT NOT NULL COLLATE NOCASE UNIQUE
        CHECK ([title] = trim([title]) AND length([title]) > 0),
    [git_remote] TEXT
        CHECK ([git_remote] IS NULL OR ([git_remote] = trim([git_remote]) AND length([git_remote]) > 0)),
    [color] TEXT
        CHECK (
            [color] IS NULL
            OR (
                length([color]) = 7
                AND substr([color], 1, 1) = '#'
                AND substr([color], 2) NOT GLOB '*[^0-9a-f]*'
            )
        ),
    [export_include_in_all] INTEGER
        CHECK (
            [export_include_in_all] IS NULL
            OR [export_include_in_all] IN (0, 1)
        ),
    [created_at] TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        CHECK (strftime('%Y-%m-%dT%H:%M:%fZ', [created_at]) IS [created_at]),
    [paused_at] TEXT
        CHECK (strftime('%Y-%m-%dT%H:%M:%fZ', [paused_at]) IS [paused_at]),
    [unmanaged_at] TEXT
        CHECK (strftime('%Y-%m-%dT%H:%M:%fZ', [unmanaged_at]) IS [unmanaged_at]),
    [comparison_branch] TEXT NOT NULL DEFAULT 'main'
        CHECK (length([comparison_branch]) BETWEEN 1 AND 1024 AND [comparison_branch] = trim([comparison_branch])),
    [favorite] INTEGER NOT NULL DEFAULT 0 CHECK ([favorite] IN (0, 1))
) STRICT;

CREATE VIEW git_active_projects AS
SELECT
    git_projects.[id],
    git_projects.[title],
    git_project_sources.[source_kind],
    git_project_sources.[source_value],
    git_projects.[git_remote],
    git_projects.[color],
    git_projects.[created_at]
FROM git_projects
JOIN git_project_sources USING ([source_id])
WHERE git_projects.[paused_at] IS NULL
  AND git_projects.[unmanaged_at] IS NULL;

CREATE TABLE git_project_groups (
    [project_id] TEXT NOT NULL
        REFERENCES git_projects ([id]) ON DELETE CASCADE,
    [group_name] TEXT NOT NULL
        CHECK ([group_name] = trim([group_name]) AND length([group_name]) > 0),
    PRIMARY KEY ([project_id], [group_name])
) STRICT;

CREATE TABLE git_project_status_index (
    project_id TEXT PRIMARY KEY REFERENCES git_projects (id) ON DELETE CASCADE,
    source_id INTEGER NOT NULL REFERENCES git_project_sources (source_id),
    comparison_branch TEXT NOT NULL,
    branch TEXT,
    commits_ahead INTEGER CHECK (commits_ahead >= 0),
    tracked_changes INTEGER CHECK (tracked_changes IN (0, 1)),
    untracked_changes INTEGER CHECK (untracked_changes IN (0, 1)),
    checked_at INTEGER NOT NULL
) STRICT;

CREATE TABLE git_render_sources (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    kind       TEXT NOT NULL CHECK (kind IN ('directory', 'remote', 'text')),
    value      TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT,
    UNIQUE (kind, value)
) STRICT;

CREATE INDEX git_render_sources_value_idx ON git_render_sources (value);

CREATE TABLE git_recent_renders (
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
    project_id      TEXT REFERENCES git_projects (id),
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

CREATE TABLE git_render_errors (
    id INTEGER PRIMARY KEY,
    recent_render_id INTEGER NOT NULL
        REFERENCES git_recent_renders (id) ON DELETE CASCADE,
    error_code TEXT NOT NULL
        CHECK (error_code IN (
            'repository_directory_not_found',
            'repository_directory_not_git_repository',
            'source_unavailable',
            'render_failed',
            'publication_failed'
        )),
    error_detail TEXT NOT NULL
        CHECK (length(error_detail) > 0)
) STRICT;

CREATE INDEX git_render_errors_recent_render_id_idx ON git_render_errors (recent_render_id, id);

CREATE TABLE git_viewer_tabs (
    position INTEGER PRIMARY KEY CHECK (position >= 0),
    recipe_json TEXT NOT NULL CHECK (json_valid(recipe_json)),
    label_json TEXT CHECK (label_json IS NULL OR json_valid(label_json)),
    pinned INTEGER NOT NULL CHECK (pinned IN (0, 1)),
    live INTEGER NOT NULL CHECK (live IN (0, 1)),
    active INTEGER NOT NULL CHECK (active IN (0, 1)),
    comparison_name TEXT
        CHECK (comparison_name IS NULL OR length(trim(comparison_name)) > 0),
    history_id INTEGER
        REFERENCES git_recent_renders (id) ON DELETE SET NULL
) STRICT;

CREATE UNIQUE INDEX git_viewer_tabs_active_idx ON git_viewer_tabs (active) WHERE active = 1;

CREATE TABLE git_repository_extension_filters (
    repository_root TEXT PRIMARY KEY NOT NULL CHECK (length(repository_root) > 0),
    mode TEXT NOT NULL CHECK (mode IN ('hide', 'only')),
    extensions_json TEXT NOT NULL CHECK (
        json_valid(extensions_json)
        AND json_type(extensions_json) = 'array'
        AND json_array_length(extensions_json) > 0
    )
) STRICT;

CREATE TABLE git_diff_file_reviews (
    id INTEGER PRIMARY KEY,
    repository_root TEXT NOT NULL CHECK (length(repository_root) > 0),
    file_path TEXT NOT NULL CHECK (length(file_path) > 0),
    content_id BLOB NOT NULL CHECK (length(content_id) = 32),
    UNIQUE (repository_root, file_path, content_id)
) STRICT;

CREATE TABLE git_diff_texts (
    id INTEGER PRIMARY KEY,
    text_id TEXT NOT NULL UNIQUE
        CHECK (length(text_id) = 64 AND text_id NOT GLOB '*[^0-9a-f]*'),
    content TEXT NOT NULL
) STRICT;

CREATE TABLE git_diff_text_file_reviews (
    id INTEGER PRIMARY KEY,
    file_path TEXT NOT NULL CHECK (length(file_path) > 0),
    content_id BLOB NOT NULL CHECK (length(content_id) = 32),
    UNIQUE (file_path, content_id)
) STRICT;

CREATE TABLE git_github_compare_diffs (
    id INTEGER PRIMARY KEY,
    repository TEXT NOT NULL CHECK (length(repository) > 0),
    base TEXT NOT NULL CHECK (length(base) > 0),
    head TEXT NOT NULL CHECK (length(head) > 0),
    text_id TEXT NOT NULL
        CHECK (length(text_id) = 64 AND text_id NOT GLOB '*[^0-9a-f]*'),
    used_order INTEGER NOT NULL,
    UNIQUE (repository, base, head)
) STRICT;

CREATE TABLE git_review_comments (
    id INTEGER PRIMARY KEY,
    comparison TEXT NOT NULL CHECK (length(comparison) > 0),
    file_path TEXT NOT NULL CHECK (length(file_path) > 0),
    content_id BLOB NOT NULL CHECK (length(content_id) = 32),
    side TEXT NOT NULL CHECK (side IN ('old', 'new')),
    first_line INTEGER NOT NULL CHECK (first_line >= 1),
    last_line INTEGER NOT NULL CHECK (last_line >= first_line),
    excerpt_json TEXT NOT NULL CHECK (json_valid(excerpt_json)),
    body TEXT NOT NULL CHECK (length(trim(body)) > 0)
) STRICT;

CREATE INDEX git_review_comments_comparison_path_idx ON git_review_comments (comparison, file_path);

-- One row once gtl-server's own database moved into these tables; a start that finds the legacy
-- file again only renames it.
CREATE TABLE git_legacy_imports (
    imported_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    schema_version INTEGER NOT NULL,
    rows INTEGER NOT NULL CHECK (rows >= 0)
) STRICT;
