-- Non-secret per-account auth metadata (authorization server endpoints, loopback client id).
-- Tokens and keys stay in the OS keychain.
ALTER TABLE connected_account ADD COLUMN auth_meta_json TEXT;
