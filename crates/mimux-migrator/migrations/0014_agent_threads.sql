-- Agent threads that outlive a server restart and replicate between hosts. Each host's own rows,
-- threads and reviews alike, share one `sync_rev` series that `agent_store` continues.

CREATE TABLE agent_thread (
    harness           TEXT NOT NULL CHECK (harness IN ('claude_code', 'codex')),
    conversation_id   TEXT NOT NULL CHECK (length(conversation_id) BETWEEN 1 AND 128),
    owner_host        TEXT NOT NULL CHECK (length(owner_host) BETWEEN 1 AND 253),
    owner_epoch       INTEGER NOT NULL CHECK (owner_epoch >= 0),
    activity_revision INTEGER NOT NULL CHECK (activity_revision >= 0),
    sync_rev          INTEGER NOT NULL CHECK (sync_rev > 0),
    ended_at          INTEGER,
    -- When the thread counts as closed while nothing new happens to it, or NULL while it cannot.
    settles_at        INTEGER,
    last_activity_at  INTEGER NOT NULL,
    -- The rest of the thread's durable state, in infrastructure's encoding.
    state             TEXT NOT NULL CHECK (json_valid(state)),
    PRIMARY KEY (harness, conversation_id)
) STRICT;

CREATE INDEX agent_thread_owner_sync ON agent_thread (owner_host, sync_rev);
CREATE INDEX agent_thread_settled ON agent_thread (settles_at DESC, harness, conversation_id);
-- Whether a host holds closed threads older than those a history lists.
CREATE INDEX agent_thread_owner_settled
    ON agent_thread (owner_host, settles_at DESC, harness, conversation_id);

-- A review may arrive from a peer before the thread it decides, so it does not reference one.
CREATE TABLE agent_thread_review (
    harness           TEXT NOT NULL CHECK (harness IN ('claude_code', 'codex')),
    conversation_id   TEXT NOT NULL CHECK (length(conversation_id) BETWEEN 1 AND 128),
    author_host       TEXT NOT NULL CHECK (length(author_host) BETWEEN 1 AND 253),
    review_epoch      INTEGER NOT NULL CHECK (review_epoch > 0),
    decision          TEXT NOT NULL CHECK (decision IN ('closed', 'reopened')),
    owner_epoch       INTEGER NOT NULL CHECK (owner_epoch >= 0),
    activity_revision INTEGER NOT NULL CHECK (activity_revision >= 0),
    decided_at        INTEGER NOT NULL,
    sync_rev          INTEGER NOT NULL CHECK (sync_rev > 0),
    PRIMARY KEY (harness, conversation_id)
) STRICT;

CREATE INDEX agent_thread_review_author_sync ON agent_thread_review (author_host, sync_rev);

CREATE TABLE agent_sync_peer (
    peer_host   TEXT PRIMARY KEY NOT NULL CHECK (length(peer_host) BETWEEN 1 AND 253),
    incarnation INTEGER NOT NULL,
    sync_rev    INTEGER NOT NULL CHECK (sync_rev >= 0),
    synced_at   INTEGER NOT NULL
) STRICT;

-- This database's host and incarnation, and the last `sync_rev` its own rows took, which a claim
-- of its newest row cannot lower.
CREATE TABLE agent_store (
    agent_store_id INTEGER PRIMARY KEY NOT NULL CHECK (agent_store_id = 1),
    host_name      TEXT NOT NULL CHECK (length(host_name) BETWEEN 1 AND 253),
    incarnation    INTEGER NOT NULL,
    sync_rev       INTEGER NOT NULL CHECK (sync_rev >= 0)
) STRICT;
