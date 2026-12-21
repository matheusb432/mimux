-- Seed the preset as a unit. A peer's edit or deletion wins, and a local action
-- with the same label must not be wired into a new shortcut.
CREATE TEMP TABLE mobile_action (
    shared_id TEXT PRIMARY KEY,
    display_name TEXT,
    icon TEXT,
    color TEXT,
    key TEXT,
    modifier TEXT
);
INSERT INTO mobile_action VALUES
('522fdca58b644f3380e98cdeeb769044', 'Mobile Alt+W', 'notebook-pen', '#9a7be8', 'w', 'alt'),
('81b63f5d30d84691bf1695152b012823', 'Mobile Ctrl+J', 'arrow-right-to-line', NULL, 'j', 'control'),
('c02414485a7a43fea76aa83a655fba89', 'Mobile Enter', 'badge-check', '#49ae68', 'enter', NULL);

CREATE TEMP TABLE mobile_seed AS
SELECT
    '282464e804f64cf69c39cd940b5c53ae' AS layout,
    '1a97fd79578e445bbab41b83b5ab279b' AS keybar,
    'fcdaf0c7acc94a84889e51559142f636' AS controls,
    'aa45f8f58d3c48d5870fcea6ccd34aed' AS menu,
    (SELECT COALESCE(MAX(cmd_palette_menu_id), 0) + 1 FROM cmd_palette_menu) AS menu_id,
    (SELECT sync_rev FROM replica_store) AS previous_revision;

DELETE FROM mobile_seed
WHERE
    (SELECT COUNT(*) FROM terminal_layout) >= 256
    OR (SELECT COUNT(*) FROM terminal_keybar) >= 256
    OR (SELECT COUNT(*) FROM terminal_controls) >= 256
    OR (
        SELECT COUNT(*) FROM cmd_palette_menu WHERE cmd_palette_menu_id = root_cmd_palette_menu_id
    ) >= 256
    OR (SELECT COUNT(*) FROM terminal_action WHERE terminal_action_kind <> 'built_in')
    + (SELECT COUNT(*) FROM mobile_action) > 256
    OR EXISTS (
        SELECT 1 FROM terminal_layout WHERE title = 'Mobile' OR shared_id = mobile_seed.layout
    )
    OR EXISTS (
        SELECT 1 FROM terminal_controls WHERE title = 'Mobile' OR shared_id = mobile_seed.controls
    )
    OR EXISTS (SELECT 1 FROM terminal_keybar WHERE shared_id = mobile_seed.keybar)
    OR EXISTS (SELECT 1 FROM cmd_palette_menu WHERE shared_id = mobile_seed.menu)
    OR EXISTS (
        SELECT 1 FROM terminal_action AS held JOIN mobile_action AS seed
            ON held.display_name = seed.display_name OR held.shared_id = seed.shared_id
    )
    OR EXISTS (
        SELECT 1 FROM replica_record
        WHERE
            (kind = 'core.terminal_action' AND key IN (SELECT shared_id FROM mobile_action))
            OR (kind = 'core.terminal_layout' AND key = mobile_seed.layout)
            OR (kind = 'core.terminal_keybar' AND key = mobile_seed.keybar)
            OR (kind = 'core.terminal_controls' AND key = mobile_seed.controls)
            OR (kind = 'core.cmd_palette_menu' AND key = mobile_seed.menu)
    );

INSERT INTO terminal_action (terminal_action_kind, shared_id, display_name, icon_id, color_override)
SELECT 'key_combination' AS terminal_action_kind, shared_id, display_name, icon, color
FROM mobile_action
CROSS JOIN mobile_seed;
INSERT INTO terminal_action_key_combination (terminal_action_id, key, modifier)
SELECT terminal_action_id, key, modifier
FROM mobile_action JOIN terminal_action USING (shared_id) CROSS JOIN mobile_seed;
INSERT INTO terminal_control (terminal_action_id, opacity_behavior)
SELECT terminal_action_id, 'translucent_until_interaction' AS opacity_behavior
FROM mobile_action JOIN terminal_action USING (shared_id) CROSS JOIN mobile_seed;

CREATE TEMP VIEW mobile_shortcut AS
SELECT terminal_action_id, display_name AS shortcut
FROM mobile_action JOIN terminal_action USING (shared_id, display_name)
UNION ALL
SELECT terminal_action_id, built_in_action FROM terminal_action_built_in;

INSERT INTO terminal_keybar (title, shared_id)
SELECT 'Mobile' AS title, keybar FROM mobile_seed;
CREATE TEMP TABLE mobile_slot (position INTEGER, shortcut TEXT);
INSERT INTO mobile_slot VALUES
(0, 'Mobile Alt+W'),
(1, 'toggle_gtl'),
(2, 'Mobile Ctrl+J'),
(3, 'escape'),
(4, 'tab'),
(5, 'control'),
(6, 'alt'),
(7, 'home'),
(8, 'end'),
(9, 'paste_clipboard');
INSERT INTO terminal_keybar_action (terminal_keybar_id, position, terminal_action_id)
SELECT terminal_keybar_id, position, terminal_action_id
FROM mobile_seed JOIN terminal_keybar ON shared_id = keybar
CROSS JOIN mobile_slot JOIN mobile_shortcut USING (shortcut);

INSERT INTO cmd_palette_menu (
    cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id, shared_id
)
SELECT menu_id, menu_id AS root_id, 'Mobile' AS display_name, 'smartphone' AS icon_id, menu
FROM mobile_seed;
CREATE TEMP TABLE mobile_entry (position INTEGER, shortcut TEXT);
INSERT INTO mobile_entry VALUES
(0, 'open_terminal_picker'),
(1, 'toggle_pwf'),
(2, 'toggle_gtl'),
(3, 'begin_selection'),
(4, 'interrupt'),
(5, 'open_settings');
INSERT INTO cmd_palette_menu_entry (
    root_cmd_palette_menu_id, cmd_palette_menu_id, position, terminal_action_id
)
SELECT menu_id, menu_id AS current_id, position, terminal_action_id
FROM mobile_seed CROSS JOIN mobile_entry JOIN mobile_shortcut USING (shortcut);

INSERT INTO terminal_controls (title, shared_id)
SELECT 'Mobile' AS title, controls FROM mobile_seed;
CREATE TEMP TABLE mobile_variant (keyboard_shown INTEGER, viewport_height INTEGER);
INSERT INTO mobile_variant VALUES
(0, 767),
(1, 325);
INSERT INTO terminal_control_variant (
    terminal_controls_id,
    keyboard_shown,
    viewport_width,
    viewport_height,
    screen_width,
    screen_height
)
SELECT
    terminal_controls_id,
    keyboard_shown,
    414 AS viewport_width,
    viewport_height,
    414 AS screen_width,
    896 AS screen_height
FROM mobile_seed JOIN terminal_controls ON shared_id = controls
CROSS JOIN mobile_variant;
CREATE TEMP TABLE mobile_placement (
    keyboard_shown INTEGER, position INTEGER, target TEXT, x REAL, y REAL
);
INSERT INTO mobile_placement VALUES
(0, 0, 'Mobile Alt+W', 352, 324),
(0, 1, 'quick_upload', 352, 384),
(0, 2, 'quick_read', 356, 16),
(0, 3, 'toggle_tasks', 352, 268),
(0, 4, 'Mobile Enter', 352, 692),
(0, 5, 'toggle_gtl', 12, 388),
(0, 6, 'command_menu', 12, 692),
(1, 0, 'quick_read', 356, 16),
(1, 1, 'quick_upload', 356, 268),
(1, 2, 'arrow_keys', 8, 272);
INSERT INTO terminal_control_placement (
    terminal_controls_id, keyboard_shown, position, terminal_control_id, x, y
)
SELECT terminal_controls_id, keyboard_shown, position, terminal_control_id, x, y
FROM mobile_seed JOIN terminal_controls ON shared_id = controls
CROSS JOIN mobile_placement
LEFT JOIN mobile_shortcut ON shortcut = target
JOIN terminal_control AS control
    ON control.widget = target OR control.terminal_action_id = mobile_shortcut.terminal_action_id;

INSERT INTO terminal_layout (
    title, icon_id, color, cmd_palette_menu_id, terminal_keybar_id, shared_id
)
SELECT
    'Mobile' AS title,
    'smartphone' AS icon_id,
    '#9a7be8' AS color,
    menu_id,
    terminal_keybar_id,
    layout
FROM mobile_seed JOIN terminal_keybar ON shared_id = keybar;
INSERT INTO terminal_layout_controls (terminal_layout_id, terminal_controls_id)
SELECT terminal_layout_id, terminal_controls_id FROM mobile_seed
JOIN terminal_layout ON terminal_layout.shared_id = layout
JOIN terminal_controls ON terminal_controls.shared_id = controls;

UPDATE replica_record SET version_hlc = 1
WHERE sync_rev > (SELECT previous_revision FROM mobile_seed);

DROP TABLE mobile_slot;
DROP TABLE mobile_entry;
DROP TABLE mobile_variant;
DROP TABLE mobile_placement;
DROP VIEW mobile_shortcut;
DROP TABLE mobile_seed;
DROP TABLE mobile_action;
