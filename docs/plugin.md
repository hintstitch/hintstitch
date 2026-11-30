# Read Hintstitch reports in ChatGPT, Codex and Claude Code

The MCP endpoint is the HTTPS origin of Hintstitch Server followed by `/mcp`. Use the HTTPS team origin configured on the server. The local Compose example uses `https://team.localhost:8443`. Rebuild both the server and web images after upgrading an existing installation.

A team member signs in with their usual email code and approves read access. The plugin can list finalized reports, read their comments and conversation, and retrieve the attached annotated PNG. Finishing the widget handoff makes a report eligible. Permissions follow current team memberships on every read. Administrators see all projects. The access token lasts one hour. Reconnect when it expires.

## ChatGPT

1. Set `HINTSTITCH_CHATGPT_CLIENT_SECRET` to a random secret in the deployment environment (for example, generate one with `openssl rand -hex 32`). Recreate the server with that environment. Keep this value with the operator.
2. Use a team HTTPS URL reachable from ChatGPT. On the ChatGPT Plugins page add a custom MCP server, enter the Hintstitch Server URL ending in `/mcp`, and choose OAuth with client ID `hintstitch-chatgpt` and the same client secret. The scope is `reports:read`. If ChatGPT displays a per-connector redirect under `https://chatgpt.com/connector/oauth/`, set `HINTSTITCH_CHATGPT_REDIRECT_URI` to that exact URL and recreate the server. The stable ChatGPT callback works out of the box.
3. Create the plugin, connect with your team account and approve access. Ask “List my finalized Hintstitch reports and show the screenshot for the newest one.”

See [Connect a private MCP server to ChatGPT](https://developers.openai.com/plugins/deploy/connect-chatgpt).

## Codex

For the local demo, trust the Caddy CA as described in [deployment](deployment.md). The following commands connect the CLI directly. Replace the origin with the deployed team origin for a shared installation.

```sh
codex mcp add hintstitch --url https://team.localhost:8443/mcp --oauth-client-id hintstitch-codex --oauth-resource https://team.localhost:8443/mcp
codex mcp login hintstitch --scopes reports:read
```

Complete the browser approval, then open a Codex chat and ask for a report. Codex uses a loopback callback with PKCE. Clients that use dynamic registration can register their loopback callback at the discovered registration endpoint. If the CLI needs a CA file for the local demo, run it with `SSL_CERT_FILE=/tmp/hintstitch-local-ca.crt` after exporting the public certificate as described in the deployment guide.

## Claude Code

From the repository root, generate the plugin for your team origin into a directory you can keep. Start Claude Code with the generated plugin directory:

```sh
python3 integrations/package-plugin.py https://team.localhost:8443 ~/.local/share/hintstitch/plugins
claude --plugin-dir ~/.local/share/hintstitch/plugins/claude-code
```

For the local demo, trust the Caddy CA in the browser and set `NODE_EXTRA_CA_CERTS=/tmp/hintstitch-local-ca.crt` when starting Claude Code if the CLI needs the exported CA. In Claude Code open `/mcp`, select Hintstitch Server and authenticate with your team email. Approve read access, then ask for the latest finalized report and its screenshot.

For a persistent installation use `claude plugin marketplace add ~/.local/share/hintstitch/plugins` followed by `claude plugin install hintstitch@hintstitch-team`. The generated `hintstitch-claude-code.zip` contains the standalone plugin directory contents. [Claude Code MCP authentication](https://code.claude.com/docs/en/mcp)

## Plugin packages

Generate portable plugin manifests and ZIPs for the actual domain. The packages contain the MCP connection settings. The ChatGPT client secret is supplied separately at connection time.

```sh
python3 integrations/package-plugin.py https://team.localhost:8443 /tmp/hintstitch-plugins
codex plugin marketplace add /tmp/hintstitch-plugins
codex plugin add hintstitch@hintstitch-team
```

The output also includes `hintstitch-chatgpt.zip` for package-based distribution. Use one Codex installation method per workspace. See [OpenAI plugin packaging](https://developers.openai.com/plugins/build/plugins).

## Tools

| Tool | Input | Result |
| --- | --- | --- |
| `list_reports` | Optional `offset` and `limit` (1–100) | Accessible finalized reports in reverse creation order and the next offset |
| `get_report` | `report_id` from the list | General comment, project, status, path, annotation context, screenshot availability and chronological conversation |
| `get_screenshot` | `report_id` | Inline PNG image content when attached |
