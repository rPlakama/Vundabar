-- Vundabar Library DB — AO3 session state machine (1:1 Luthesca scheme).
-- Extends `ao3_sessions` with 5-state lifecycle tracking, pseuds list,
-- last verification timestamp and handoff source.

ALTER TABLE ao3_sessions ADD COLUMN state TEXT NOT NULL DEFAULT 'imported'
    CHECK (state IN ('imported', 'active', 'logged_out', 'session_incomplete', 'blocked'));
ALTER TABLE ao3_sessions ADD COLUMN pseuds_json TEXT NOT NULL DEFAULT '[]';
ALTER TABLE ao3_sessions ADD COLUMN verified_at INTEGER;
ALTER TABLE ao3_sessions ADD COLUMN source TEXT NOT NULL DEFAULT 'cookies';
