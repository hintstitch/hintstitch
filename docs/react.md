# Add feedback to your React app

You need the URL of your Hintstitch Server and the HTTPS origin of the application where visitors leave feedback. Deploy Hintstitch Server with the [Cloud Run quickstart](cloud-run.md) or [Docker Compose](deployment.md).

## Install the Hintstitch SDK

From your React application's directory, install the React adapter. It pulls in the browser widget automatically.

```sh
npm install @hintstitch/react@0.1.0
```

Alternatively, install the two GitHub release archives and commit them alongside your lockfile:

```sh
mkdir -p vendor/hintstitch
curl -fL https://github.com/hintstitch/hintstitch-sdk/releases/download/v0.1.0/hintstitch-browser-0.1.0.tgz -o vendor/hintstitch/hintstitch-browser-0.1.0.tgz
curl -fL https://github.com/hintstitch/hintstitch-sdk/releases/download/v0.1.0/hintstitch-react-0.1.0.tgz -o vendor/hintstitch/hintstitch-react-0.1.0.tgz
npm install ./vendor/hintstitch/hintstitch-browser-0.1.0.tgz ./vendor/hintstitch/hintstitch-react-0.1.0.tgz
```

```tsx
import { useFeedback } from "@hintstitch/react";

export function FeedbackButton() {
  const { open } = useFeedback({ projectId: "pilot" });
  return (
    <button type="button" data-hintstitch-ignore="" onClick={open}>
      Give feedback
    </button>
  );
}
```

Render this component in your app shell. In Next.js App Router, add `"use client"` as the first line. The hook handles mounting and cleanup. Mark sensitive page regions with `data-hintstitch-private` to mask them in screenshots.

## Route visitor requests

Register `pilot` in the Hintstitch Server web interface with the exact HTTPS origin of your application, including a nonstandard port if present. The Cloud Run deployment helper can create the project on first startup. The browser uses `/feedback/v1` on this origin. Route all of `/feedback/*`, including the private email links, through your app's server. Configure the proxy ahead of any frontend fallback.

For a Cloud Run upstream, use its own Host for TLS and routing. Configure `HINTSTITCH_PROXY_KEY` on your proxy with the same secret used on the service. Keep it server-side. This Caddy example sits inside the customer app's site block:

```caddyfile
handle /feedback/* {
    reverse_proxy https://{$HINTSTITCH_UPSTREAM_HOST} {
        header_up -Authorization
        header_up -Proxy-Authorization
        header_up Cookie "hintstitch_session={http.request.cookie.hintstitch_session}; hintstitch_report={http.request.cookie.hintstitch_report}"
        header_up Host {$HINTSTITCH_UPSTREAM_HOST}
        header_up X-Hintstitch-Host {http.request.host}
        header_up X-Hintstitch-Key {$HINTSTITCH_PROXY_KEY}
    }
}
```

Set `HINTSTITCH_UPSTREAM_HOST` to the Cloud Run hostname without a scheme. Forward the browser’s Origin and only the two Hintstitch cookies shown above. Preserve response Set-Cookie headers, multipart bodies and streaming responses. Overwrite both Hintstitch headers at the proxy. For Compose with the original Host preserved, use the [local proxy example](deployment.md).

## Try it

1. Open **Give feedback**, verify the email code, mark an element and add a note.
2. Choose **Send & chat with AI**, review the masked screenshot and send. A configured Ollama vision endpoint enables follow-up questions. Choose **Finish & send to team** to finalize.
3. Open the report in the Hintstitch Server inbox and check the details, screenshot and conversation. Reply to the report and check the visitor's email link.

If a request returns 403, compare the configured project origin with the browser's actual origin and the proxy's original-host header. A 404 on `/feedback/v1` usually means the frontend is serving the route or the project ID is unknown.
