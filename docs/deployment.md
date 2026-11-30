# Run the complete feedback workflow

Use Docker with Compose v2.17+ (additional build contexts), and place the matching SDK checkout at `../hintstitch-sdk` next to this repository. The build uses both lockfiles and the SDK checkout directly. For release 0.1.0, check out tag `v0.1.0` in both repositories. Run the commands below from the Hintstitch Server repository.

## Local HTTPS demo

```sh
docker compose up -d --build
docker compose exec server start bootstrap-admin admin@example.org
docker compose cp web:/data/caddy/pki/authorities/local/root.crt /tmp/hintstitch-local-ca.crt
```

Import that public root certificate into the development browser's trust store. The CA private key stays in the Caddy volume. Browsers normally resolve `*.localhost` to loopback. If needed, map `app.localhost` and `team.localhost` to `127.0.0.1` in the local hosts file.

1. Open [Hintstitch Server](https://team.localhost:8443). Sign in with the bootstrap address and retrieve the code from [Mailpit](http://localhost:8025).
2. In **Projects**, save project ID `atlas` with origin `https://app.localhost:8443`. In **Members**, invite another email address. Open Hintstitch Server in a second browser profile to sign in as that member.
3. Open [the checkout](https://app.localhost:8443). Choose **Give feedback**, verify a visitor address, select an element or capture the viewport, annotate the preview and submit a comment.
4. After **Send feedback**, the widget opens an AI conversation. The assistant receives the submitted PNG, notes, page path and general comment. Answer any follow-up directly in the widget. Choose **Finish & send to team** to finalize the report, including any text in the reply field. The team sees a Finalized marker and can continue the human conversation. Both sides of the exchange appear in the team inbox and the private report.
5. Open the report in the team inbox. Update its status, then send a reply. Open the private link from the visitor's follow-up email in a separate browser profile and reply. The conversation refreshes in the team inbox.
6. Run `docker compose restart` and reopen the original private link. Reports, screenshots, conversations and active sessions persist in the SQLite volume. Mailpit is a development inbox and its contents are ephemeral.

The local Ollama service runs Gemma 3 4B. The first Compose start downloads roughly 3.4 GB of weights into the models volume. Allow at least 8 GB RAM for Docker. Check `docker compose logs model-init` and `docker compose exec ollama ollama list` for readiness. Cold starts and CPU inference can take longer than subsequent turns. On model failure, use **Retry AI response** in the confirmed report.

The server generates its master key once in the reports volume. The bootstrap command accepts repeated runs with the same address. Editing a project's origin affects future authorized requests and delivery links. Configure the proxy before changing an active project's origin.

## Self-hosting

Copy `deploy/production.example.toml` to `hintstitch.toml` and configure a real SMTP relay and sender address. Set `TEAM_DOMAIN` to the public hostname of Hintstitch Server and, for authenticated SMTP, provide `HINTSTITCH_SMTP_PASSWORD` in the server environment. Point DNS to this host and make ports 80 and 443 available to Caddy.

```sh
docker compose -f compose.production.yaml up -d --build
docker compose -f compose.production.yaml exec server start bootstrap-admin owner@example.com
```

Set `HINTSTITCH_OLLAMA_URL` to the base URL of your private Ollama service reachable from the server container, and pull `gemma3:4b` there. Override `HINTSTITCH_AI_MODEL` on the server to use another vision-capable model.

The production stack serves the Hintstitch Server web interface and API over HTTPS. Each customer app must expose the visitor endpoints under its own origin. For a customer-facing Caddy proxy running on the same host, add the following to its existing site block, ahead of any frontend fallback.

```caddyfile
handle /feedback/* {
    reverse_proxy 127.0.0.1:8080 {
        header_up -Authorization
        header_up -Proxy-Authorization
        header_up Cookie "hintstitch_session={http.request.cookie.hintstitch_session}; hintstitch_report={http.request.cookie.hintstitch_report}"
    }
}
```

Retain the browser's Host and Origin. Limit access to the upstream listener. Omit private report URLs, cookies, request bodies and email addresses from proxy logs. Configure projects and membership in the Hintstitch Server web interface. Removing membership immediately removes project access on subsequent requests. Provision one server process per database and back up SQLite and the master key together using SQLite's online backup mechanism or a stopped service.

## Capacity limits

Email verification is limited to 120 challenges per project per hour and 1,000 per installation per hour, alongside the per-recipient cooldown. Each project accepts 500 reports per rolling day, including up to 50 per visitor. Each project can store up to 10,000 reports and 1 GiB of screenshots. An idempotent retry can still retrieve its receipt after a limit is reached. The server admits two concurrent screenshot decodes per process and the inbox returns 50 reports per page.

## Verification

```sh
cargo test --workspace --locked
cd apps/dashboard
npm ci
npx playwright install chromium
npm run e2e
```

Run the browser test against a local stack bootstrapped with `admin@example.org`, or specify `HINTSTITCH_TEST_ADMIN`. The test uses project `atlas` and generated visitor/member addresses. It accepts the demo CA in its own browser contexts. The real SMTP relay and public DNS are deployment-specific.

The CI browser job checks out the SDK alongside the server. Set the repository variable `HINTSTITCH_SDK_REF` to the matching SDK revision when testing an unreleased pair. Private SDK repositories also require `HINTSTITCH_SDK_READ_TOKEN` with read access. Set `HINTSTITCH_RESTART_TEST=1` locally to include the Compose restart in the browser test.

Set `HINTSTITCH_LIVE_AI_TEST=1` to test an actual model response to the annotated screenshot and a visitor follow-up in the widget. Wait for the model download to finish before running the test.
