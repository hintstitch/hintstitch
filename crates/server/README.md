# Running Hintstitch Server

Use a stable Rust toolchain with Edition 2024 support. Run one server process per database on a persistent local filesystem. The process applies embedded SQLite migrations on startup and serves all configured projects. Back up the database using SQLite's online backup mechanism and retain the master key separately.

## Local setup

From the repository root, copy the example configuration and generate a key. Keep the same key across restarts so pending deliveries and verification codes remain usable.

```sh
cp hintstitch.example.toml hintstitch.toml
export HINTSTITCH_MASTER_KEY="$(openssl rand -base64 32)"
docker run -d --rm --name hintstitch-mailpit -p 127.0.0.1:1025:1025 -p 127.0.0.1:8025:8025 axllent/mailpit
```

In the same shell, build the dashboard and start the service from the repository root:

```sh
(cd apps/dashboard && npm ci && npm run build)
cargo run --locked -p hintstitch-server -- hintstitch.toml
```

Open [Hintstitch Server](http://localhost:8080). By default the binary reads the dashboard from `apps/dashboard/dist`. Set `HINTSTITCH_DASHBOARD_DIR` for a different build location. For public hosting set `HINTSTITCH_TEAM_ORIGIN` to the external HTTPS origin. [Docker and optional Caddy setup](../../docs/deployment.md)

For a production SMTP relay, set the host and submission port, omit `local_plaintext`, and set `username` plus the `HINTSTITCH_SMTP_PASSWORD` environment variable when authentication is required. The adapter requires STARTTLS in this mode. Use a sender address authorized by the relay. The plaintext option is limited to local unauthenticated testing.

## Submit and read a report

Run these commands with curl and jq against the public Hintstitch origin. Open Mailpit at <http://localhost:8025> to read the two messages. The project ID and browser origin must match the configuration.

```sh
origin=http://127.0.0.1:4173
api="http://localhost:8080/feedback/v1/projects/demo"
id="$(curl -fsS -H "Origin: $origin" --json '{"email":"visitor@example.org"}' "$api/challenges" | jq -r .challengeId)"
printf 'Code from Mailpit: '
read -r code
token="$(curl -fsS -H "Origin: $origin" --json "$(jq -n --arg id "$id" --arg code "$code" '{challengeId:$id,code:$code}')" "$api/sessions" | jq -er .accessToken)"
curl -fsS -H "Authorization: Bearer $token" -H "Origin: $origin" "$api/sessions"
curl -fsS -H "Authorization: Bearer $token" -H "Origin: $origin" -H 'Idempotency-Key: walkthrough-1' --json '{"comment":"The save button is hard to find."}' "$api/feedback"
unset token
```

Open the private link from the second email in a fresh browser window. It displays the submitted comment and its UTC receipt date. Repeating the submission with the same visitor, key and comment returns the original feedback ID.

## Delivery and recovery

Verification codes expire after ten minutes. Visitor sessions expire after eight hours. Team sessions and private report links expire after thirty days. SQLite serializes competing submissions, stores encrypted mail payloads alongside their originating records and retains pending mail across restarts. The worker retries failed deliveries with exponential backoff capped at one hour until expiry. An interrupted SMTP acknowledgement can cause a duplicate email containing the same code or link. Report text and visitor addresses are stored in the database. Restrict filesystem access to the service account.
