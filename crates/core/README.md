# Core

The core validates text submissions and decides whether a repeated submission can reuse its receipt. The caller supplies a verified visitor and project. The storage interface requires the report and its delivery intent to commit atomically. HTTP types, SQL and SMTP belong to the server crate.
