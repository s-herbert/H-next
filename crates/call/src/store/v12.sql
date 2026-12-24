-- Only input explicitly submitted to the one live queue is journaled.
-- This is never an instruction to dispatch. On reopen fold it back into
-- the conversation draft, before text typed while the slot was occupied.
CREATE TABLE pending_input(
 conversation INTEGER PRIMARY KEY REFERENCES conversation(id) ON DELETE CASCADE,
 turn INTEGER NOT NULL UNIQUE REFERENCES turn(id) ON DELETE CASCADE,
 body TEXT NOT NULL
) STRICT;
CREATE TABLE composer_file(
 conversation INTEGER NOT NULL REFERENCES conversation(id) ON DELETE CASCADE,
 ordinal INTEGER NOT NULL CHECK(ordinal BETWEEN 0 AND 7),
 mime TEXT NOT NULL,
 data BLOB NOT NULL CHECK(length(data)<=33554432),
 PRIMARY KEY(conversation,ordinal)
) STRICT;
PRAGMA user_version=12;
