ALTER TABLE turn ADD COLUMN generation TEXT CHECK(generation IS NULL OR json_valid(generation));
ALTER TABLE request ADD COLUMN provider TEXT;
ALTER TABLE request ADD COLUMN charge TEXT CHECK(charge IS NULL OR json_valid(charge));
PRAGMA user_version=8;
