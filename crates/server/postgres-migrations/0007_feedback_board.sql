ALTER TABLE reports ADD COLUMN status_updated BIGINT;
ALTER TABLE reports ADD COLUMN board_title TEXT;
ALTER TABLE reports ADD COLUMN board_summary TEXT;
ALTER TABLE reports ADD COLUMN published BIGINT;
CREATE INDEX reports_visitor ON reports(project,email,created);
CREATE INDEX reports_board ON reports(project,published) WHERE published IS NOT NULL;
