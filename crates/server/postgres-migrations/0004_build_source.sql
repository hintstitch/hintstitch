CREATE TABLE source_connections (
    project UUID PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    repository TEXT NOT NULL, origin TEXT NOT NULL, token_hash BYTEA NOT NULL
);
CREATE TABLE source_builds (
    id TEXT PRIMARY KEY, project UUID NOT NULL REFERENCES source_connections(project) ON DELETE CASCADE,
    build_key TEXT NOT NULL, commit_id TEXT NOT NULL, created BIGINT NOT NULL,
    UNIQUE(project, build_key)
);
CREATE TABLE source_blobs (
    project UUID NOT NULL REFERENCES source_connections(project) ON DELETE CASCADE,
    oid TEXT NOT NULL, body TEXT NOT NULL, PRIMARY KEY(project,oid)
);
CREATE TABLE source_files (
    build TEXT NOT NULL REFERENCES source_builds(id) ON DELETE CASCADE,
    path TEXT NOT NULL, kind TEXT NOT NULL, oid TEXT,
    PRIMARY KEY(build,path)
);
ALTER TABLE reports ADD COLUMN build_key TEXT;
ALTER TABLE reports ADD COLUMN source_build TEXT REFERENCES source_builds(id) ON DELETE SET NULL;
CREATE VIEW source_entries AS
SELECT f.build,f.path,f.kind,v.body FROM source_files f
JOIN source_builds b ON b.id=f.build
LEFT JOIN source_blobs v ON v.project=b.project AND v.oid=f.oid;
CREATE TABLE source_turns (
    report TEXT PRIMARY KEY REFERENCES reports(id) ON DELETE CASCADE,
    owner TEXT NOT NULL, expires BIGINT NOT NULL
);
