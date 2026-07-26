ALTER TABLE tab_profile
ADD COLUMN all_files_enabled INTEGER NOT NULL DEFAULT 0
CHECK (all_files_enabled IN (0, 1));
