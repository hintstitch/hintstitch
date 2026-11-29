# Browser API

[openapi.yaml](openapi.yaml) is the authoritative design draft. It describes the first vertical slice: requesting an email code, obtaining a visitor session and submitting a text report. The server derives the verified email address from the session. Report links are delivered by email. Draft clarification and capture transport still need separate designs.

The client keeps one submission key per draft across retries. A repeat with the same key and content returns the original receipt; different content with that key conflicts. Persist the receipt and email delivery intent together so retrying a submission cannot create a second report or enqueue a second receipt.

Before the first stable release, publish an immutable contract tag. After that, evolve v1 additively and introduce a new major path for incompatible changes. The SDK may target the same API major across several of its own releases.
