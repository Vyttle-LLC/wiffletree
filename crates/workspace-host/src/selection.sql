-- The machine's model configuration: one row holding a `ModelSelection`.
CREATE TABLE IF NOT EXISTS model_selection (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL);
-- The ID each Codex family last resolved to, which a start uses when the CLI's list is unread.
CREATE TABLE IF NOT EXISTS codex_latest (family TEXT PRIMARY KEY, model TEXT NOT NULL);
