# Browser API

[openapi.yaml](openapi.yaml) defines the implemented v0.1 browser API. It describes the first vertical slice: requesting an email code, obtaining a visitor session and submitting a text report. The server derives the verified email address from the session. Report links are delivered by email. Draft clarification and capture transport still need separate designs.

The client keeps one submission key per draft across retries. A repeat with the same key and content returns the original receipt; different content with that key conflicts. Persist the receipt and email delivery intent together so retrying a submission cannot create a second report or enqueue a second receipt.

Before the first stable release, publish an immutable contract tag. After that, evolve v1 additively and introduce a new major path for incompatible changes. The SDK may target the same API major across several of its own releases.

POST requests must carry the configured project Origin. All project routes require its public Host. The HTTP layer accepts JSON bodies up to 128 KiB. Invalid submission fields return 400, malformed JSON returns 400, incompatible JSON shapes return 422, and oversized bodies return 413. The server uses a JSON `error` string for application errors. Successful retries return 201, including after a new session verifies the same address. Address identity preserves the local part and normalizes the domain to lowercase.

The private email link uses a separate HTML route, `GET /feedback/reports/{token}`, on the project's configured origin. It grants read access to one report for 30 days. Treat the complete URL as a secret.
