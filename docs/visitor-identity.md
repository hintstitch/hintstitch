# Use your app's sign-in for feedback

When a signed-in visitor opens Feedback, your backend confirms their verified email address and the widget opens the toolbar. Hintstitch uses that address for the report and follow-up emails. Visitors without an app account can still verify their email in the widget.

## Register a public key

Generate an Ed25519 signing key on your backend. For example, run this Node.js module once in a private directory:

```js
import { generateKeyPairSync } from "node:crypto";
import { writeFileSync } from "node:fs";

const { privateKey, publicKey } = generateKeyPairSync("ed25519");
writeFileSync("visitor-signing.pem", privateKey.export({ type: "pkcs8", format: "pem" }), {
  mode: 0o600,
  flag: "wx",
});
console.log(publicKey.export({ format: "jwk" }).x);
```

Store the private PEM in your backend's secret store. In Hintstitch Server, open **Projects**, select the project, paste the printed public value into **Visitor identity public key**, and save. Replacing or clearing this field immediately invalidates tokens signed with the old key.

## Issue short-lived tokens

Expose an authenticated endpoint in your application. Read the verified email from your server-side session. Return HTTP 401 when the session has ended. Set `Cache-Control: no-store` on responses.

This example uses Node.js and the `jose` package. Load the signing key once on the server. Set the issuer to the project's registered app origin and the audience to its full Hintstitch visitor API URL, including the same project UUID used by the SDK.

```js
import { importPKCS8, SignJWT } from "jose";

const key = await importPKCS8(process.env.VISITOR_SIGNING_PEM, "EdDSA");

// getSession reads and verifies the app's existing login session.
app.get("/api/feedback-identity", async (req, res) => {
  res.set("Cache-Control", "no-store");
  const session = await getSession(req);
  if (!session?.verifiedEmail) return res.sendStatus(401);

  const token = await new SignJWT({})
    .setProtectedHeader({ alg: "EdDSA", typ: "JWT" })
    .setSubject(session.verifiedEmail)
    .setIssuer("https://app.example.org")
    .setAudience("https://reports.example.net/feedback/v1/projects/5ad50d49-c2f1-46f8-b1ec-7319563956a0")
    .setIssuedAt()
    .setExpirationTime("2m")
    .sign(key);
  res.json({ token });
});
```

Hintstitch checks the signature, issuer, audience, issuance time, expiration and subject on each visitor request. Tokens may be valid for up to five minutes. Access is limited to the visitor's project and reports. Team sign-in and plugin authorization have their own credentials.

## Connect the widget

```tsx
const { open } = useFeedback({
  serverUrl: "https://reports.example.net",
  projectId: "5ad50d49-c2f1-46f8-b1ec-7319563956a0",
  identity: user ? {
    email: user.verifiedEmail,
    getToken: async () => {
      const response = await fetch("/api/feedback-identity", { cache: "no-store" });
      if (!response.ok) throw new Error("App sign-in required");
      return (await response.json()).token;
    },
  } : undefined,
});
```

Render the integration after the app has resolved its login state. The SDK calls `getToken` for each visitor API request and keeps the signed token out of persistent browser storage. Use the same email string in the SDK and the signed subject. React discards the widget and its draft when that email changes or the user signs out. With the browser SDK, destroy the previous widget and create a new one when the current user changes. A failed identity check leaves the report unsent and lets the visitor retry.
