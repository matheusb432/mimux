-- Whether `mimux project deliver` sends this box's build of the project to the other boxes.
ALTER TABLE project ADD COLUMN build_delivery TEXT NOT NULL DEFAULT 'on'
    CHECK (build_delivery IN ('on', 'off'));
