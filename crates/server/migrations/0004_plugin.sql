CREATE TABLE plugin_codes (
    digest BLOB PRIMARY KEY, email TEXT NOT NULL, client TEXT NOT NULL,
    redirect TEXT NOT NULL, challenge TEXT NOT NULL, resource TEXT NOT NULL, expires INTEGER NOT NULL
);
CREATE TABLE plugin_tokens (
    digest BLOB PRIMARY KEY, email TEXT NOT NULL, resource TEXT NOT NULL, expires INTEGER NOT NULL
);
CREATE INDEX plugin_codes_expiry ON plugin_codes(expires);
CREATE INDEX plugin_tokens_expiry ON plugin_tokens(expires);
CREATE INDEX report_messages ON messages(report, kind, id);
CREATE VIEW plugin_reports AS
    SELECT r.* FROM reports r WHERE EXISTS (
        SELECT 1 FROM messages m WHERE m.report=r.id AND m.kind='Handoff'
    );
