CREATE TABLE reserved_build_keys (
    project UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    build_key TEXT NOT NULL,
    PRIMARY KEY (project, build_key)
);
INSERT INTO reserved_build_keys SELECT project,build_key FROM source_builds;
INSERT INTO reserved_build_keys SELECT DISTINCT project,build_key FROM reports
    WHERE build_key IS NOT NULL ON CONFLICT(project,build_key) DO NOTHING;
ALTER TABLE reports ADD COLUMN build_source_mode BOOLEAN NOT NULL DEFAULT FALSE;
UPDATE reports SET build_source_mode=TRUE WHERE build_key IS NOT NULL
    OR EXISTS (SELECT 1 FROM source_connections c WHERE c.project=reports.project);
