-- Operational tuning for high-churn tables and hot-path indexes.
-- recommendation_cache is fully rebuildable, so it is UNLOGGED (a crash
-- loses only cached responses, which are regenerated on demand).

ALTER TABLE recommendation_cache SET UNLOGGED;
ALTER TABLE recommendation_cache SET (fillfactor = 70);

CREATE INDEX delivery_due_idx ON delivery_queue (next_attempt, created_at);
CREATE INDEX web_sessions_expiry_idx ON web_sessions (expiry);
CREATE INDEX imports_user_created_idx ON imports (user_id, created_at DESC);
CREATE INDEX audit_log_created_idx ON audit_log (created_at DESC);
CREATE INDEX oauth_codes_expires_idx ON oauth_codes (expires_at);
