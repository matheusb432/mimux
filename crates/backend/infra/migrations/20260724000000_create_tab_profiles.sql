CREATE TABLE tab_profile (
    tab_profile_id INTEGER PRIMARY KEY,
    name           TEXT NOT NULL UNIQUE,
    position       INTEGER NOT NULL UNIQUE CHECK (position >= 0)
) STRICT;

CREATE TABLE tab_profile_tab (
    tab_profile_tab_id INTEGER PRIMARY KEY,
    tab_profile_id     INTEGER NOT NULL REFERENCES tab_profile (tab_profile_id) ON DELETE CASCADE,
    session_name       TEXT NOT NULL,
    position           INTEGER NOT NULL CHECK (position >= 0),
    UNIQUE (tab_profile_id, position),
    UNIQUE (tab_profile_id, session_name)
) STRICT;

CREATE TABLE tab_profile_state (
    tab_profile_state_id  INTEGER PRIMARY KEY CHECK (tab_profile_state_id = 1),
    tab_profile_id_active INTEGER REFERENCES tab_profile (tab_profile_id) ON DELETE SET NULL
) STRICT;

INSERT INTO tab_profile_state (tab_profile_state_id, tab_profile_id_active)
VALUES (1, NULL);
