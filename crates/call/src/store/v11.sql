-- Keep the branch selected in a portable transcript when walking down
-- from an earlier message. Swipe dates can arrive out of order.
ALTER TABLE message ADD COLUMN import_alternate INTEGER NOT NULL DEFAULT 0 CHECK(import_alternate IN (0,1));
DROP INDEX continuation;
CREATE INDEX continuation ON message(conversation,parent,import_alternate,stamp DESC,id);

-- v2..v10 kept the row number as the clock. Repair only timestamps we can
-- identify. The old files did not mark alternatives or undated imports.
UPDATE message SET stamp=CASE
  WHEN json_type(original_date)='integer' THEN json_extract(original_date,'$')
  WHEN json_type(original_date)='text' AND json_extract(original_date,'$') GLOB '????-??-??[T ]*'
    THEN coalesce(CAST(round(unixepoch(json_extract(original_date,'$'),'subsec')*1000) AS INTEGER),0)
  ELSE 0 END
WHERE original_date IS NOT NULL AND json_valid(original_date);
PRAGMA user_version=11;

