ALTER TABLE project
ADD COLUMN push_notifications INTEGER
CHECK (push_notifications IN (0, 1));

UPDATE project
SET push_notifications = 1
WHERE push_notifications_enabled = 1;

ALTER TABLE project DROP COLUMN push_notifications_enabled;

ALTER TABLE project RENAME COLUMN push_notifications TO push_notifications_enabled;
