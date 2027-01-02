-- play_history v6 -> v7. Up to v6 a row was written when a song started, so skipped songs and
-- failed starts became rows too, and listen_ms held the position at the end, not the time heard.
-- Nothing is deleted: rows that were no real listens get counted = 0.
CREATE TABLE play_history_v6 AS SELECT * FROM play_history;
ALTER TABLE play_history ADD COLUMN counted INTEGER NOT NULL DEFAULT 1;
-- 0. the newest row was still playing: its last saved position is in queue_resume
UPDATE play_history SET listen_ms = (SELECT position_ms FROM queue_resume q WHERE q.track_id = play_history.track_id)
 WHERE listen_ms = 0 AND seq = (SELECT MAX(seq) FROM play_history)
   AND EXISTS (SELECT 1 FROM queue_resume q WHERE q.track_id = play_history.track_id);
-- need: how long a play has to be, the rule of rytm_core::listening::counts_as_play
CREATE TEMP TABLE span (seq INTEGER PRIMARY KEY, track_id, listen_ms, gap, prev_id, prev_ms, run, need);
INSERT INTO span
SELECT seq, track_id, listen_ms,
       CAST(ROUND((julianday(LEAD(played_at) OVER w) - julianday(played_at)) * 86400000.0) AS INTEGER),
       LAG(track_id)  OVER w,
       LAG(listen_ms) OVER w,
       seq - ROW_NUMBER() OVER (PARTITION BY track_id ORDER BY seq),
       CASE WHEN duration_ms BETWEEN 1 AND 59999 THEN duration_ms / 2.0 ELSE 30000 END
FROM (SELECT *, CASE WHEN json_valid(track_json) THEN json_extract(track_json, '$.duration_ms') END AS duration_ms
      FROM play_history)
WINDOW w AS (ORDER BY seq);
-- 1. a position longer than the time that passed, unless the row finishes a listen split by a restart
UPDATE span SET listen_ms = MAX(gap, 0)
 WHERE listen_ms > gap + 5000 AND NOT (prev_id IS track_id AND prev_ms = 0);
UPDATE play_history SET listen_ms = (SELECT listen_ms FROM span s WHERE s.seq = play_history.seq);
-- 2. recorded, but too short for a play
UPDATE play_history SET counted = 0
 WHERE seq IN (SELECT seq FROM span WHERE listen_ms > 0 AND listen_ms < need);
-- 3. empty rows: of each run of rows of one song the longest counts, if it lasted long enough and
--    the run holds no recorded play
UPDATE play_history SET counted = 0 WHERE seq IN (
  SELECT seq FROM (
    SELECT seq, listen_ms, gap, need,
           MAX(listen_ms >= need) OVER (PARTITION BY track_id, run) AS recorded,
           ROW_NUMBER() OVER (PARTITION BY track_id, run, listen_ms = 0 ORDER BY gap DESC, seq) AS place
    FROM span)
  WHERE listen_ms = 0 AND (recorded OR place > 1 OR COALESCE(gap, 0) < need));
DROP TABLE span;
