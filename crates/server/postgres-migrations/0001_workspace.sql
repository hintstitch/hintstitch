CREATE TABLE projects (
    id UUID PRIMARY KEY, name TEXT NOT NULL, origin TEXT NOT NULL
);

CREATE TABLE challenges (
    id TEXT PRIMARY KEY NOT NULL, project UUID REFERENCES projects(id), origin TEXT NOT NULL,
    email TEXT NOT NULL, verifier BYTEA NOT NULL, issued BIGINT NOT NULL,
    attempts BIGINT NOT NULL DEFAULT 0, consumed BIGINT NOT NULL DEFAULT 0
);
CREATE INDEX challenges_rate ON challenges(project, email, issued);

CREATE TABLE sessions (
    digest BYTEA PRIMARY KEY NOT NULL, project UUID REFERENCES projects(id), origin TEXT NOT NULL,
    email TEXT NOT NULL, expires BIGINT NOT NULL
);

CREATE TABLE reports (
    id TEXT PRIMARY KEY NOT NULL, project UUID NOT NULL REFERENCES projects(id), email TEXT NOT NULL,
    submission_key TEXT NOT NULL, comment TEXT NOT NULL, created BIGINT NOT NULL,
    link_digest BYTEA NOT NULL UNIQUE, link_expires BIGINT NOT NULL,
    UNIQUE(project, email, submission_key)
);

CREATE TABLE outbox (
    id BIGSERIAL PRIMARY KEY, envelope BYTEA NOT NULL, attempts BIGINT NOT NULL DEFAULT 0,
    due BIGINT NOT NULL, expires BIGINT NOT NULL
);
CREATE INDEX outbox_due ON outbox(due);

CREATE TABLE administrators(email TEXT PRIMARY KEY NOT NULL);
CREATE TABLE members(project UUID NOT NULL REFERENCES projects(id), email TEXT NOT NULL,
    accepted BIGINT NOT NULL DEFAULT 0, PRIMARY KEY(project,email));
ALTER TABLE reports ADD COLUMN status TEXT NOT NULL DEFAULT 'Open';
ALTER TABLE reports ADD COLUMN path TEXT NOT NULL DEFAULT '';
CREATE TABLE attachments(report TEXT PRIMARY KEY NOT NULL REFERENCES reports(id), png BYTEA NOT NULL);
CREATE TABLE messages(id BIGSERIAL PRIMARY KEY, report TEXT NOT NULL REFERENCES reports(id),
    author TEXT NOT NULL, kind TEXT NOT NULL, body TEXT NOT NULL, created BIGINT NOT NULL,
    draft TEXT NOT NULL, UNIQUE(report,kind,author,draft));
CREATE TABLE conversation_links(digest BYTEA PRIMARY KEY NOT NULL,report TEXT NOT NULL REFERENCES reports(id), expires BIGINT NOT NULL);
CREATE INDEX project_reports ON reports(project,created DESC);

ALTER TABLE reports ADD COLUMN context TEXT;

CREATE TABLE plugin_codes (
    digest BYTEA PRIMARY KEY, email TEXT NOT NULL, client TEXT NOT NULL,
    redirect TEXT NOT NULL, challenge TEXT NOT NULL, resource TEXT NOT NULL, expires BIGINT NOT NULL
);
CREATE TABLE plugin_tokens (
    digest BYTEA PRIMARY KEY, email TEXT NOT NULL, resource TEXT NOT NULL, expires BIGINT NOT NULL
);
CREATE INDEX plugin_codes_expiry ON plugin_codes(expires);
CREATE INDEX plugin_tokens_expiry ON plugin_tokens(expires);
CREATE INDEX report_messages ON messages(report, kind, id);
CREATE VIEW plugin_reports AS
    SELECT r.* FROM reports r WHERE EXISTS (
        SELECT 1 FROM messages m WHERE m.report=r.id AND m.kind='Handoff'
    );
