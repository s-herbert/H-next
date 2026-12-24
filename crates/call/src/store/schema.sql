-- IDs are permanent in one profile. A parent always predates its child,
-- even if imported timestamps go backwards. This excludes cycles by construction.
CREATE TABLE conversation(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 title TEXT NOT NULL,
 selected INTEGER,
 FOREIGN KEY(id,selected) REFERENCES message(conversation,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE message(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 conversation INTEGER NOT NULL REFERENCES conversation(id) ON DELETE CASCADE,
 parent INTEGER CHECK(parent < id),
 role TEXT NOT NULL CHECK(role IN ('assistant','user','system')),
 speaker TEXT,
 name TEXT NOT NULL,
 body TEXT NOT NULL,
 stamp INTEGER NOT NULL,
 original_date TEXT,
 hidden INTEGER NOT NULL DEFAULT 0 CHECK(hidden IN (0,1)),
 UNIQUE(conversation,id),
 FOREIGN KEY(conversation,parent) REFERENCES message(conversation,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX continuation ON message(conversation,parent,stamp DESC,id);
CREATE INDEX siblings ON message(conversation,parent,role,id);

CREATE VIRTUAL TABLE search USING fts5(body,tokenize='trigram');
CREATE TRIGGER index_insert AFTER INSERT ON message WHEN NOT NEW.hidden AND NEW.body<>''
BEGIN INSERT INTO search(rowid,body) VALUES(NEW.id,NEW.body); END;
CREATE TRIGGER index_update AFTER UPDATE OF body,hidden ON message
WHEN OLD.body<>NEW.body OR OLD.hidden<>NEW.hidden BEGIN
 DELETE FROM search WHERE rowid=OLD.id;
 INSERT INTO search(rowid,body) SELECT NEW.id,NEW.body WHERE NOT NEW.hidden AND NEW.body<>'';
END;
CREATE TRIGGER index_delete AFTER DELETE ON message BEGIN
 DELETE FROM search WHERE rowid=OLD.id;
END;

CREATE TABLE attachment(id INTEGER PRIMARY KEY AUTOINCREMENT, mime TEXT NOT NULL, bytes BLOB NOT NULL) STRICT;
CREATE TABLE attached(
 message INTEGER NOT NULL REFERENCES message(id) ON DELETE CASCADE,
 attachment INTEGER NOT NULL REFERENCES attachment(id), PRIMARY KEY(message,attachment)
) STRICT;
CREATE INDEX references_to ON attached(attachment);
CREATE TRIGGER release_attachment AFTER DELETE ON attached BEGIN
 DELETE FROM attachment WHERE id=OLD.attachment AND NOT EXISTS(SELECT 1 FROM attached WHERE attachment=OLD.attachment);
END;

CREATE TABLE sidequest(
 child INTEGER PRIMARY KEY REFERENCES conversation(id) ON DELETE CASCADE,
 main INTEGER NOT NULL REFERENCES conversation(id),
 anchor INTEGER NOT NULL UNIQUE,
 status TEXT NOT NULL CHECK(status IN ('active','paused','ended')),
 summary TEXT,
 CHECK(child<>main),
 FOREIGN KEY(main,anchor) REFERENCES message(conversation,id)
) STRICT;
CREATE UNIQUE INDEX one_active ON sidequest(main) WHERE status='active';

CREATE TABLE preset(id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, removed INTEGER NOT NULL DEFAULT 0) STRICT;
CREATE TABLE revision(
 id INTEGER PRIMARY KEY AUTOINCREMENT, preset INTEGER NOT NULL REFERENCES preset(id),
 document TEXT NOT NULL CHECK(json_valid(document))
) STRICT;
CREATE INDEX by_preset ON revision(preset,id DESC);
CREATE TABLE binding(
 conversation INTEGER PRIMARY KEY REFERENCES conversation(id) ON DELETE CASCADE,
 revision INTEGER NOT NULL REFERENCES revision(id),
 route TEXT NOT NULL,
 speaker TEXT NOT NULL, display TEXT NOT NULL
) STRICT;

CREATE TABLE turn(
 id INTEGER PRIMARY KEY AUTOINCREMENT, reply INTEGER NOT NULL UNIQUE REFERENCES message(id) ON DELETE CASCADE,
 revision INTEGER NOT NULL REFERENCES revision(id), route TEXT NOT NULL, stopped INTEGER NOT NULL DEFAULT 0 CHECK(stopped IN(0,1))
) STRICT;
CREATE TABLE request(
 id INTEGER PRIMARY KEY AUTOINCREMENT, turn INTEGER NOT NULL REFERENCES turn(id) ON DELETE CASCADE,
 state TEXT NOT NULL DEFAULT 'running', model TEXT, usage TEXT, body TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE INDEX turn_round ON request(turn,id);
CREATE UNIQUE INDEX one_running ON request(turn) WHERE state='running';
CREATE TABLE effect(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 request INTEGER NOT NULL REFERENCES request(id) ON DELETE CASCADE,
 external_id TEXT NOT NULL, owner INTEGER, name TEXT NOT NULL,
 arguments TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'proposed', result TEXT,
 CHECK((owner IS NULL) = (name = 'speak')),
 UNIQUE(request,external_id)
) STRICT;
PRAGMA application_id=1213093972;
PRAGMA user_version=2;
