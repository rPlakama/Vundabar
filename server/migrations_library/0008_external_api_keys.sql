-- Vundabar library.db — opt-in flag separating LAN API keys from keys
-- permitted to cross the isolated external bridge (vundabar-external).
-- Existing keys default to 0 (LAN-only).

ALTER TABLE api_keys ADD COLUMN allow_external INTEGER NOT NULL DEFAULT 0;
