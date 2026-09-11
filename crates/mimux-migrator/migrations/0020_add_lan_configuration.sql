CREATE TABLE lan_configuration (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    port INTEGER NOT NULL CHECK (port BETWEEN 0 AND 65535),
    hostname TEXT NOT NULL CHECK (length(hostname) BETWEEN 7 AND 69)
) STRICT;
