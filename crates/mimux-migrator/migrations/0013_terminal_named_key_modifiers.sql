-- no-transaction
-- Accept more named keys and modifiers on named keys. SQLite cannot alter a CHECK constraint, so
-- the table is rebuilt. Foreign keys stay off while it is replaced so dropping it does not cascade.
PRAGMA foreign_keys = OFF;
BEGIN IMMEDIATE;

CREATE TABLE terminal_action_key_combination_named_keys (
    terminal_action_id INTEGER PRIMARY KEY,
    terminal_action_kind TEXT GENERATED ALWAYS AS ('key_combination'),
    key TEXT NOT NULL CHECK (
        (length(key) = 1 AND unicode(key) BETWEEN 32 AND 126)
        OR key IN (
            'enter', 'escape', 'tab', 'backspace',
            'arrow_up', 'arrow_down', 'arrow_left', 'arrow_right',
            'home', 'end', 'page_up', 'page_down', 'insert', 'delete',
            'f1', 'f2', 'f3', 'f4', 'f5', 'f6', 'f7', 'f8', 'f9', 'f10', 'f11', 'f12'
        )
    ),
    modifier TEXT CHECK (modifier IS NULL OR modifier IN ('control', 'alt')),
    CHECK (
        modifier IS NULL
        OR modifier <> 'control'
        OR key GLOB '[A-Za-z]'
        OR key IN (' ', '@', '2', '[', '3', '\', '4', ']', '5', '^', '6', '_', '/', '7', '?', '8')
        OR (length(key) > 1 AND key NOT IN ('enter', 'escape', 'tab'))
    ),
    FOREIGN KEY (terminal_action_id, terminal_action_kind)
        REFERENCES terminal_action (terminal_action_id, terminal_action_kind)
        ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED
) STRICT;

INSERT INTO terminal_action_key_combination_named_keys (terminal_action_id, key, modifier)
SELECT terminal_action_id, key, modifier
FROM terminal_action_key_combination;

DROP TABLE terminal_action_key_combination;
ALTER TABLE terminal_action_key_combination_named_keys RENAME TO terminal_action_key_combination;

COMMIT;
PRAGMA foreign_keys = ON;
