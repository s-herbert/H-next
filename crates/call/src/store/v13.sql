-- Entry and return summaries spend tokens without creating a chat turn.
-- Keep attribution, never duplicate the source transcript or store drafts.
CREATE TABLE summary_request(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 conversation INTEGER NOT NULL REFERENCES conversation(id) ON DELETE CASCADE,
 anchor INTEGER REFERENCES message(id) ON DELETE SET NULL,
 direction TEXT NOT NULL CHECK(direction IN ('entry','return')),
 stamp INTEGER NOT NULL,
 revision INTEGER NOT NULL REFERENCES revision(id),
 route TEXT NOT NULL,
 generation TEXT NOT NULL,
 state TEXT NOT NULL DEFAULT 'running',
 provider TEXT,
 model TEXT,
 usage TEXT,
 charge TEXT
) STRICT;
CREATE INDEX summary_by_call ON summary_request(conversation,id DESC);
CREATE INDEX summary_by_anchor ON summary_request(anchor);
CREATE INDEX summary_pending ON summary_request(state) WHERE state='running';
PRAGMA user_version=13;

