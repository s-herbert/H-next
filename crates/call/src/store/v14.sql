-- The last saved use of one set is its placement record. No registry,
-- copies of instructions, or rows for the other combinations.
CREATE INDEX by_character_source ON revision(
  preset, json_extract(document,'$.character_source.preset'), id DESC
) WHERE json_extract(document,'$.character_source.preset') IS NOT NULL;
PRAGMA user_version=14;
