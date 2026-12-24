-- Ordered block IDs and variant offsets in the immutable preset revision.
-- NULL on older turns. Never reconstruct trigger decisions from today's path.
ALTER TABLE turn ADD COLUMN selection TEXT
    CHECK(selection IS NULL OR (json_valid(selection) AND json_type(selection)='array'));
PRAGMA user_version=15;
