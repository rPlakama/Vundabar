-- Wall-clock Auto-Library-Scan schedule columns on scheduled_tasks.
-- Existing rows default to 'interval' mode for full backwards compatibility;
-- the built-in untouched 'library_scan' task defaults to wall-clock daily @ 03:00
-- (remaining disabled until the admin enables it).

ALTER TABLE scheduled_tasks ADD COLUMN schedule_mode TEXT NOT NULL DEFAULT 'interval'
    CHECK (schedule_mode IN ('interval', 'daily', 'weekly', 'biweekly'));
ALTER TABLE scheduled_tasks ADD COLUMN day_of_week INTEGER NOT NULL DEFAULT 7
    CHECK (day_of_week BETWEEN 1 AND 7);
ALTER TABLE scheduled_tasks ADD COLUMN hour INTEGER NOT NULL DEFAULT 3
    CHECK (hour BETWEEN 0 AND 23);
ALTER TABLE scheduled_tasks ADD COLUMN minute INTEGER NOT NULL DEFAULT 0
    CHECK (minute BETWEEN 0 AND 59);
ALTER TABLE scheduled_tasks ADD COLUMN anchor_date TEXT;
ALTER TABLE scheduled_tasks ADD COLUMN run_on_startup INTEGER NOT NULL DEFAULT 0
    CHECK (run_on_startup IN (0, 1));

UPDATE scheduled_tasks
SET schedule_mode = 'daily', day_of_week = 7, hour = 3, minute = 0
WHERE kind = 'library_scan' AND enabled = 0 AND last_run_at IS NULL;
