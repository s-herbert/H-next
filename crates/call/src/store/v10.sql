-- Never scan old PCM or alignment payloads on a live insert. The one-off
-- conversion and subsequent changes are in the writer's transaction.
CREATE TABLE speech_usage(
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 entries INTEGER NOT NULL CHECK(entries>=0),
 bytes INTEGER NOT NULL CHECK(bytes>=0)
) STRICT;
INSERT INTO speech_usage SELECT 1,count(*),coalesce(sum(
 length(pcm)+length(cast(inputs AS blob))+length(cast(alignment AS blob))
),0) FROM speech_cache;

-- Entries are immutable. A refresh is a delete followed by an insert so
-- accounting doesn't depend on SQLite's recursive trigger configuration.
CREATE TRIGGER speech_insert AFTER INSERT ON speech_cache BEGIN
 UPDATE speech_usage SET entries=entries+1,
  bytes=bytes+length(new.pcm)+length(cast(new.inputs AS blob))+length(cast(new.alignment AS blob));
END;
CREATE TRIGGER speech_delete AFTER DELETE ON speech_cache BEGIN
 UPDATE speech_usage SET entries=entries-1,
  bytes=bytes-length(old.pcm)-length(cast(old.inputs AS blob))-length(cast(old.alignment AS blob));
END;
PRAGMA user_version=10;
