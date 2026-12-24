CREATE TABLE player (
  conversation INTEGER NOT NULL REFERENCES conversation(id) ON DELETE CASCADE,
  slot INTEGER NOT NULL CHECK(slot BETWEEN 0 AND 3),
  playlist TEXT NOT NULL CHECK(json_valid(playlist)),
  PRIMARY KEY(conversation,slot)
) STRICT;
PRAGMA user_version=9;
