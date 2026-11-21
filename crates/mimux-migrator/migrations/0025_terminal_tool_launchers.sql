-- A custom action that types a tool's launch command and submits it gives each of its places to
-- the tool's built-in action, which opens the tool's tab for the shown project: the same floating
-- position in each keyboard variant, keybar slot, or command-menu entry. A keybar, menu, or
-- arrangement variant already holding the built-in action keeps the custom one there, and one
-- holding several launchers of a tool gives the built-in action the first of them. A launcher goes
-- once nothing places it.
--
-- Each changed keybar, menu, and arrangement keeps its replica version: the other box makes the
-- same change when it migrates, so both hold one value at that version, and an edit made on either
-- box afterwards outranks it. A removed launcher's tombstone takes a new version, which outranks
-- the launcher wherever a box still held it before migrating.
CREATE TEMP TABLE tool_launcher_mark AS SELECT sync_rev FROM replica_store;
CREATE TEMP TABLE tool_launcher_held_version AS
SELECT kind, key, version_hlc, version_machine FROM replica_record
WHERE kind IN ('core.terminal_controls', 'core.terminal_keybar', 'core.cmd_palette_menu');

CREATE TEMP TABLE tool_launcher (
    terminal_action_id INTEGER PRIMARY KEY,
    built_in_action_id INTEGER NOT NULL
);
INSERT INTO tool_launcher (terminal_action_id, built_in_action_id)
SELECT launcher.terminal_action_id, built_in.terminal_action_id
FROM terminal_action_text AS launcher
JOIN terminal_action_built_in AS built_in ON built_in.built_in_action =
    CASE launcher.terminal_text
        WHEN 'pwf tui' THEN 'toggle_pwf'
        WHEN 'gtl tui' THEN 'toggle_gtl'
        WHEN 'git-tools tui' THEN 'toggle_gtl'
    END
WHERE launcher.submit = 1;

INSERT INTO terminal_control (terminal_action_id, opacity_behavior)
SELECT DISTINCT launcher.built_in_action_id, 'translucent_until_interaction'
FROM tool_launcher AS launcher
WHERE NOT EXISTS (
    SELECT 1 FROM terminal_control AS control
    WHERE control.terminal_action_id = launcher.built_in_action_id
);

CREATE TEMP TABLE tool_launcher_placement AS
SELECT placement.terminal_controls_id, placement.keyboard_shown,
    min(placement.position) AS position, built_in_control.terminal_control_id
FROM terminal_control_placement AS placement
JOIN terminal_control AS launcher_control USING (terminal_control_id)
JOIN tool_launcher AS launcher ON launcher.terminal_action_id = launcher_control.terminal_action_id
JOIN terminal_control AS built_in_control
    ON built_in_control.terminal_action_id = launcher.built_in_action_id
WHERE NOT EXISTS (
    SELECT 1 FROM terminal_control_placement AS held
    WHERE held.terminal_controls_id = placement.terminal_controls_id
      AND held.keyboard_shown = placement.keyboard_shown
      AND held.terminal_control_id = built_in_control.terminal_control_id
)
GROUP BY placement.terminal_controls_id, placement.keyboard_shown,
    built_in_control.terminal_control_id;
UPDATE terminal_control_placement SET terminal_control_id = (
    SELECT slot.terminal_control_id FROM tool_launcher_placement AS slot
    WHERE slot.terminal_controls_id = terminal_control_placement.terminal_controls_id
      AND slot.keyboard_shown = terminal_control_placement.keyboard_shown
      AND slot.position = terminal_control_placement.position
)
WHERE (terminal_controls_id, keyboard_shown, position) IN (
    SELECT terminal_controls_id, keyboard_shown, position FROM tool_launcher_placement
);
-- An editor still holding an arrangement from before must reload it before saving.
UPDATE terminal_controls SET revision = revision + 1
WHERE terminal_controls_id IN (SELECT terminal_controls_id FROM tool_launcher_placement);

CREATE TEMP TABLE tool_launcher_keybar_slot AS
SELECT slot.terminal_keybar_id, min(slot.position) AS position, launcher.built_in_action_id
FROM terminal_keybar_action AS slot
JOIN tool_launcher AS launcher USING (terminal_action_id)
WHERE NOT EXISTS (
    SELECT 1 FROM terminal_keybar_action AS held
    WHERE held.terminal_keybar_id = slot.terminal_keybar_id
      AND held.terminal_action_id = launcher.built_in_action_id
)
GROUP BY slot.terminal_keybar_id, launcher.built_in_action_id;
UPDATE terminal_keybar_action SET terminal_action_id = (
    SELECT slot.built_in_action_id FROM tool_launcher_keybar_slot AS slot
    WHERE slot.terminal_keybar_id = terminal_keybar_action.terminal_keybar_id
      AND slot.position = terminal_keybar_action.position
)
WHERE (terminal_keybar_id, position) IN (
    SELECT terminal_keybar_id, position FROM tool_launcher_keybar_slot
);

CREATE TEMP TABLE tool_launcher_menu_slot AS
SELECT entry.cmd_palette_menu_id, min(entry.position) AS position, launcher.built_in_action_id
FROM cmd_palette_menu_entry AS entry
JOIN tool_launcher AS launcher USING (terminal_action_id)
WHERE NOT EXISTS (
    SELECT 1 FROM cmd_palette_menu_entry AS held
    WHERE held.cmd_palette_menu_id = entry.cmd_palette_menu_id
      AND held.terminal_action_id = launcher.built_in_action_id
)
GROUP BY entry.cmd_palette_menu_id, launcher.built_in_action_id;
UPDATE cmd_palette_menu_entry SET terminal_action_id = (
    SELECT slot.built_in_action_id FROM tool_launcher_menu_slot AS slot
    WHERE slot.cmd_palette_menu_id = cmd_palette_menu_entry.cmd_palette_menu_id
      AND slot.position = cmd_palette_menu_entry.position
)
WHERE (cmd_palette_menu_id, position) IN (
    SELECT cmd_palette_menu_id, position FROM tool_launcher_menu_slot
);

DELETE FROM terminal_action
WHERE terminal_action_id IN (SELECT terminal_action_id FROM tool_launcher)
  AND terminal_action_id NOT IN (SELECT terminal_action_id FROM terminal_keybar_action)
  AND terminal_action_id NOT IN (
      SELECT terminal_action_id FROM cmd_palette_menu_entry WHERE terminal_action_id IS NOT NULL
  )
  AND terminal_action_id NOT IN (
      SELECT control.terminal_action_id
      FROM terminal_control_placement AS placement
      JOIN terminal_control AS control USING (terminal_control_id)
      WHERE control.terminal_action_id IS NOT NULL
  );

UPDATE replica_record SET
    version_hlc = (
        SELECT held.version_hlc FROM tool_launcher_held_version AS held
        WHERE held.kind = replica_record.kind AND held.key = replica_record.key
    ),
    version_machine = (
        SELECT held.version_machine FROM tool_launcher_held_version AS held
        WHERE held.kind = replica_record.kind AND held.key = replica_record.key
    )
WHERE sync_rev > (SELECT sync_rev FROM tool_launcher_mark)
  AND (kind, key) IN (SELECT kind, key FROM tool_launcher_held_version);

DROP TABLE tool_launcher_menu_slot;
DROP TABLE tool_launcher_keybar_slot;
DROP TABLE tool_launcher_placement;
DROP TABLE tool_launcher;
DROP TABLE tool_launcher_held_version;
DROP TABLE tool_launcher_mark;
