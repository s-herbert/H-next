// Stable IDs are public. The integer key supplies order and the FTS rowid.
// Composite foreign keys prevent a parent or active pointer crossing chats.
export const chatSchema = `
CREATE TABLE conversations(
 id TEXT PRIMARY KEY,
 title TEXT NOT NULL,
 created_at ANY NOT NULL CHECK(typeof(created_at) IN ('text','real','integer')),
 updated_at INTEGER NOT NULL,
 active_id TEXT,
 user TEXT NOT NULL,
 character TEXT NOT NULL,
 FOREIGN KEY(id,active_id) REFERENCES messages(conversation_id,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX by_recent ON conversations(updated_at DESC);

CREATE TABLE messages(
 seq INTEGER PRIMARY KEY,
 id TEXT NOT NULL UNIQUE,
 conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
 parent_id TEXT,
 role TEXT NOT NULL CHECK(role IN ('user','assistant','system','tool')),
 speaker TEXT NOT NULL,
 content TEXT NOT NULL,
 stamp ANY NOT NULL CHECK(typeof(stamp) IN ('text','real','integer')),
 status TEXT NOT NULL CHECK(status IN ('complete','streaming','failed','skipped','cancelled','interrupted')),
 hidden INTEGER NOT NULL DEFAULT 0 CHECK(hidden IN(0,1)),
 kind TEXT CHECK(kind IS NULL OR kind='sidequest-checkpoint'),
 sidequest TEXT,
 tool_call_id TEXT,
 tool_name TEXT,
 error TEXT,
 thinking TEXT,
 usage TEXT CHECK(usage IS NULL OR json_valid(usage)),
 image TEXT CHECK(image IS NULL OR json_valid(image)),
 UNIQUE(conversation_id,id),
 CHECK(id IS NOT parent_id),
 FOREIGN KEY(conversation_id,parent_id) REFERENCES messages(conversation_id,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX by_conversation ON messages(conversation_id,seq);
CREATE INDEX by_parent ON messages(conversation_id,parent_id);
CREATE INDEX pending ON messages(status) WHERE status='streaming';
CREATE UNIQUE INDEX by_call ON messages(parent_id,tool_call_id) WHERE role='tool';

CREATE TABLE tool_calls(
 message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
 ordinal INTEGER NOT NULL,
 call_id TEXT NOT NULL,
 name TEXT NOT NULL,
 arguments TEXT NOT NULL CHECK(json_type(arguments)='object'),
 replayable INTEGER NOT NULL,
 owner TEXT, body_offset INTEGER, round INTEGER, signature TEXT,
 PRIMARY KEY(message_id,ordinal), UNIQUE(message_id,call_id)
) STRICT;

CREATE TABLE message_plugin_data(
 plugin_id TEXT NOT NULL,
 message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
 data TEXT NOT NULL CHECK(json_valid(data)),
 PRIMARY KEY(message_id,plugin_id)
) STRICT;
CREATE TABLE conversation_plugin_data(
 plugin_id TEXT NOT NULL,
 conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
 data TEXT NOT NULL CHECK(json_valid(data)),
 PRIMARY KEY(conversation_id,plugin_id)
) STRICT;

CREATE TABLE sidequests(
 id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
 origin TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
 anchor TEXT NOT NULL,
 name TEXT NOT NULL,
 checkpoint TEXT REFERENCES messages(id) ON DELETE SET NULL,
 CHECK(origin<>id),
 FOREIGN KEY(origin,anchor) REFERENCES messages(conversation_id,id) ON DELETE CASCADE
) STRICT;
CREATE INDEX quest_parent ON sidequests(origin,anchor);
CREATE INDEX quest_end ON sidequests(checkpoint);

CREATE VIRTUAL TABLE search_index USING fts5(content, tokenize='trigram');
CREATE TRIGGER insert_text AFTER INSERT ON messages
 WHEN new.hidden=0 AND new.role<>'tool' AND length(new.content)>0 BEGIN
 INSERT INTO search_index(rowid,content) VALUES(new.seq,new.content);
END;
CREATE TRIGGER remove_text AFTER DELETE ON messages
 WHEN old.hidden=0 AND old.role<>'tool' AND length(old.content)>0 BEGIN
 DELETE FROM search_index WHERE rowid=old.seq;
END;
CREATE TRIGGER change_text AFTER UPDATE OF content,hidden ON messages
 WHEN new.role<>'tool' AND (new.hidden<>old.hidden OR new.content<>old.content) BEGIN
 DELETE FROM search_index WHERE rowid=old.seq AND old.hidden=0 AND length(old.content)>0;
 INSERT INTO search_index(rowid,content) SELECT new.seq,new.content WHERE new.hidden=0 AND length(new.content)>0;
END;
`
