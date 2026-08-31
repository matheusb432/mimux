CREATE TRIGGER system_settings_prevent_delete
BEFORE DELETE ON system_settings
BEGIN
    SELECT RAISE(ABORT, 'system settings row cannot be deleted');
END;
