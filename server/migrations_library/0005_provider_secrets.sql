-- Vundabar Library DB — Encrypted metadata provider API keys (AES-256-GCM + AAD).
CREATE TABLE IF NOT EXISTS provider_secrets (
    provider_id TEXT PRIMARY KEY,
    ciphertext BLOB NOT NULL,
    nonce BLOB NOT NULL,
    updated_at INTEGER NOT NULL
);
