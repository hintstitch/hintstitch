# 0001 — Keep project workflows in a Rust library

**Status:** Accepted

A single installation can serve several projects using one database. Each report belongs to a project. The Rust core owns the feedback lifecycle and expresses its storage needs through interfaces. The server supplies database and delivery adapters and checks project access before calling the core. The built-in web interface uses the same Hintstitch Server installation.

This keeps business rules testable without HTTP, email or a database. Integration tests will need to verify that project A cannot read or mutate project B's records.
