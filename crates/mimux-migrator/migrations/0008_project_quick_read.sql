ALTER TABLE project
ADD COLUMN quick_read_mode TEXT NOT NULL DEFAULT 'all'
CHECK (quick_read_mode IN ('all', 'include', 'exclude', 'disabled'));
