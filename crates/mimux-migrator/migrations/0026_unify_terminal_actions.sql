CREATE TABLE terminal_action_kind (
    terminal_action_kind TEXT PRIMARY KEY NOT NULL
        CHECK (terminal_action_kind IN ('text', 'key_combination', 'built_in'))
) STRICT;
INSERT INTO terminal_action_kind VALUES ('text'), ('key_combination'), ('built_in');

CREATE TABLE terminal_action (
    terminal_action_id INTEGER PRIMARY KEY,
    terminal_action_kind TEXT NOT NULL REFERENCES terminal_action_kind,
    display_name TEXT CHECK (display_name IS NULL OR (
        length(CAST(display_name AS BLOB)) BETWEEN 1 AND 64 AND display_name = trim(display_name)
    )),
    icon_id TEXT CHECK (icon_id IS NULL OR (
        length(icon_id) BETWEEN 1 AND 64 AND icon_id = lower(icon_id)
        AND icon_id NOT GLOB '*[^a-z0-9-]*' AND icon_id NOT LIKE '-%'
        AND icon_id NOT LIKE '%-' AND icon_id NOT LIKE '%--%'
    )),
    color_override TEXT CHECK (color_override IS NULL OR (
        length(color_override) = 7 AND substr(color_override, 1, 1) = '#'
        AND substr(color_override, 2) NOT GLOB '*[^0-9a-f]*'
    )),
    -- Deferred references require exactly one matching payload at commit.
    text_id INTEGER GENERATED ALWAYS AS (CASE WHEN terminal_action_kind = 'text' THEN terminal_action_id END)
        REFERENCES terminal_action_text (terminal_action_id) DEFERRABLE INITIALLY DEFERRED,
    key_combination_id INTEGER GENERATED ALWAYS AS (CASE WHEN terminal_action_kind = 'key_combination' THEN terminal_action_id END)
        REFERENCES terminal_action_key_combination (terminal_action_id) DEFERRABLE INITIALLY DEFERRED,
    built_in_id INTEGER GENERATED ALWAYS AS (CASE WHEN terminal_action_kind = 'built_in' THEN terminal_action_id END)
        REFERENCES terminal_action_built_in (terminal_action_id) DEFERRABLE INITIALLY DEFERRED,
    CHECK (icon_id IS NOT NULL OR (display_name IS NULL AND color_override IS NULL)),
    UNIQUE (terminal_action_id, terminal_action_kind)
) STRICT;

CREATE UNIQUE INDEX terminal_action_custom_label_unique ON terminal_action (display_name)
WHERE terminal_action_kind <> 'built_in';
CREATE INDEX terminal_action_display_name_nocase ON terminal_action (display_name COLLATE NOCASE, terminal_action_id);

CREATE TABLE terminal_action_text (
    terminal_action_id INTEGER PRIMARY KEY,
    terminal_action_kind TEXT GENERATED ALWAYS AS ('text'),
    terminal_text TEXT NOT NULL CHECK (length(CAST(terminal_text AS BLOB)) BETWEEN 1 AND 512),
    submit INTEGER NOT NULL CHECK (submit IN (0, 1)),
    FOREIGN KEY (terminal_action_id, terminal_action_kind)
        REFERENCES terminal_action (terminal_action_id, terminal_action_kind)
        ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE terminal_action_key_combination (
    terminal_action_id INTEGER PRIMARY KEY,
    terminal_action_kind TEXT GENERATED ALWAYS AS ('key_combination'),
    key TEXT NOT NULL CHECK (
        (length(key) = 1 AND unicode(key) BETWEEN 32 AND 126)
        OR key IN ('enter', 'escape', 'tab', 'backspace', 'arrow_up', 'arrow_down', 'arrow_left', 'arrow_right', 'home', 'end')
    ),
    modifier TEXT CHECK (modifier IS NULL OR modifier IN ('control', 'alt')),
    CHECK (modifier IS NULL OR (length(key) = 1 AND unicode(key) BETWEEN 32 AND 126)),
    CHECK (modifier IS NULL OR modifier <> 'control' OR key GLOB '[A-Za-z]'),
    FOREIGN KEY (terminal_action_id, terminal_action_kind)
        REFERENCES terminal_action (terminal_action_id, terminal_action_kind)
        ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED
) STRICT;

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
        'quick_upload'
    )),
    FOREIGN KEY (terminal_action_id, terminal_action_kind)
        REFERENCES terminal_action (terminal_action_id, terminal_action_kind)
        ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED
) STRICT;

INSERT INTO terminal_action (terminal_action_id, terminal_action_kind, display_name, icon_id, color_override)
SELECT cmd_palette_action_id, CASE cmd_palette_action_kind WHEN 'keypress' THEN 'key_combination' ELSE 'text' END,
    display_name, icon_id, color_override FROM cmd_palette_action;
INSERT INTO terminal_action_text (terminal_action_id, terminal_text, submit)
SELECT cmd_palette_action_id, terminal_text, terminal_text_submit FROM cmd_palette_action WHERE cmd_palette_action_kind = 'text';
INSERT INTO terminal_action_key_combination (terminal_action_id, key, modifier)
SELECT cmd_palette_action_id, keypress_key, keypress_modifier FROM cmd_palette_action WHERE cmd_palette_action_kind = 'keypress';

CREATE TEMP TABLE built_in_action_seed (terminal_action_id INTEGER PRIMARY KEY, built_in_action TEXT NOT NULL);
WITH behaviors(built_in_action) AS (VALUES
    ('escape'),
    ('tab'),
    ('control'),
    ('alt'),
    ('interrupt'),
    ('backspace'),
    ('left'),
    ('up'),
    ('down'),
    ('right'),
    ('home'),
    ('end'),
    ('open_terminal_picker'),
    ('create_project_session'),
    ('paste_clipboard'),
    ('begin_selection'),
    ('open_settings'),
    ('cycle_theme'),
    ('quick_upload')
)
INSERT INTO built_in_action_seed
SELECT (SELECT COALESCE(MAX(terminal_action_id), 0) FROM terminal_action) + row_number() OVER (), built_in_action FROM behaviors;
INSERT INTO terminal_action (terminal_action_id, terminal_action_kind, display_name, icon_id, color_override)
SELECT seed.terminal_action_id, 'built_in', appearance.label, appearance.icon, appearance.color
FROM built_in_action_seed seed LEFT JOIN terminal_built_in_action_appearance appearance ON appearance.action = seed.built_in_action;
INSERT INTO terminal_action_built_in (terminal_action_id, built_in_action)
SELECT terminal_action_id, built_in_action FROM built_in_action_seed;

CREATE TABLE cmd_palette_menu_entry_new (
    cmd_palette_menu_entry_id INTEGER PRIMARY KEY,
    profile_id                INTEGER NOT NULL,
    cmd_palette_menu_id       INTEGER NOT NULL,
    position                  INTEGER NOT NULL CHECK (position >= 0),
    terminal_action_id     INTEGER
        REFERENCES "terminal_action" (terminal_action_id) ON DELETE RESTRICT,
    child_cmd_palette_menu_id INTEGER,
    FOREIGN KEY (profile_id, cmd_palette_menu_id)
        REFERENCES cmd_palette_menu (profile_id, cmd_palette_menu_id)
        ON DELETE CASCADE,
    FOREIGN KEY (profile_id, child_cmd_palette_menu_id)
        REFERENCES cmd_palette_menu (profile_id, cmd_palette_menu_id)
        ON DELETE RESTRICT,
    CHECK (
        (terminal_action_id IS NOT NULL)
        + (child_cmd_palette_menu_id IS NOT NULL)
        = 1
    ),
    CHECK (
        child_cmd_palette_menu_id IS NULL
        OR child_cmd_palette_menu_id <> cmd_palette_menu_id
    ),
    UNIQUE (cmd_palette_menu_id, position)
) STRICT;

INSERT INTO cmd_palette_menu_entry_new (cmd_palette_menu_entry_id, profile_id, cmd_palette_menu_id, position, terminal_action_id, child_cmd_palette_menu_id)
SELECT placement.cmd_palette_menu_entry_id, placement.profile_id, placement.cmd_palette_menu_id, placement.position, COALESCE(placement.cmd_palette_action_id, seed.terminal_action_id), child_cmd_palette_menu_id
FROM cmd_palette_menu_entry placement LEFT JOIN built_in_action_seed seed ON seed.built_in_action = placement.built_in_action;
DROP TABLE cmd_palette_menu_entry;
ALTER TABLE cmd_palette_menu_entry_new RENAME TO cmd_palette_menu_entry;

CREATE TABLE profile_keybar_action_new (
    profile_keybar_action_id INTEGER PRIMARY KEY,
    profile_id               INTEGER NOT NULL
        REFERENCES profile (profile_id) ON DELETE CASCADE,
    position                 INTEGER NOT NULL CHECK (position BETWEEN 0 AND 31),
    terminal_action_id    INTEGER NOT NULL
        REFERENCES "terminal_action" (terminal_action_id) ON DELETE RESTRICT,
    UNIQUE (profile_id, position)
) STRICT;

INSERT INTO profile_keybar_action_new (profile_keybar_action_id, profile_id, position, terminal_action_id)
SELECT placement.profile_keybar_action_id, placement.profile_id, placement.position, COALESCE(placement.cmd_palette_action_id, seed.terminal_action_id)
FROM profile_keybar_action placement LEFT JOIN built_in_action_seed seed ON seed.built_in_action = placement.built_in_action;
DROP TABLE profile_keybar_action;
ALTER TABLE profile_keybar_action_new RENAME TO profile_keybar_action;

DROP TABLE built_in_action_seed;
DROP TABLE terminal_built_in_action_appearance;
DROP TABLE cmd_palette_action;
DROP TABLE cmd_palette_action_kind;

CREATE INDEX cmd_palette_menu_entry_action
ON cmd_palette_menu_entry (terminal_action_id)
WHERE terminal_action_id IS NOT NULL;

CREATE UNIQUE INDEX cmd_palette_menu_entry_action_unique
ON cmd_palette_menu_entry (cmd_palette_menu_id, terminal_action_id)
WHERE terminal_action_id IS NOT NULL;

CREATE INDEX cmd_palette_menu_entry_child
ON cmd_palette_menu_entry (child_cmd_palette_menu_id)
WHERE child_cmd_palette_menu_id IS NOT NULL;

CREATE UNIQUE INDEX cmd_palette_menu_entry_child_unique
ON cmd_palette_menu_entry (cmd_palette_menu_id, child_cmd_palette_menu_id)
WHERE child_cmd_palette_menu_id IS NOT NULL;

CREATE INDEX cmd_palette_menu_entry_profile_order
ON cmd_palette_menu_entry (profile_id, cmd_palette_menu_id, position);

CREATE INDEX profile_keybar_action_terminal_action
ON profile_keybar_action (terminal_action_id)
WHERE terminal_action_id IS NOT NULL;

CREATE UNIQUE INDEX profile_keybar_action_terminal_action_unique
ON profile_keybar_action (profile_id, terminal_action_id)
WHERE terminal_action_id IS NOT NULL;

CREATE TRIGGER terminal_action_display_name_control_insert
BEFORE INSERT ON terminal_action
WHEN NEW.display_name IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'terminal action label contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.display_name)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.display_name, position, 1)) < 32
            OR unicode(substr(NEW.display_name, position, 1)) = 127
            OR unicode(substr(NEW.display_name, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER terminal_action_display_name_control_update
BEFORE UPDATE OF display_name ON terminal_action
WHEN NEW.display_name IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'terminal action label contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.display_name)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.display_name, position, 1)) < 32
            OR unicode(substr(NEW.display_name, position, 1)) = 127
            OR unicode(substr(NEW.display_name, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER terminal_action_terminal_text_control_insert
BEFORE INSERT ON terminal_action_text
WHEN NEW.terminal_text IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'terminal action text contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.terminal_text)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.terminal_text, position, 1)) < 32
            OR unicode(substr(NEW.terminal_text, position, 1)) = 127
            OR unicode(substr(NEW.terminal_text, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER terminal_action_terminal_text_control_update
BEFORE UPDATE OF terminal_text ON terminal_action_text
WHEN NEW.terminal_text IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'terminal action text contains a control character')
    WHERE EXISTS (
        WITH RECURSIVE character_position(position) AS (
            SELECT 1
            UNION ALL
            SELECT position + 1
            FROM character_position
            WHERE position < length(NEW.terminal_text)
        )
        SELECT 1
        FROM character_position
        WHERE
            unicode(substr(NEW.terminal_text, position, 1)) < 32
            OR unicode(substr(NEW.terminal_text, position, 1)) = 127
            OR unicode(substr(NEW.terminal_text, position, 1)) BETWEEN 128 AND 159
    );
END;

CREATE TRIGGER cmd_palette_menu_entry_cycle_insert
BEFORE INSERT ON cmd_palette_menu_entry
WHEN NEW.child_cmd_palette_menu_id IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette menu cycle')
    WHERE EXISTS (
        WITH RECURSIVE descendant(cmd_palette_menu_id) AS (
            SELECT NEW.child_cmd_palette_menu_id
            UNION
            SELECT cmd_palette_menu_entry.child_cmd_palette_menu_id
            FROM cmd_palette_menu_entry
            JOIN descendant
              ON descendant.cmd_palette_menu_id = cmd_palette_menu_entry.cmd_palette_menu_id
            WHERE cmd_palette_menu_entry.child_cmd_palette_menu_id IS NOT NULL
        )
        SELECT 1
        FROM descendant
        WHERE cmd_palette_menu_id = NEW.cmd_palette_menu_id
    );
END;

CREATE TRIGGER cmd_palette_menu_entry_cycle_update
BEFORE UPDATE OF profile_id, cmd_palette_menu_id, child_cmd_palette_menu_id ON cmd_palette_menu_entry
WHEN NEW.child_cmd_palette_menu_id IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'command palette menu cycle')
    WHERE EXISTS (
        WITH RECURSIVE descendant(cmd_palette_menu_id) AS (
            SELECT NEW.child_cmd_palette_menu_id
            UNION
            SELECT cmd_palette_menu_entry.child_cmd_palette_menu_id
            FROM cmd_palette_menu_entry
            JOIN descendant
              ON descendant.cmd_palette_menu_id = cmd_palette_menu_entry.cmd_palette_menu_id
            WHERE
                cmd_palette_menu_entry.child_cmd_palette_menu_id IS NOT NULL
                AND cmd_palette_menu_entry.cmd_palette_menu_entry_id <> OLD.cmd_palette_menu_entry_id
        )
        SELECT 1
        FROM descendant
        WHERE cmd_palette_menu_id = NEW.cmd_palette_menu_id
    );
END;

