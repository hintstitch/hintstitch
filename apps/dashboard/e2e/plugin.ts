import { expect, type Page } from "@playwright/test";
import { createHash, randomBytes } from "node:crypto";
import { PNG } from "pngjs";

// Use the teammate's browser session for consent and a separate bearer credential for MCP.
export async function readFinalizedReport(
  page: Page,
  comment: string,
  expectedImage: PNG,
) {
  const origin = new URL(page.url()).origin;
  const resource = origin + "/mcp";
  const verifier = randomBytes(32).toString("base64url");
  const callback = "http://127.0.0.1:43210/callback";
  const params = new URLSearchParams({
    resource,
    client_id: "hintstitch-codex",
    scope: "reports:read",
    redirect_uri: callback,
    response_type: "code",
    state: randomBytes(16).toString("hex"),
    code_challenge: createHash("sha256").update(verifier).digest("base64url"),
    code_challenge_method: "S256",
  });
  const consent = await page.context().newPage();
  await consent.route(callback + "?**", (route) =>
    route.fulfill({ body: "Connected" }),
  );
  await consent.goto(origin + "/oauth/authorize?" + params);
  await consent.getByRole("button", { name: "Allow read access" }).click();
  await consent.waitForURL(callback + "?**");
  const result = new URL(consent.url()).searchParams;
  expect(result.get("state")).toBe(params.get("state"));
  expect(result.get("iss")).toBe(origin);
  const token = await page.evaluate(
    async (fields) => {
      const response = await fetch("/oauth/token", {
        method: "POST",
        credentials: "omit",
        body: new URLSearchParams(fields),
      });
      if (!response.ok)
        throw new Error("Token exchange failed: " + response.status);
      return (await response.json()).access_token as string;
    },
    {
      grant_type: "authorization_code",
      resource,
      client_id: "hintstitch-codex",
      redirect_uri: callback,
      code_verifier: verifier,
      code: result.get("code")!,
    },
  );

  async function call(name: string, args: Record<string, unknown> = {}) {
    return page.evaluate(
      async ({ name, args, token }) => {
        const response = await fetch("/mcp", {
          method: "POST",
          credentials: "omit",
          headers: {
            Authorization: "Bearer " + token,
            "Content-Type": "application/json",
          },
          body: JSON.stringify({
            jsonrpc: "2.0",
            id: 1,
            method: "tools/call",
            params: { name, arguments: args },
          }),
        });
        if (!response.ok)
          throw new Error("MCP request failed: " + response.status);
        return (await response.json()).result.content[0];
      },
      { name, args, token },
    );
  }
  const list = JSON.parse((await call("list_reports")).text);
  const report = list.reports.find(
    (r: { comment: string }) => r.comment === comment,
  );
  expect(report).toBeDefined();
  const args = { report_id: report.report_id };
  const detail = JSON.parse((await call("get_report", args)).text);
  expect(detail.context.app).toEqual({ waves: 1 });
  expect(detail.conversation.map((m: { text: string }) => m.text)).toContain(
    "Mobile Safari.",
  );
  const image = await call("get_screenshot", args);
  expect(image.mimeType).toBe("image/png");
  const decoded = PNG.sync.read(Buffer.from(image.data, "base64"));
  expect(decoded.data.equals(expectedImage.data)).toBeTruthy();
  await consent.close();
}
