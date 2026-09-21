CREATE TEMP TABLE retired_terminal_action (
    terminal_action_id INTEGER PRIMARY KEY
) STRICT;

INSERT INTO retired_terminal_action
SELECT terminal_action_id
FROM terminal_action_built_in
WHERE built_in_action = 'create_project_session';

CREATE TEMP TABLE affected_command_palette_menu (
    cmd_palette_menu_id INTEGER PRIMARY KEY
) STRICT;

INSERT INTO affected_command_palette_menu
SELECT DISTINCT cmd_palette_menu_id
FROM cmd_palette_menu_entry
WHERE terminal_action_id IN (SELECT terminal_action_id FROM retired_terminal_action);

CREATE TEMP TABLE retained_command_palette_entry (
    cmd_palette_menu_entry_id INTEGER PRIMARY KEY,
    root_cmd_palette_menu_id INTEGER NOT NULL,
    cmd_palette_menu_id INTEGER NOT NULL,
    position INTEGER NOT NULL,
    terminal_action_id INTEGER,
    child_cmd_palette_menu_id INTEGER
) STRICT;

INSERT INTO retained_command_palette_entry
SELECT
    cmd_palette_menu_entry_id,
    root_cmd_palette_menu_id,
    cmd_palette_menu_id,
    position,
    terminal_action_id,
    child_cmd_palette_menu_id
FROM cmd_palette_menu_entry
WHERE cmd_palette_menu_id IN (
    SELECT cmd_palette_menu_id FROM affected_command_palette_menu
)
  AND (
      terminal_action_id IS NULL
      OR terminal_action_id NOT IN (
          SELECT terminal_action_id FROM retired_terminal_action
      )
  );

DELETE FROM cmd_palette_menu_entry
WHERE cmd_palette_menu_id IN (
    SELECT cmd_palette_menu_id FROM affected_command_palette_menu
);

INSERT INTO cmd_palette_menu_entry (
    cmd_palette_menu_entry_id,
    root_cmd_palette_menu_id,
    cmd_palette_menu_id,
    position,
    terminal_action_id,
    child_cmd_palette_menu_id
)
SELECT
    cmd_palette_menu_entry_id,
    root_cmd_palette_menu_id,
    cmd_palette_menu_id,
    row_number() OVER (
        PARTITION BY cmd_palette_menu_id
        ORDER BY position
    ) - 1,
    terminal_action_id,
    child_cmd_palette_menu_id
FROM retained_command_palette_entry;

CREATE TEMP TABLE affected_terminal_keybar (
    terminal_keybar_id INTEGER PRIMARY KEY
) STRICT;

INSERT INTO affected_terminal_keybar
SELECT DISTINCT terminal_keybar_id
FROM terminal_keybar_action
WHERE terminal_action_id IN (SELECT terminal_action_id FROM retired_terminal_action);

CREATE TEMP TABLE retained_terminal_keybar_action (
    terminal_keybar_action_id INTEGER PRIMARY KEY,
    terminal_keybar_id INTEGER NOT NULL,
    position INTEGER NOT NULL,
    terminal_action_id INTEGER NOT NULL
) STRICT;

INSERT INTO retained_terminal_keybar_action
SELECT
    terminal_keybar_action_id,
    terminal_keybar_id,
    position,
    terminal_action_id
FROM terminal_keybar_action
WHERE terminal_keybar_id IN (
    SELECT terminal_keybar_id FROM affected_terminal_keybar
)
  AND terminal_action_id NOT IN (
      SELECT terminal_action_id FROM retired_terminal_action
  );

DELETE FROM terminal_keybar_action
WHERE terminal_keybar_id IN (
    SELECT terminal_keybar_id FROM affected_terminal_keybar
);

INSERT INTO terminal_keybar_action (
    terminal_keybar_action_id,
    terminal_keybar_id,
    position,
    terminal_action_id
)
SELECT
    terminal_keybar_action_id,
    terminal_keybar_id,
    row_number() OVER (
        PARTITION BY terminal_keybar_id
        ORDER BY position
    ) - 1,
    terminal_action_id
FROM retained_terminal_keybar_action;

CREATE TEMP TABLE affected_terminal_control_variant (
    terminal_controls_id INTEGER NOT NULL,
    keyboard_shown INTEGER NOT NULL,
    PRIMARY KEY (terminal_controls_id, keyboard_shown)
) STRICT;

INSERT INTO affected_terminal_control_variant
SELECT DISTINCT placement.terminal_controls_id, placement.keyboard_shown
FROM terminal_control_placement AS placement
JOIN terminal_control AS control USING (terminal_control_id)
WHERE control.terminal_action_id IN (
    SELECT terminal_action_id FROM retired_terminal_action
);

CREATE TEMP TABLE retained_terminal_control_placement (
    terminal_controls_id INTEGER NOT NULL,
    keyboard_shown INTEGER NOT NULL,
    position INTEGER NOT NULL,
    terminal_control_id INTEGER NOT NULL,
    x REAL NOT NULL,
    y REAL NOT NULL,
    PRIMARY KEY (terminal_controls_id, keyboard_shown, position)
) STRICT;

INSERT INTO retained_terminal_control_placement
SELECT
    placement.terminal_controls_id,
    placement.keyboard_shown,
    placement.position,
    placement.terminal_control_id,
    placement.x,
    placement.y
FROM terminal_control_placement AS placement
JOIN affected_terminal_control_variant AS affected
    USING (terminal_controls_id, keyboard_shown)
JOIN terminal_control AS control USING (terminal_control_id)
WHERE control.terminal_action_id IS NULL
   OR control.terminal_action_id NOT IN (
       SELECT terminal_action_id FROM retired_terminal_action
   );

DELETE FROM terminal_control_placement
WHERE (terminal_controls_id, keyboard_shown) IN (
    SELECT terminal_controls_id, keyboard_shown
    FROM affected_terminal_control_variant
);

INSERT INTO terminal_control_placement (
    terminal_controls_id,
    keyboard_shown,
    position,
    terminal_control_id,
    x,
    y
)
SELECT
    terminal_controls_id,
    keyboard_shown,
    row_number() OVER (
        PARTITION BY terminal_controls_id, keyboard_shown
        ORDER BY position
    ) - 1,
    terminal_control_id,
    x,
    y
FROM retained_terminal_control_placement;

DELETE FROM terminal_action_built_in
WHERE terminal_action_id IN (SELECT terminal_action_id FROM retired_terminal_action);

DELETE FROM terminal_action
WHERE terminal_action_id IN (SELECT terminal_action_id FROM retired_terminal_action);

DROP TABLE retained_terminal_control_placement;
DROP TABLE affected_terminal_control_variant;
DROP TABLE retained_terminal_keybar_action;
DROP TABLE affected_terminal_keybar;
DROP TABLE retained_command_palette_entry;
DROP TABLE affected_command_palette_menu;
DROP TABLE retired_terminal_action;
