-- Vundabar Desktop Linux parity schema (WAL mode).
-- Persists desktop preferences (theme, locale, novel/manga/mpv settings,
-- purgeable cache limit, last route and window state).

CREATE TABLE IF NOT EXISTS desktop_prefs (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    theme_mode TEXT NOT NULL DEFAULT 'dark',
    locale TEXT NOT NULL DEFAULT 'en',
    novel_prefs_json TEXT NOT NULL DEFAULT '{}',
    manga_prefs_json TEXT NOT NULL DEFAULT '{}',
    mpv_prefs_json TEXT NOT NULL DEFAULT '{}',
    cache_limit_bytes INTEGER NOT NULL DEFAULT 536870912,
    last_route_json TEXT,
    window_state_json TEXT,
    updated_at INTEGER NOT NULL
);
