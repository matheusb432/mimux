CREATE TABLE terminal_controls (
    terminal_controls_id INTEGER PRIMARY KEY,
    title TEXT NOT NULL COLLATE NOCASE UNIQUE
        CHECK (length(CAST(title AS BLOB)) BETWEEN 1 AND 64 AND title = trim(title)),
    revision INTEGER NOT NULL DEFAULT 1 CHECK (revision > 0)
) STRICT;

CREATE TABLE terminal_control_variant (
    terminal_controls_id INTEGER NOT NULL REFERENCES terminal_controls ON DELETE CASCADE,
    keyboard_shown INTEGER NOT NULL CHECK (keyboard_shown IN (0, 1)),
    viewport_width REAL NOT NULL CHECK (viewport_width BETWEEN 1 AND 16384),
    viewport_height REAL NOT NULL CHECK (viewport_height BETWEEN 1 AND 16384),
    screen_width REAL NOT NULL CHECK (screen_width BETWEEN 1 AND 16384),
    screen_height REAL NOT NULL CHECK (screen_height BETWEEN 1 AND 16384),
    PRIMARY KEY (terminal_controls_id, keyboard_shown)
) STRICT;

CREATE TABLE terminal_control_placement (
    terminal_controls_id INTEGER NOT NULL,
    keyboard_shown INTEGER NOT NULL,
    position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 11),
    widget TEXT CHECK (widget IN ('keyboard_joystick', 'keyboard_dpad', 'scroll_roller', 'command_menu', 'quick_read')),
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
CREATE INDEX terminal_control_placement_action ON terminal_control_placement (terminal_action_id);

CREATE TABLE terminal_layout_controls (
    terminal_layout_id INTEGER PRIMARY KEY REFERENCES terminal_layout ON DELETE CASCADE,
    terminal_controls_id INTEGER NOT NULL REFERENCES terminal_controls ON DELETE RESTRICT
) STRICT;
CREATE INDEX terminal_layout_controls_arrangement ON terminal_layout_controls (terminal_controls_id);

INSERT INTO terminal_controls (terminal_controls_id, title) VALUES (1, 'Default');
INSERT INTO terminal_control_variant VALUES
    (1, 0, 390, 520, 390, 844),
    (1, 1, 390, 256, 390, 844);
INSERT INTO terminal_control_placement (terminal_controls_id, keyboard_shown, position, widget, x, y) VALUES
    (1, 0, 0, 'keyboard_joystick', 8, 208),
    (1, 0, 1, 'scroll_roller', 316, 208),
    (1, 0, 2, 'command_menu', 332, 464),
    (1, 0, 3, 'quick_read', 332, 8),
    (1, 1, 0, 'keyboard_joystick', 8, 104),
    (1, 1, 1, 'scroll_roller', 316, 104),
    (1, 1, 2, 'command_menu', 332, 200),
    (1, 1, 3, 'quick_read', 332, 8);
INSERT INTO terminal_layout_controls (terminal_layout_id, terminal_controls_id)
SELECT terminal_layout_id, 1 FROM terminal_layout;
