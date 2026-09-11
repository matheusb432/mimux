ALTER TABLE project
ADD COLUMN push_notifications_enabled INTEGER NOT NULL DEFAULT 0
CHECK (push_notifications_enabled IN (0, 1));
