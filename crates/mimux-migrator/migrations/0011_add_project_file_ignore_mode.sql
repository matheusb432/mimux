ALTER TABLE project
ADD COLUMN file_ignore_mode TEXT NOT NULL DEFAULT 'gitignore'
CHECK (file_ignore_mode IN ('show_all', 'gitignore'));
