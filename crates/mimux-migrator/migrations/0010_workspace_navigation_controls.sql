CREATE TEMP TABLE retained_navigation_built_in AS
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
        'previous_project',
        'next_project',
        'previous_session',
        'next_session'
    )),
    FOREIGN KEY (terminal_action_id, terminal_action_kind)
        REFERENCES terminal_action (terminal_action_id, terminal_action_kind)
        ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED
) STRICT;

INSERT INTO terminal_action_built_in (terminal_action_id, built_in_action)
SELECT terminal_action_id, built_in_action FROM retained_navigation_built_in;
DROP TABLE retained_navigation_built_in;

CREATE TABLE terminal_control_replacement (
    terminal_control_id INTEGER PRIMARY KEY,
    widget TEXT UNIQUE CHECK (widget IN (
        'keyboard_joystick',
        'keyboard_dpad',
        'arrow_keys',
        'scroll_roller',
        'command_menu',
        'quick_read',
        'project_navigation',
        'session_navigation'
    )),
    terminal_action_id INTEGER UNIQUE REFERENCES terminal_action ON DELETE CASCADE,
    opacity_behavior TEXT NOT NULL CHECK (opacity_behavior IN (
        'opaque',
        'translucent_until_interaction',
        'translucent'
    )),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0),
    CHECK ((widget IS NOT NULL) + (terminal_action_id IS NOT NULL) = 1)
) STRICT;

INSERT INTO terminal_control_replacement (
    terminal_control_id, widget, terminal_action_id, opacity_behavior, revision
)
SELECT terminal_control_id, widget, terminal_action_id, opacity_behavior, revision
FROM terminal_control;

-- Placements restrict deletion while the control catalog is rebuilt.
CREATE TEMP TABLE retained_navigation_control_placement AS
SELECT terminal_controls_id, keyboard_shown, position, terminal_control_id, x, y
FROM terminal_control_placement;
DELETE FROM terminal_control_placement;
DROP TABLE terminal_control;
ALTER TABLE terminal_control_replacement RENAME TO terminal_control;
INSERT INTO terminal_control_placement (
    terminal_controls_id, keyboard_shown, position, terminal_control_id, x, y
)
SELECT terminal_controls_id, keyboard_shown, position, terminal_control_id, x, y
FROM retained_navigation_control_placement;
DROP TABLE retained_navigation_control_placement;

INSERT INTO terminal_control (widget, opacity_behavior)
VALUES ('project_navigation', 'translucent_until_interaction'),
       ('session_navigation', 'translucent_until_interaction');

INSERT INTO terminal_action (terminal_action_kind) VALUES ('built_in');
INSERT INTO terminal_action_built_in (terminal_action_id, built_in_action)
VALUES (last_insert_rowid(), 'previous_project');

INSERT INTO terminal_action (terminal_action_kind) VALUES ('built_in');
INSERT INTO terminal_action_built_in (terminal_action_id, built_in_action)
VALUES (last_insert_rowid(), 'next_project');

INSERT INTO terminal_action (terminal_action_kind) VALUES ('built_in');
INSERT INTO terminal_action_built_in (terminal_action_id, built_in_action)
VALUES (last_insert_rowid(), 'previous_session');

INSERT INTO terminal_action (terminal_action_kind) VALUES ('built_in');
INSERT INTO terminal_action_built_in (terminal_action_id, built_in_action)
VALUES (last_insert_rowid(), 'next_session');

INSERT INTO terminal_control (terminal_action_id, opacity_behavior)
SELECT terminal_action_id, 'translucent_until_interaction'
FROM terminal_action_built_in
WHERE built_in_action IN ('previous_project', 'next_project', 'previous_session', 'next_session');
