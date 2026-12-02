# 0002 — Approve repository snapshots per project

The feedback assistant answers verified visitors. Repositories can contain private code, and projects that share a repository can have different audiences.

The team administration API fetches selected text files from the hosted GitHub and GitLab APIs and presents the exact text to an administrator. The server persists a snapshot after the administrator approves it for visitor-facing use. The visitor assistant loads only the approved snapshots for the report's project.

An approved snapshot can remain available while the repository provider is offline or the read token has expired. Changes in a repository require a fresh preview and approval before they reach the visitor workflow. Administrators can remove the snapshot in project settings.
