ALTER TABLE profile
ADD COLUMN file_filter TEXT NOT NULL DEFAULT 'profile_projects'
CHECK (file_filter IN ('profile_projects', 'all_files'));

UPDATE profile
SET file_filter = CASE all_files_enabled
    WHEN 1 THEN 'all_files'
    ELSE 'profile_projects'
END;

ALTER TABLE profile
DROP COLUMN all_files_enabled;
