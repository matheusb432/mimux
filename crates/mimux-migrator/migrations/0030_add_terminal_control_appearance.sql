CREATE TABLE terminal_control (
    terminal_control_id INTEGER PRIMARY KEY,
    widget TEXT UNIQUE CHECK (widget IN (
        'keyboard_joystick',
        'keyboard_dpad',
        'arrow_keys',
        'scroll_roller',
        'command_menu',
        'quick_read'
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

INSERT INTO terminal_control (widget, opacity_behavior) VALUES
    ('keyboard_joystick', 'translucent'),
    ('keyboard_dpad', 'translucent'),
    ('arrow_keys', 'translucent'),
    ('scroll_roller', 'translucent_until_interaction'),
    ('command_menu', 'opaque'),
    ('quick_read', 'translucent_until_interaction');

INSERT INTO terminal_control (terminal_action_id, opacity_behavior)
SELECT terminal_action_id, 'translucent_until_interaction'
FROM terminal_action
ORDER BY terminal_action_id;

CREATE TABLE terminal_control_placement_new (
    terminal_controls_id INTEGER NOT NULL,
    keyboard_shown INTEGER NOT NULL,
    position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 11),
    terminal_control_id INTEGER NOT NULL REFERENCES terminal_control ON DELETE RESTRICT,
    x REAL NOT NULL CHECK (x BETWEEN 0 AND 16384),
    y REAL NOT NULL CHECK (y BETWEEN 0 AND 16384),
    PRIMARY KEY (terminal_controls_id, keyboard_shown, position),
    UNIQUE (terminal_controls_id, keyboard_shown, terminal_control_id),
    FOREIGN KEY (terminal_controls_id, keyboard_shown)
        REFERENCES terminal_control_variant ON DELETE CASCADE
) STRICT;

INSERT INTO terminal_control_placement_new (
    terminal_controls_id,
    keyboard_shown,
    position,
    terminal_control_id,
    x,
    y
)
SELECT
    placement.terminal_controls_id,
    placement.keyboard_shown,
    placement.position,
    control.terminal_control_id,
    placement.x,
    placement.y
FROM terminal_control_placement placement
JOIN terminal_control control ON
    control.widget = placement.widget
    OR control.terminal_action_id = placement.terminal_action_id;

DROP TABLE terminal_control_placement;
ALTER TABLE terminal_control_placement_new RENAME TO terminal_control_placement;
CREATE INDEX terminal_control_placement_control
ON terminal_control_placement (terminal_control_id);
