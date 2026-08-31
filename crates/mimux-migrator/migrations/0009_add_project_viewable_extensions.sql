ALTER TABLE project
ADD COLUMN viewable_extensions TEXT NOT NULL DEFAULT '["md"]'
CHECK (
    json_valid(viewable_extensions)
    AND json_type(viewable_extensions) = 'array'
    AND json_array_length(viewable_extensions) <= 32
);
