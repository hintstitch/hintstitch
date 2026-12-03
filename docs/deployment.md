# Run Hintstitch Server

## Local development

From the server repository, start Hintstitch and its local Mailpit inbox:

```sh
docker compose up -d --build
docker compose exec server start bootstrap-admin admin@example.org
```

Open [Hintstitch Server](http://localhost:8080) and sign in with the bootstrap address. Retrieve the code from [Mailpit](http://localhost:8025). The server serves the dashboard, API, private report links and MCP endpoint on port 8080. Both published ports bind to loopback. The SQLite database and server master key persist in the reports volume. The UUID schema requires a fresh database.

In **Projects**, register the exact origin of your own app and copy its UUID. Configure the SDK with that UUID and `serverUrl: "http://localhost:8080"`. In **Members**, invite any teammates who should receive access. [React integration](react.md)

### Try the optional demo

Place the SDK checkout at `../hintstitch-sdk` and run `npm ci` there. From the server checkout, start the demo with the published SDK 0.2.0 packages:

```sh
cd apps/dashboard
npm ci
npm exec -- vite --config e2e/board.vite.mjs --host 127.0.0.1 --port 4173 --strictPort
```

Create a project named **Atlas** with origin `http://127.0.0.1:4173` and copy its UUID. Open the demo at `http://127.0.0.1:4173/?projectId=YOUR_PROJECT_UUID`. Choose **Feedback**, verify your email and select the greeting. Ask to change “Hello, world.” to “Hello, Hintstitch.” Submit the report and open it in the team inbox. To continue in your editor, [connect the plugin](plugin.md) and ask Codex or Claude Code to read the report and update the greeting in the SDK checkout.

## Optional AI follow-ups

Set `HINTSTITCH_AI_URL` on the server to the full endpoint for a vision-capable model. Set `HINTSTITCH_AI_KEY` when the endpoint requires a key. The SDK uses the server's settings automatically. With an empty URL, submitting the preview immediately makes the report available to the team and plugins.

| Service | Example URL | Authentication |
| --- | --- | --- |
| OpenAI | `https://api.openai.com/v1/chat/completions?model=MODEL_ID` | API key |
| Anthropic | `https://api.anthropic.com/v1/messages?model=MODEL_ID` | API key |
| LiteLLM or compatible gateway | `https://llm.example.org/v1/chat/completions?model=feedback` | Gateway key if required |
| Vertex AI Gemini | `https://LOCATION-aiplatform.googleapis.com/v1/projects/PROJECT/locations/LOCATION/publishers/google/models/MODEL_ID:generateContent` | Cloud Run service account or a Google API key supported by the endpoint |

Replace placeholders with the deployed model and location. For the global Vertex location use `aiplatform.googleapis.com`. Hintstitch moves the URL's `model` parameter into the request body for OpenAI-compatible and Anthropic endpoints. Vertex takes the model from the path. Use HTTPS for remote services. Restart the server after changing its settings.

When upgrading from the bundled Ollama demo, replace `HINTSTITCH_OLLAMA_URL` and `HINTSTITCH_AI_MODEL` with the new settings or leave AI disabled. In a dedicated Hintstitch Compose project, run `docker compose up -d --build --remove-orphans` to remove the retired containers. This keeps the existing volumes.

## Self-hosting

Copy `deploy/production.example.toml` to `hintstitch.toml` and configure a real SMTP relay and sender address. Set `TEAM_DOMAIN` to the public hostname of Hintstitch Server and, for authenticated SMTP, provide `HINTSTITCH_SMTP_PASSWORD` in the server environment. Configure your existing HTTPS proxy or ingress to forward all paths to port 8080 and preserve the public Host header. The example publishes the server on host loopback for a host-based proxy.

```sh
docker compose -f compose.production.yaml up -d --build
docker compose -f compose.production.yaml exec server start bootstrap-admin owner@example.com
```

Use `https://TEAM_DOMAIN` as the SDK's `serverUrl` and register the application's origin in the project. The app contacts Hintstitch directly. Private report links open on the same public Hintstitch host. See [the React integration](react.md).

Configure projects and membership in the Hintstitch Server web interface. Removing membership immediately removes project access on subsequent requests. Provision one server process per database and back up SQLite and the master key together using SQLite's online backup mechanism or a stopped service.

### Optional HTTPS with Caddy

Point the public DNS record for `TEAM_DOMAIN` to the host and allow inbound TCP on ports 80 and 443. Start the production stack with the Caddy override:

```sh
export TEAM_DOMAIN=reports.example.org
docker compose -f compose.production.yaml -f compose.caddy.yaml up -d --build
```

Caddy obtains and renews the certificate, stores it in the `tls` volume and forwards every request to `server:8080`. The Rust server serves the dashboard and handles API and OAuth requests. Cloud Run provides HTTPS at its own ingress.

## Capacity limits

Email verification is limited to 120 challenges per project per hour and 1,000 per installation per hour, alongside the per-recipient cooldown. Each project accepts 500 reports per rolling day, including up to 50 per visitor. Each project can store up to 10,000 reports and 1 GiB of combined screenshot and attachment data. An idempotent retry can still retrieve its receipt after a limit is reached. The server admits two concurrent screenshot decodes per process and the inbox returns 50 reports per page.

## Verification

```sh
cargo test --workspace --locked
cd apps/dashboard
npm ci
npx playwright install chromium
npm run e2e
```

For browser tests, place the matching SDK checkout at `../hintstitch-sdk` beside the server repository and run `npm ci` in it. Playwright starts the demo on port 4173. Run the tests against a local stack bootstrapped with `admin@example.org`, or specify `HINTSTITCH_TEST_ADMIN`. The test creates a project, uses its assigned UUID and generates visitor and member addresses. The real SMTP relay and public DNS are deployment-specific.

The CI browser job checks out the matching SDK revision alongside the server by default. Set the repository variable `HINTSTITCH_SDK_REF` to the matching SDK revision when testing an unreleased pair. Private SDK repositories also require `HINTSTITCH_SDK_READ_TOKEN` with read access. Set `HINTSTITCH_RESTART_TEST=1` locally to include the Compose restart in the browser test.

Set `HINTSTITCH_LIVE_AI_TEST=1` to test an actual model response to the annotated screenshot and a visitor follow-up in the widget. Configure the inference endpoint before running this live test.

## Feedback file rollout

Deploy the migrated server and dashboard before releasing the SDK. Permit 25 MiB request bodies on feedback submission and human reply routes. The database backup includes file bytes. Test restores by downloading a known file and comparing its checksum. A rollback build must recognize the additive migration because SQLx checks migration history at startup. Keep the migration and file rows when reverting application behavior. Files become visible again when a file-capable server is restored.
