import { Button } from "@/components/ui/button";
import { api } from "./data";
import { Brand, Form } from "./forms";

export function PluginConsent({ email }: { email: string }) {
  const params: Record<string, string> = {};
  new URLSearchParams(window.location.search).forEach((value, key) => {
    params[key] = value;
  });
  const clients = new Map([
    ["hintstitch-codex", "Codex"],
    ["hintstitch-chatgpt", "ChatGPT"],
  ]);
  const client = params.client_id?.startsWith("hintstitch-loopback.")
    ? "the local MCP client"
    : clients.get(params.client_id);
  async function decide(allow: boolean) {
    const result = await api<{ redirect: string }>("oauth/authorize", "POST", {
      ...params,
      allow,
    });
    window.location.assign(result.redirect);
  }
  return (
    <main className="login">
      <section>
        <Brand />
        {client ? (
          <>
            <h1>Connect {client} to Hintstitch?</h1>
            <p>
              Signed in as {email}. {client} will be able to read finalized
              reports, screenshots and conversations in projects you can access.
            </p>
            <Form submit={() => decide(true)}>
              {(busy) => <Button disabled={busy}>Allow read access</Button>}
            </Form>
            <Form submit={() => decide(false)}>
              {(busy) => (
                <Button variant="outline" disabled={busy}>
                  Cancel
                </Button>
              )}
            </Form>
          </>
        ) : (
          <p role="alert">Unknown plugin client.</p>
        )}
      </section>
    </main>
  );
}
