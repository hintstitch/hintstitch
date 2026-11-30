# Hintstitch Server

Hintstitch brings feedback from people using your web app into your coding session. A visitor can mark the part of the screen they mean and describe what they expected. Once they finalize the report, you can ask Codex or Claude Code to open it through the Hintstitch plugin and use the screenshot and conversation to guide a code change.

![A visitor marks “Hello, world.” and requests “Hello, Hintstitch.” The report appears in the team inbox. Codex reads the report and screenshot through Hintstitch, edits the heading, and the app displays the new greeting.](docs/assets/hintstitch-feedback.gif)

The animation follows one report from the widget to the team inbox. The Codex session excerpt shows the plugin calls and the resulting code change.

The Hintstitch SDK adds the feedback button to your app. Hintstitch Server is the self-hosted service that stores reports, gives your team an inbox for follow-up questions and lets the plugin read reports your team can access.

## Quickstart: from a React app to a fix

You'll need Docker Compose, a running React app you can edit, and either Codex or Claude Code. The example uses project ID `pilot` and an app running at `http://localhost:5173`.

### 1. Start the server

From the Hintstitch Server repository:

```sh
docker compose up -d --build
docker compose exec server start bootstrap-admin admin@example.org
```

Open the [dashboard](http://localhost:8080), sign in as `admin@example.org`, and get the code from [Mailpit](http://localhost:8025). In **Projects**, enter `pilot` as the project ID and your React app’s exact origin as **App origin**. Include the port and use the same hostname you open in your browser. Choose **Save project**.

### 2. Add the feedback button

From your React app:

```sh
npm install @hintstitch/react
```

**Release status:** Public npm currently serves the earlier 0.1.0 SDK with the `endpoint` API. The example below uses the current `serverUrl` API. Until that build is available from your registry, use the [local package instructions](docs/react.md#test-an-unpublished-sdk-build).

Add this component and render `<FeedbackButton />` on a page with a heading:

```tsx
"use client";

import { useFeedback } from "@hintstitch/react";

export function FeedbackButton() {
  const { open } = useFeedback({
    projectId: "pilot",
    serverUrl: "http://localhost:8080",
  });

  return <button type="button" data-hintstitch-ignore="" onClick={open}>Feedback</button>;
}
```

### 3. Send your first report

Open your React app and click **Feedback**. Enter a visitor address such as `visitor@example.org` and use its code from Mailpit. Choose **Select element**, click the heading, and enter *Change this heading to “Hello, Hintstitch.”* Choose **Done → Review feedback → Send to team**. Open **Inbox** in the dashboard to see the marked screenshot and your note.

### 4. Read the report where you write code

Choose one client. Use the same team account you used in the dashboard and approve read access when prompted.

**Codex:** Run these commands, complete the browser sign-in, then start Codex in your React app’s repository:

```sh
codex mcp add hintstitch --url http://localhost:8080/mcp --oauth-client-id hintstitch-codex --oauth-resource http://localhost:8080/mcp
codex mcp login hintstitch --scopes reports:read
codex
```

**Claude Code:** From the Hintstitch Server repository, generate the plugin:

```sh
python3 integrations/package-plugin.py http://localhost:8080 ~/.local/share/hintstitch/plugins
```

Then, from your React app’s repository, run `claude --plugin-dir ~/.local/share/hintstitch/plugins/claude-code`. Open `/mcp`, select Hintstitch and authenticate.

In either client, ask:

> Read the latest Hintstitch report for project pilot. Inspect its annotated screenshot, update the heading as requested, and verify the change.

Reopen the page to see **Hello, Hintstitch.**

For a deployed app, use your public HTTPS server URL. [Self-hosting](docs/deployment.md#self-hosting) · [Cloud Run](docs/cloud-run.md) · [Signed-in visitors](docs/visitor-identity.md) · [App context](docs/react.md#include-application-state)

| Component | Responsibility |
| --- | --- |
| [Core](crates/core/README.md) | Validated text submissions and replay semantics |
| [Rust service](crates/server/README.md) | Rust HTTP service, storage and email delivery |
| [Built-in web interface](apps/dashboard/README.md) | Project administration, team inbox and conversations |
| [HTTP contract](api/README.md) | Visitor API used by the Hintstitch SDK |

Start with the [feedback journey](docs/feedback.md) and the [architecture decision](docs/adr/0001-project-boundary.md). The [Hintstitch SDK](https://github.com/hintstitch/hintstitch-sdk) provides the browser widget and React adapter.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for proposals and [SECURITY.md](SECURITY.md) for private reports.

## License

Hintstitch Server is licensed under the [GNU Affero General Public License, version 3 only](LICENSE).
