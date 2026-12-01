# Add feedback to your React app

You need the URL of your Hintstitch Server and the origin of the application where visitors leave feedback. Deploy Hintstitch Server with the [Cloud Run quickstart](cloud-run.md) or [Docker Compose](deployment.md).

## Install the Hintstitch SDK

In your React app:

```sh
npm install @hintstitch/react
```

The adapter installs the browser widget as a dependency. This example uses SDK 0.2.0 with Server 0.2.0. If your registry still serves SDK 0.1.0, use the [SDK release archives](https://github.com/hintstitch/hintstitch-sdk/releases/tag/v0.2.0) or [build them locally](#test-an-unpublished-sdk-build).

```tsx
import { useFeedback } from "@hintstitch/react";

export function FeedbackButton() {
  const { open } = useFeedback({ projectId: "pilot", serverUrl: "https://reports.example.net" });
  return (
    <button type="button" data-hintstitch-ignore="" onClick={open}>
      Give feedback
    </button>
  );
}
```

Render this component in your app shell. In Next.js App Router, add `"use client"` as the first line. The hook handles mounting and cleanup. Mark sensitive page regions with `data-hintstitch-private` to mask them in screenshots.

## Connect your app

Set `serverUrl` to the public HTTPS origin of your Hintstitch installation. In the Hintstitch dashboard register the project's exact app origin, including its port. The SDK calls the server directly. For local development, the app and server may also use HTTP on `127.0.0.1`, `localhost`, or `[::1]`. Register the exact app origin and set `serverUrl` to the running server’s origin, including its port. If your app restricts outgoing requests with Content Security Policy, include the server origin in `connect-src`.

For signed-in visitors, [connect your app’s existing login](visitor-identity.md) to open the toolbar directly.

After email verification the SDK stores a project-scoped visitor token in the app tab's session storage. Reloading that tab reuses the session for up to eight hours. Private links in emails open on the Hintstitch host.

## Try it

1. Open **Give feedback**, verify the email code, mark an element and add a note.
2. Choose **Review feedback**, review the masked screenshot and select **Send to team**. If the server has an AI endpoint configured, choose **Send & chat with AI** to review and send, then **Finish & send to team** after any follow-up questions.
3. Open the report in the Hintstitch Server inbox and check the details, screenshot and conversation. Reply to the report and check the visitor's email link.

If the browser reports a CORS error, check the server URL, project ID and registered app origin.

## Include application state

Pass a synchronous `context` callback to `useFeedback` or `createFeedback`. It runs when the visitor opens the report preview, so it can capture selections that the URL does not contain.

```tsx
const { open } = useFeedback({
  projectId: "pilot",
  serverUrl: "https://reports.example.net",
  context: () => ({ period: selectedPeriod, role: currentRole, version: appVersion }),
});
```

Return a JSON object with the fields you intend to share, or `undefined` to omit it. Visitors can expand **App context** in the preview. The team inbox displays the same snapshot, and the Hintstitch plugin returns it in `get_report` at `context.app`. A submission retry reuses the snapshot. The complete capture metadata, including annotations, must fit within 512 KiB. Treat these values as visitor-supplied descriptions. Keep credentials and sensitive application state out of the callback.

## Test an unpublished SDK build

During initial development, build the browser widget and React adapter from the SDK checkout that matches the server. From the SDK repository root:

```sh
npm ci
npm run build
npm pack -w @hintstitch/browser -w @hintstitch/react
```

Install both resulting archives in the application (adjust the path to the SDK checkout):

```sh
npm install ../hintstitch-sdk/hintstitch-browser-0.2.0.tgz ../hintstitch-sdk/hintstitch-react-0.2.0.tgz
```
