-- play_history v6 -> v7. Up to v6 a row was written when a song started, so skipped songs and
-- failed starts became rows too, and listen_ms held the position at the end, not the time heard.
-- Nothing is deleted: rows that were no real listens get counted = 0.
CREATE TABLE play_history_v6 AS SELECT * FROM play_history;
ALTER TABLE play_history ADD COLUMN counted INTEGER NOT NULL DEFAULT 1;
-- 0. the newest row was still playing: its last saved position is in queue_resume
UPDATE play_history SET listen_ms = (SELECT position_ms FROM queue_resume q WHERE q.track_id = play_history.track_id)
 WHERE listen_ms = 0 AND seq = (SELECT MAX(seq) FROM play_history)
   AND EXISTS (SELECT 1 FROM queue_resume q WHERE q.track_id = play_history.track_id);
CREATE TEMP TABLE span AS
SELECT seq, track_id, listen_ms,
       (julianday(LEAD(played_at) OVER w) - julianday(played_at)) * 86400000.0 AS gap,
       LAG(track_id)  OVER w AS prev_id,
       LAG(listen_ms) OVER w AS prev_ms,
       seq - ROW_NUMBER() OVER (PARTITION BY track_id ORDER BY seq) AS run
FROM play_history WINDOW w AS (ORDER BY seq);
-- one entry per run of consecutive rows of the same track: does it hold a recorded listen, and its longest empty row
CREATE TEMP TABLE runs AS
SELECT track_id, run, MAX(listen_ms) AS best_ms,
       MAX(CASE WHEN listen_ms = 0 THEN COALESCE(gap, 0) END) AS best_gap
FROM span GROUP BY track_id, run;
-- 1. empty rows: keep one per run, only if nothing was recorded in that run and it lasted 10 s or more
UPDATE play_history SET counted = 0 WHERE seq IN (
  SELECT s.seq FROM span s JOIN runs r USING (track_id, run)
  WHERE s.listen_ms = 0 AND (r.best_ms >= 10000 OR COALESCE(s.gap, 0) < 10000 OR s.gap < r.best_gap));
-- 2. a position longer than the time that passed, unless the row finishes a listen split by a restart
UPDATE play_history SET listen_ms = (SELECT CAST(MAX(gap, 0) AS INTEGER) FROM span s WHERE s.seq = play_history.seq)
 WHERE seq IN (SELECT seq FROM span WHERE listen_ms > gap + 5000 AND NOT (prev_id = track_id AND prev_ms = 0));
-- 3. recorded, but under the 10 s that made a play
UPDATE play_history SET counted = 0 WHERE listen_ms BETWEEN 1 AND 9999;
DROP TABLE span; DROP TABLE runs;
