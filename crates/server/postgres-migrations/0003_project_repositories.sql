CREATE TABLE project_repositories (
    project UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    url TEXT NOT NULL,
    reference TEXT,
    files TEXT NOT NULL,
    text_bytes BIGINT NOT NULL CHECK (text_bytes BETWEEN 0 AND 24576),
    revision BIGINT NOT NULL CHECK (revision > 0),
    updated_at BIGINT NOT NULL,
    PRIMARY KEY (project, id),
    UNIQUE (project, url)
);

CREATE TABLE removed_project_repositories (
    project UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    expires_at BIGINT NOT NULL,
    PRIMARY KEY (project, id)
);
