CREATE UNIQUE INDEX message_report_id ON messages(report,id);
CREATE TABLE feedback_files (
    id TEXT PRIMARY KEY, report TEXT NOT NULL REFERENCES reports(id) ON DELETE CASCADE,
    message BIGINT, position BIGINT NOT NULL, name TEXT NOT NULL, mime TEXT NOT NULL,
    size BIGINT NOT NULL, digest BYTEA NOT NULL, content BYTEA NOT NULL,
    FOREIGN KEY(report,message) REFERENCES messages(report,id) ON DELETE CASCADE
);
CREATE INDEX feedback_files_owner ON feedback_files(report,message,position);
