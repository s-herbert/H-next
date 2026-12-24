-- Retain the offered definitions, never credentials or a copy of private
-- provider state. Only a fresh turn can authorize new execution.
ALTER TABLE turn ADD COLUMN offered TEXT CHECK(offered IS NULL OR json_valid(offered));
PRAGMA user_version=7;
