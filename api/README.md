# Browser API

[openapi.yaml](openapi.yaml) defines the browser API. It describes the first vertical slice: requesting an email code, obtaining a visitor session and submitting text or an annotated viewport capture. The server derives the verified email address from the session. Report links are delivered by email.

The client keeps one submission key per draft across retries. A repeat with the same key and content returns the original receipt; different content with that key conflicts. Persist the receipt and email delivery intent together so retrying a submission cannot create a second report or enqueue a second receipt.

Before the first stable release, publish an immutable contract tag. After that, evolve v1 additively and introduce a new major path for incompatible changes. The SDK may target the same API major across several of its own releases.

POST requests must carry the configured project Origin. All project routes require its public Host. The HTTP layer accepts JSON bodies up to 128 KiB. Feedback also accepts multipart bodies up to 5 MiB with a pathname and optional PNG. A replay must match the saved comment, pathname and decoded image. Invalid submission fields return 400, malformed JSON returns 400, incompatible JSON shapes return 422, and oversized bodies return 413. The server uses a JSON `error` string for application errors. Successful retries return 201, including after a new session verifies the same address. Address identity preserves the local part and normalizes the domain to lowercase.

The private email link opens `/feedback/open#<token>` on the project's configured origin. The browser exchanges the fragment in a same-origin POST for a Secure, HttpOnly cookie scoped to the report path. The report ID in that path grants no access on its own. Existing email links with bearer tokens in their paths remain valid until expiry. It grants read and reply access to one report for 30 days. Treat the complete URL as a secret.
