ALTER TABLE project ADD COLUMN upload_directory_kind TEXT NOT NULL DEFAULT 'relative'
    CHECK (upload_directory_kind IN ('relative', 'absolute'));
ALTER TABLE project ADD COLUMN upload_directory TEXT NOT NULL DEFAULT '.mimux/uploaded'
    CHECK (
        length(upload_directory) BETWEEN 1 AND 4096
        AND (substr(upload_directory, 1, 1) = '/') = (upload_directory_kind = 'absolute')
    );
