CREATE TABLE projects(id TEXT PRIMARY KEY NOT NULL, origin TEXT NOT NULL);
CREATE TABLE administrators(email TEXT PRIMARY KEY NOT NULL);
CREATE TABLE members(project TEXT NOT NULL REFERENCES projects(id), email TEXT NOT NULL,
    accepted INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(project,email));
ALTER TABLE reports ADD COLUMN status TEXT NOT NULL DEFAULT 'Open';
ALTER TABLE reports ADD COLUMN path TEXT NOT NULL DEFAULT '';
CREATE TABLE attachments(report TEXT PRIMARY KEY NOT NULL REFERENCES reports(id), png BLOB NOT NULL);
CREATE TABLE messages(id INTEGER PRIMARY KEY, report TEXT NOT NULL REFERENCES reports(id),
    author TEXT NOT NULL, kind TEXT NOT NULL, body TEXT NOT NULL, created INTEGER NOT NULL,
    draft TEXT NOT NULL, UNIQUE(report,kind,author,draft));
CREATE TABLE conversation_links(digest BLOB PRIMARY KEY NOT NULL,report TEXT NOT NULL REFERENCES reports(id), expires INTEGER NOT NULL);
CREATE INDEX project_reports ON reports(project,created DESC);
