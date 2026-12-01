CREATE TABLE projects (
    id BLOB NOT NULL PRIMARY KEY CHECK(typeof(id) = 'blob' AND length(id) = 16),
    name TEXT NOT NULL, origin TEXT NOT NULL
);

CREATE TABLE challenges (
    id TEXT PRIMARY KEY NOT NULL, project BLOB REFERENCES projects(id), origin TEXT NOT NULL,
    email TEXT NOT NULL, verifier BLOB NOT NULL, issued INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0, consumed INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX challenges_rate ON challenges(project, email, issued);

CREATE TABLE sessions (
    digest BLOB PRIMARY KEY NOT NULL, project BLOB REFERENCES projects(id), origin TEXT NOT NULL,
    email TEXT NOT NULL, expires INTEGER NOT NULL
);

CREATE TABLE reports (
    id TEXT PRIMARY KEY NOT NULL, project BLOB NOT NULL REFERENCES projects(id), email TEXT NOT NULL,
    submission_key TEXT NOT NULL, comment TEXT NOT NULL, created INTEGER NOT NULL,
    link_digest BLOB NOT NULL UNIQUE, link_expires INTEGER NOT NULL,
    UNIQUE(project, email, submission_key)
);

CREATE TABLE outbox (
    id INTEGER PRIMARY KEY, envelope BLOB NOT NULL, attempts INTEGER NOT NULL DEFAULT 0,
    due INTEGER NOT NULL, expires INTEGER NOT NULL
);
CREATE INDEX outbox_due ON outbox(due);
