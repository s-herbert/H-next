-- Existing sidequests used full history. New ones default to an entry summary.
ALTER TABLE sidequest ADD COLUMN entry_summary TEXT;
ALTER TABLE sidequest ADD COLUMN full_history INTEGER NOT NULL DEFAULT 0 CHECK(full_history IN (0,1));
UPDATE sidequest SET full_history=1;
ALTER TABLE request ADD COLUMN fragments TEXT;
ALTER TABLE request ADD COLUMN shown TEXT;
ALTER TABLE request ADD COLUMN steer TEXT;
ALTER TABLE request ADD COLUMN delivery TEXT;
ALTER TABLE effect ADD COLUMN delivery TEXT;
ALTER TABLE effect ADD COLUMN dispatch_key TEXT;
CREATE TABLE steer_file(
 request INTEGER NOT NULL REFERENCES request(id) ON DELETE CASCADE,
 attachment INTEGER NOT NULL REFERENCES attachment(id),
 PRIMARY KEY(request,attachment)
) STRICT;
CREATE TRIGGER release_steer AFTER DELETE ON steer_file BEGIN
 DELETE FROM attachment WHERE id=OLD.attachment;
END;

CREATE TABLE speech_cache(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 inputs TEXT NOT NULL UNIQUE,
 pcm BLOB NOT NULL,
 alignment TEXT NOT NULL
) STRICT;

CREATE TABLE task_report(
 request INTEGER NOT NULL REFERENCES request(id) ON DELETE CASCADE,
 task TEXT NOT NULL,
 outcome TEXT NOT NULL,
 PRIMARY KEY(request,task)
) STRICT;
PRAGMA user_version=3;
