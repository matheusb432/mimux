-- Each tool's layout, which the phone shows while that tool is in front of a session in any
-- project; a tool without one shows the layout the session would show anyway. The tool's row stays
-- when its layout is deleted, without a layout.
CREATE TABLE terminal_tool_layout (
    terminal_tool TEXT PRIMARY KEY CHECK (terminal_tool IN ('pwf', 'gtl')),
    terminal_layout_id INTEGER REFERENCES terminal_layout ON DELETE SET NULL
) STRICT;

CREATE TRIGGER terminal_tool_layout_replica_insert AFTER INSERT ON terminal_tool_layout
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_tool_layout', NEW.terminal_tool, 0);
END;

CREATE TRIGGER terminal_tool_layout_replica_update AFTER UPDATE ON terminal_tool_layout
BEGIN
    INSERT INTO replica_touch VALUES ('core.terminal_tool_layout', NEW.terminal_tool, 0);
END;

-- Each tool's default layout sends the tool's default keys. Its aggregates take the same shared IDs
-- on every box, so boxes that both seed them hold one copy. An aggregate a peer already sent here
-- or deleted, or whose title or label a record here holds, is not seeded. The records seeded here
-- take the oldest version, so any edit on either box outranks a seed, whichever box seeded last.
CREATE TEMP TABLE tool_seed_mark AS SELECT sync_rev FROM replica_store;

CREATE TEMP TABLE tool_seed_action (
    shared_id    TEXT PRIMARY KEY,
    display_name TEXT NOT NULL,
    icon_id      TEXT NOT NULL,
    key          TEXT NOT NULL
);
INSERT INTO tool_seed_action (shared_id, display_name, icon_id, key) VALUES
    ('4906cafa20d701fdb312852b4d89ffdd', 'pwf escape', 'keyboard-escape', 'escape'),
    ('3fd9c78cf7f1b165427b6d57572bccfd', 'pwf up', 'arrow-up', 'arrow_up'),
    ('157bdac6fb7bc6195c21e6ba8e40c443', 'pwf down', 'arrow-down', 'arrow_down'),
    ('950848386b3412d9f517b3a91bccdbb6', 'pwf collapse', 'chevron-left', 'arrow_left'),
    ('2c2384d768f5c57d1bc9bb6967851507', 'pwf expand', 'chevron-right', 'arrow_right'),
    ('9ad28d5f4e08d4a3479de58009659d64', 'pwf actions', 'ellipsis', 'o'),
    ('cccc91132c3eeeae80d580860ecb2d39', 'pwf backlog', 'archive', 'b'),
    ('8fd721f4a16419c43bf6d1aef3d6894a', 'pwf status filter', 'funnel', 'S'),
    ('118afc5565c607381e450dd50e8a388f', 'pwf tasks or notes', 'notebook-tabs', 'tab'),
    ('f4baea834fa0c77e04303224a37966ce', 'pwf projects', 'folders', 'p'),
    ('52c6ade746a03675877db68ea807e0f7', 'pwf refresh', 'refresh-cw', 'R'),
    ('a10d0dc2531394a9a8be912eb26b86de', 'gtl escape', 'keyboard-escape', 'escape'),
    ('1c81f273a34745fb38a4e6a9c66976fc', 'gtl previous project', 'chevrons-left', '['),
    ('972676de700d91a4fecbfb1d85adec69', 'gtl next project', 'chevrons-right', ']'),
    ('ec5390f91aa39d95331715cdbf704525', 'gtl sort', 'arrow-down-wide-narrow', 's'),
    ('587c299ea51577835e3331d09b6b5889', 'gtl push', 'upload', 'p'),
    ('ac9461f9479457c7a747b1aed8abc887', 'gtl confirm push', 'check', 'enter'),
    ('4d72d1e947c1d056f628b8487c35c77a', 'gtl refresh', 'refresh-cw', 'r'),
    ('29378ddaeb40bd20ff59ea07339f727b', 'gtl projects', 'folders', 'P'),
    ('f0e52cedbafeb0b5e70fcb37f144f8b1', 'gtl overview', 'layout-dashboard', 'D');
DELETE FROM tool_seed_action
WHERE shared_id IN (SELECT shared_id FROM terminal_action WHERE shared_id IS NOT NULL)
   OR shared_id IN (SELECT key FROM replica_record WHERE kind = 'core.terminal_action')
   OR display_name IN (SELECT display_name FROM terminal_action WHERE display_name IS NOT NULL);
INSERT INTO terminal_action (terminal_action_kind, display_name, icon_id, shared_id)
SELECT 'key_combination', display_name, icon_id, shared_id FROM tool_seed_action;
INSERT INTO terminal_action_key_combination (terminal_action_id, key)
SELECT action.terminal_action_id, seed.key
FROM tool_seed_action AS seed JOIN terminal_action AS action USING (shared_id);
INSERT INTO terminal_control (terminal_action_id, opacity_behavior)
SELECT action.terminal_action_id, 'translucent_until_interaction'
FROM tool_seed_action AS seed JOIN terminal_action AS action USING (shared_id);

-- A placement names its action by shared ID, or a built-in action by its name. Each tool's keybar
-- starts with the tool's own action, which returns from its tab, and its menu with the other tool's.
CREATE TEMP TABLE tool_seed_placement (
    tool       TEXT NOT NULL,
    surface    TEXT NOT NULL CHECK (surface IN ('keybar', 'menu')),
    position   INTEGER NOT NULL,
    action     TEXT,
    built_in   TEXT,
    PRIMARY KEY (tool, surface, position)
);
INSERT INTO tool_seed_placement (tool, surface, position, action, built_in) VALUES
    ('pwf', 'keybar', 0, NULL, 'toggle_pwf'),
    ('pwf', 'keybar', 1, '4906cafa20d701fdb312852b4d89ffdd', NULL),
    ('pwf', 'keybar', 2, '3fd9c78cf7f1b165427b6d57572bccfd', NULL),
    ('pwf', 'keybar', 3, '157bdac6fb7bc6195c21e6ba8e40c443', NULL),
    ('pwf', 'keybar', 4, '950848386b3412d9f517b3a91bccdbb6', NULL),
    ('pwf', 'keybar', 5, '2c2384d768f5c57d1bc9bb6967851507', NULL),
    ('pwf', 'keybar', 6, '9ad28d5f4e08d4a3479de58009659d64', NULL),
    ('pwf', 'keybar', 7, 'cccc91132c3eeeae80d580860ecb2d39', NULL),
    ('pwf', 'keybar', 8, '8fd721f4a16419c43bf6d1aef3d6894a', NULL),
    ('pwf', 'keybar', 9, '118afc5565c607381e450dd50e8a388f', NULL),
    ('pwf', 'menu', 0, NULL, 'toggle_gtl'),
    ('pwf', 'menu', 1, 'f4baea834fa0c77e04303224a37966ce', NULL),
    ('pwf', 'menu', 2, '52c6ade746a03675877db68ea807e0f7', NULL),
    ('pwf', 'menu', 3, NULL, 'open_terminal_picker'),
    ('pwf', 'menu', 4, NULL, 'paste_clipboard'),
    ('pwf', 'menu', 5, NULL, 'open_settings'),
    ('gtl', 'keybar', 0, NULL, 'toggle_gtl'),
    ('gtl', 'keybar', 1, 'a10d0dc2531394a9a8be912eb26b86de', NULL),
    ('gtl', 'keybar', 2, '1c81f273a34745fb38a4e6a9c66976fc', NULL),
    ('gtl', 'keybar', 3, '972676de700d91a4fecbfb1d85adec69', NULL),
    ('gtl', 'keybar', 4, 'ec5390f91aa39d95331715cdbf704525', NULL),
    ('gtl', 'keybar', 5, '587c299ea51577835e3331d09b6b5889', NULL),
    ('gtl', 'keybar', 6, 'ac9461f9479457c7a747b1aed8abc887', NULL),
    ('gtl', 'keybar', 7, '4d72d1e947c1d056f628b8487c35c77a', NULL),
    ('gtl', 'menu', 0, NULL, 'toggle_pwf'),
    ('gtl', 'menu', 1, '29378ddaeb40bd20ff59ea07339f727b', NULL),
    ('gtl', 'menu', 2, 'f0e52cedbafeb0b5e70fcb37f144f8b1', NULL),
    ('gtl', 'menu', 3, NULL, 'open_terminal_picker'),
    ('gtl', 'menu', 4, NULL, 'paste_clipboard'),
    ('gtl', 'menu', 5, NULL, 'open_settings');
CREATE TEMP VIEW tool_seed_placed AS
SELECT placement.tool, placement.surface, placement.position, action.terminal_action_id
FROM tool_seed_placement AS placement
JOIN terminal_action AS action ON action.shared_id = placement.action
UNION ALL
SELECT placement.tool, placement.surface, placement.position, built_in.terminal_action_id
FROM tool_seed_placement AS placement
JOIN terminal_action_built_in AS built_in ON built_in.built_in_action = placement.built_in;

CREATE TEMP TABLE tool_seed_layout (
    tool        TEXT PRIMARY KEY,
    title       TEXT NOT NULL,
    icon_id     TEXT NOT NULL,
    color       TEXT NOT NULL,
    keybar      TEXT NOT NULL,
    menu        TEXT NOT NULL,
    controls    TEXT NOT NULL,
    layout      TEXT NOT NULL
);
INSERT INTO tool_seed_layout (tool, title, icon_id, color, keybar, menu, controls, layout) VALUES
    ('pwf', 'pwf', 'list-todo', '#5b8def', '2295a683f06b136b0aec777cfca19fd1', 'fbaa1bcc4e89e034cfa933f2e5017804', '6754cb86bb6d8bf6e1a35f77e7d8191d', '8fde37408611a3ef759fc126b1977851'),
    ('gtl', 'gtl', 'git-branch', '#f05033', 'f8b19c8131b2985a58f4c698a2e93350', 'b72757d11b51779f53dabe771d53f7f5', 'ef93cf919d34beb002b360a7cffeb6d9', 'cabbb7b4d95827147d3472462374d446');

-- The aggregates this box seeds: those no row here holds and no record here names.
CREATE TEMP TABLE tool_seed_new (
    kind      TEXT NOT NULL,
    shared_id TEXT NOT NULL,
    PRIMARY KEY (kind, shared_id)
);
INSERT INTO tool_seed_new (kind, shared_id)
SELECT 'core.terminal_keybar', keybar FROM tool_seed_layout
WHERE keybar NOT IN (SELECT shared_id FROM terminal_keybar WHERE shared_id IS NOT NULL)
UNION ALL
SELECT 'core.cmd_palette_menu', menu FROM tool_seed_layout
WHERE menu NOT IN (SELECT shared_id FROM cmd_palette_menu WHERE shared_id IS NOT NULL)
UNION ALL
SELECT 'core.terminal_controls', controls FROM tool_seed_layout AS seed
WHERE controls NOT IN (SELECT shared_id FROM terminal_controls WHERE shared_id IS NOT NULL)
  AND NOT EXISTS (
      SELECT 1 FROM terminal_controls AS held WHERE held.title = seed.title COLLATE NOCASE
  )
UNION ALL
SELECT 'core.terminal_layout', layout FROM tool_seed_layout AS seed
WHERE layout NOT IN (SELECT shared_id FROM terminal_layout WHERE shared_id IS NOT NULL)
  AND NOT EXISTS (
      SELECT 1 FROM terminal_layout AS held WHERE held.title = seed.title COLLATE NOCASE
  );
DELETE FROM tool_seed_new
WHERE EXISTS (
    SELECT 1 FROM replica_record AS record
    WHERE record.kind = tool_seed_new.kind AND record.key = tool_seed_new.shared_id
);

INSERT INTO terminal_keybar (title, shared_id)
SELECT seed.title, seed.keybar FROM tool_seed_layout AS seed
JOIN tool_seed_new AS new ON new.kind = 'core.terminal_keybar' AND new.shared_id = seed.keybar;
INSERT INTO terminal_keybar_action (terminal_keybar_id, position, terminal_action_id)
SELECT keybar.terminal_keybar_id,
    row_number() OVER (PARTITION BY placed.tool ORDER BY placed.position) - 1,
    placed.terminal_action_id
FROM tool_seed_placed AS placed
JOIN tool_seed_layout AS seed ON seed.tool = placed.tool
JOIN tool_seed_new AS new ON new.kind = 'core.terminal_keybar' AND new.shared_id = seed.keybar
JOIN terminal_keybar AS keybar ON keybar.shared_id = seed.keybar
WHERE placed.surface = 'keybar';

INSERT INTO cmd_palette_menu (cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id, shared_id)
SELECT (SELECT ifnull(max(cmd_palette_menu_id), 0) + 1 FROM cmd_palette_menu),
    (SELECT ifnull(max(cmd_palette_menu_id), 0) + 1 FROM cmd_palette_menu),
    seed.title, seed.icon_id, seed.menu
FROM tool_seed_layout AS seed
JOIN tool_seed_new AS new ON new.kind = 'core.cmd_palette_menu' AND new.shared_id = seed.menu
WHERE seed.tool = 'pwf';
INSERT INTO cmd_palette_menu (cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id, shared_id)
SELECT (SELECT ifnull(max(cmd_palette_menu_id), 0) + 1 FROM cmd_palette_menu),
    (SELECT ifnull(max(cmd_palette_menu_id), 0) + 1 FROM cmd_palette_menu),
    seed.title, seed.icon_id, seed.menu
FROM tool_seed_layout AS seed
JOIN tool_seed_new AS new ON new.kind = 'core.cmd_palette_menu' AND new.shared_id = seed.menu
WHERE seed.tool = 'gtl';
INSERT INTO cmd_palette_menu_entry (root_cmd_palette_menu_id, cmd_palette_menu_id, position, terminal_action_id)
SELECT menu.cmd_palette_menu_id, menu.cmd_palette_menu_id,
    row_number() OVER (PARTITION BY placed.tool ORDER BY placed.position) - 1,
    placed.terminal_action_id
FROM tool_seed_placed AS placed
JOIN tool_seed_layout AS seed ON seed.tool = placed.tool
JOIN tool_seed_new AS new ON new.kind = 'core.cmd_palette_menu' AND new.shared_id = seed.menu
JOIN cmd_palette_menu AS menu ON menu.shared_id = seed.menu
WHERE placed.surface = 'menu';

-- The floating controls are the fallback layout's widgets where it places them.
INSERT INTO terminal_controls (title, shared_id)
SELECT seed.title, seed.controls FROM tool_seed_layout AS seed
JOIN tool_seed_new AS new ON new.kind = 'core.terminal_controls' AND new.shared_id = seed.controls;
CREATE TEMP TABLE tool_seed_seeded_controls AS
SELECT controls.terminal_controls_id
FROM tool_seed_new AS new
JOIN terminal_controls AS controls ON controls.shared_id = new.shared_id
WHERE new.kind = 'core.terminal_controls';
INSERT INTO terminal_control_variant
    (terminal_controls_id, keyboard_shown, viewport_width, viewport_height, screen_width, screen_height)
SELECT controls.terminal_controls_id, variant.keyboard_shown, 390.0, variant.viewport_height, 390.0, 844.0
FROM tool_seed_seeded_controls AS controls
CROSS JOIN (SELECT 0 AS keyboard_shown, 520.0 AS viewport_height
            UNION ALL SELECT 1, 256.0) AS variant;
INSERT INTO terminal_control_placement
    (terminal_controls_id, keyboard_shown, position, terminal_control_id, x, y)
SELECT controls.terminal_controls_id, placement.keyboard_shown, placement.position,
    control.terminal_control_id, placement.x, placement.y
FROM tool_seed_seeded_controls AS controls
CROSS JOIN (
    SELECT 0 AS keyboard_shown, 0 AS position, 'keyboard_joystick' AS widget, 8.0 AS x, 208.0 AS y
    UNION ALL SELECT 0, 1, 'scroll_roller', 316.0, 208.0
    UNION ALL SELECT 0, 2, 'command_menu', 332.0, 464.0
    UNION ALL SELECT 0, 3, 'quick_read', 332.0, 8.0
    UNION ALL SELECT 1, 0, 'keyboard_joystick', 8.0, 104.0
    UNION ALL SELECT 1, 1, 'scroll_roller', 316.0, 104.0
    UNION ALL SELECT 1, 2, 'command_menu', 332.0, 200.0
    UNION ALL SELECT 1, 3, 'quick_read', 332.0, 8.0
) AS placement
JOIN terminal_control AS control ON control.widget = placement.widget;

INSERT INTO terminal_layout (title, icon_id, color, cmd_palette_menu_id, terminal_keybar_id, shared_id)
SELECT seed.title, seed.icon_id, seed.color, menu.cmd_palette_menu_id, keybar.terminal_keybar_id,
    seed.layout
FROM tool_seed_layout AS seed
JOIN cmd_palette_menu AS menu ON menu.shared_id = seed.menu
JOIN terminal_keybar AS keybar ON keybar.shared_id = seed.keybar
JOIN terminal_controls AS controls ON controls.shared_id = seed.controls
JOIN tool_seed_new AS new ON new.kind = 'core.terminal_layout' AND new.shared_id = seed.layout;
INSERT INTO terminal_layout_controls (terminal_layout_id, terminal_controls_id)
SELECT layout.terminal_layout_id, controls.terminal_controls_id
FROM tool_seed_layout AS seed
JOIN terminal_layout AS layout ON layout.shared_id = seed.layout
JOIN terminal_controls AS controls ON controls.shared_id = seed.controls
JOIN tool_seed_new AS new ON new.kind = 'core.terminal_layout' AND new.shared_id = seed.layout;

INSERT INTO terminal_tool_layout (terminal_tool, terminal_layout_id)
SELECT seed.tool, layout.terminal_layout_id
FROM tool_seed_layout AS seed
LEFT JOIN terminal_layout AS layout ON layout.shared_id = seed.layout;

UPDATE replica_record SET version_hlc = 1
WHERE sync_rev > (SELECT sync_rev FROM tool_seed_mark);

DROP VIEW tool_seed_placed;
DROP TABLE tool_seed_seeded_controls;
DROP TABLE tool_seed_new;
DROP TABLE tool_seed_layout;
DROP TABLE tool_seed_placement;
DROP TABLE tool_seed_action;
DROP TABLE tool_seed_mark;
