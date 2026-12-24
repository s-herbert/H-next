-- Preferences never contain credentials, live activations or pending work.
CREATE TABLE preference(
 key TEXT PRIMARY KEY NOT NULL,
 value TEXT NOT NULL CHECK(json_valid(value))
) STRICT;
CREATE TABLE call_state(
 conversation INTEGER PRIMARY KEY REFERENCES conversation(id) ON DELETE CASCADE,
 draft TEXT NOT NULL DEFAULT '',
 variables TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(variables)),
 tags TEXT NOT NULL DEFAULT '[]' CHECK(json_valid(tags)),
 expiry INTEGER NOT NULL DEFAULT 0 CHECK(expiry>=0)
) STRICT;
CREATE INDEX call_parent ON sidequest(main);
CREATE INDEX bound_preset ON binding(revision);
PRAGMA user_version=5;
