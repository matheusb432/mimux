CREATE TABLE terminal_control_placement_new (
    terminal_controls_id INTEGER NOT NULL,
    keyboard_shown INTEGER NOT NULL,
    position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 11),
    widget TEXT CHECK (widget IN ('keyboard_joystick', 'keyboard_dpad', 'arrow_keys', 'scroll_roller', 'command_menu', 'quick_read')),
    terminal_action_id INTEGER REFERENCES terminal_action ON DELETE RESTRICT,
    x REAL NOT NULL CHECK (x BETWEEN 0 AND 16384),
    y REAL NOT NULL CHECK (y BETWEEN 0 AND 16384),
    CHECK ((widget IS NOT NULL) + (terminal_action_id IS NOT NULL) = 1),
    PRIMARY KEY (terminal_controls_id, keyboard_shown, position),
    UNIQUE (terminal_controls_id, keyboard_shown, widget),
    UNIQUE (terminal_controls_id, keyboard_shown, terminal_action_id),
    FOREIGN KEY (terminal_controls_id, keyboard_shown)
        REFERENCES terminal_control_variant ON DELETE CASCADE
) STRICT;

INSERT INTO terminal_control_placement_new (
    terminal_controls_id,
    keyboard_shown,
    position,
    widget,
    terminal_action_id,
    x,
    y
)
SELECT
    terminal_controls_id,
    keyboard_shown,
    position,
    widget,
    terminal_action_id,
    x,
    y
FROM terminal_control_placement;

DROP TABLE terminal_control_placement;
ALTER TABLE terminal_control_placement_new RENAME TO terminal_control_placement;
CREATE INDEX terminal_control_placement_action ON terminal_control_placement (terminal_action_id);
