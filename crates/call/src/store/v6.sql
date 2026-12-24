-- Plan size is descriptive. No timer or heuristic advances the phase.
ALTER TABLE sidequest ADD COLUMN phases INTEGER CHECK(phases>0);
ALTER TABLE sidequest ADD COLUMN total_msgs INTEGER CHECK(total_msgs>0);
ALTER TABLE request ADD COLUMN activity_ms INTEGER;
CREATE INDEX quest_anchor ON sidequest(main,anchor);
PRAGMA user_version=6;
