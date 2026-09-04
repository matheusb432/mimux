ALTER TABLE system_settings
ADD COLUMN file_icon_theme TEXT NOT NULL DEFAULT 'catppuccin_latte'
CHECK (
    file_icon_theme IN (
        'catppuccin_latte',
        'catppuccin_macchiato',
        'material'
    )
);
