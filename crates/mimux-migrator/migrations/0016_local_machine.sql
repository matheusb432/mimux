-- The machine whose saved tabs this database holds by name, which the server records from its
-- `[remote] name` when it starts, since a migration cannot read the configuration. Saved tabs name
-- the machine that runs their session; a tab without a host predates this record and belongs to
-- the database's own machine until the server names it.
CREATE TABLE local_machine (
    local_machine_id INTEGER PRIMARY KEY NOT NULL CHECK (local_machine_id = 1),
    name             TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 253)
) STRICT;
