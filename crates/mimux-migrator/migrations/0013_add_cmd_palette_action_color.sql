ALTER TABLE cmd_palette_action ADD COLUMN color_override TEXT
CHECK (
    color_override IS NULL
    OR (
        length(color_override) = 7
        AND substr(color_override, 1, 1) = '#'
        AND substr(color_override, 2) NOT GLOB '*[^0-9a-f]*'
    )
);
