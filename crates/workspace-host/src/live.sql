CREATE TABLE IF NOT EXISTS live_projects (project_id TEXT PRIMARY KEY REFERENCES projects(id), enabled INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS runtimes (session_id TEXT PRIMARY KEY REFERENCES sessions(id), data TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS tickets (id TEXT PRIMARY KEY, coordinator_id TEXT NOT NULL REFERENCES sessions(id), data TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS provider_runs (id TEXT PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions(id), messages TEXT NOT NULL, started_at INTEGER NOT NULL, finished_at INTEGER, outcome TEXT, detail TEXT);
CREATE INDEX IF NOT EXISTS tickets_coordinator ON tickets(coordinator_id);
-- The snapshot reads open tickets and unarchived sessions, the archive the others.
CREATE INDEX IF NOT EXISTS tickets_state ON tickets(json_extract(data,'$.state'));
CREATE INDEX IF NOT EXISTS sessions_archived ON sessions(coalesce(json_extract(data,'$.archived'),0));
-- What a sweep of the marks reads: the open pull requests, and one that a hold waits for.
CREATE INDEX IF NOT EXISTS tickets_pull_request ON tickets(json_extract(data,'$.pull_request.state'));
CREATE INDEX IF NOT EXISTS tickets_pull_request_number ON tickets(json_extract(data,'$.pull_request.number'));
-- Each turn start counts the session's runs since its parent's last message.
CREATE INDEX IF NOT EXISTS provider_runs_session_started ON provider_runs(session_id, started_at);
-- The id clients know this host by.
CREATE TABLE IF NOT EXISTS host_identity (id INTEGER PRIMARY KEY CHECK (id = 1), host_id TEXT NOT NULL);
-- Tickets whose worktree removal waits for an agent's turn to end. Only rows here are swept.
CREATE TABLE IF NOT EXISTS pending_worktree_removals (ticket_id TEXT PRIMARY KEY REFERENCES tickets(id), marked_at INTEGER NOT NULL);
PRAGMA user_version = 2;

-- Scheduling reads only running verification cycles, independent of ticket history.
CREATE INDEX IF NOT EXISTS tickets_verification_outcome ON tickets(json_extract(data,'$.verification.outcome'));
