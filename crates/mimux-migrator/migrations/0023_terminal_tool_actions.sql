CREATE TEMP TABLE retained_built_in AS
SELECT terminal_action_id, built_in_action FROM terminal_action_built_in;
DROP TABLE terminal_action_built_in;

CREATE TABLE terminal_action_built_in (
    terminal_action_id INTEGER PRIMARY KEY,
    terminal_action_kind TEXT GENERATED ALWAYS AS ('built_in'),
    built_in_action TEXT NOT NULL UNIQUE CHECK (built_in_action IN (
        'escape',
        'tab',
        'control',
        'alt',
        'interrupt',
        'backspace',
        'left',
        'up',
        'down',
        'right',
        'home',
        'end',
        'open_terminal_picker',
        'create_project_session',
        'paste_clipboard',
        'begin_selection',
        'open_settings',
        'cycle_theme',
        'quick_upload',
        'previous_session',
        'next_session',
        'toggle_tasks',
        'toggle_pwf',
        'toggle_gtl'
    )),
    FOREIGN KEY (terminal_action_id, terminal_action_kind)
        REFERENCES terminal_action (terminal_action_id, terminal_action_kind)
        ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED
) STRICT;

INSERT INTO terminal_action_built_in (terminal_action_id, built_in_action)
SELECT terminal_action_id, built_in_action FROM retained_built_in;
DROP TABLE retained_built_in;

CREATE TRIGGER terminal_action_built_in_replica_insert AFTER INSERT ON terminal_action_built_in
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_built_in_action', NEW.built_in_action, 0);
END;

-- Each tool's action is a control layouts can place, as every built-in action is.
INSERT INTO terminal_action (terminal_action_kind) VALUES ('built_in');
INSERT INTO terminal_action_built_in (terminal_action_id, built_in_action)
VALUES (last_insert_rowid(), 'toggle_pwf');
INSERT INTO terminal_action (terminal_action_kind) VALUES ('built_in');
INSERT INTO terminal_action_built_in (terminal_action_id, built_in_action)
VALUES (last_insert_rowid(), 'toggle_gtl');
INSERT INTO terminal_control (terminal_action_id, opacity_behavior)
SELECT terminal_action_id, 'translucent_until_interaction'
FROM terminal_action_built_in
WHERE built_in_action IN ('toggle_pwf', 'toggle_gtl')
ORDER BY terminal_action_id;
