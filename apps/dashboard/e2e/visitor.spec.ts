import { readFinalizedReport } from "./plugin";
import {
  test,
  expect,
  type Page,
  type APIRequestContext,
} from "@playwright/test";
import { execFileSync } from "node:child_process";
import { generateKeyPairSync, sign, type KeyObject } from "node:crypto";
import { mkdir } from "node:fs/promises";
import { PNG } from "pngjs";

const team = process.env.HINTSTITCH_TEST_TEAM_URL ?? "http://localhost:8080",
  demo = "http://127.0.0.1:4173",
  mail = (process.env.HINTSTITCH_TEST_MAIL_URL ?? "http://127.0.0.1:8025") + "/api/v1";
async function letter(
  request: APIRequestContext,
  email: string,
  subject: string,
  exclude: string[] = [],
) {
  let body = "";
  await expect
    .poll(
      async () => {
        const result = await request.get(mail + "/messages?limit=100");
        const row = (await result.json()).messages.find(
          (m: any) =>
            !exclude.includes(m.ID) &&
            m.Subject === subject &&
            m.To.some((a: any) => a.Address === email),
        );
        if (row)
          body = (await (await request.get(mail + "/message/" + row.ID)).json())
            .Text;
        return body;
      },
      { timeout: 30000 },
    )
    .not.toBe("");
  return body;
}
async function signIn(
  page: Page,
  request: APIRequestContext,
  email: string,
  button: string,
) {
  const old = (
    await (await request.get(mail + "/messages?limit=100")).json()
  ).messages.filter(
    (m: any) =>
      m.Subject === "Hintstitch verification code" &&
      m.To.some((a: any) => a.Address === email),
  );
  await page.getByLabel("Email address").fill(email);
  await page.getByRole("button", { name: "Email me a code" }).click();
  const mailbox =
    button === "Sign in" ? await page.context().newPage() : undefined;
  if (mailbox) await mailbox.goto(new URL(mail).origin);
  const body = await letter(
    request,
    email,
    "Hintstitch verification code",
    old.map((m: { ID: string }) => m.ID),
  );
  const code = body.match(/\b\d{6}\b/)![0];
  if (button === "Verify code")
    await page.getByLabel("Digit 1 of 6").pressSequentially(code);
  else {
    await page.bringToFront();
    const digits = page
      .getByRole("group", { name: "Verification code" })
      .getByRole("textbox");
    await expect(digits).toHaveCount(6);
    await digits.first().pressSequentially(code.slice(0, 2));
    await expect(digits.nth(2)).toBeFocused();
    const recheck = page.waitForResponse(
      (r) =>
        r.url().endsWith("/team/api/sessions") &&
        r.request().method() === "GET",
    );
    await page.evaluate(() =>
      window.dispatchEvent(new Event("visibilitychange")),
    );
    await recheck;
    await expect(digits.first()).toHaveValue(code[0]);
    await expect(digits.nth(1)).toHaveValue(code[1]);
    await page.reload();
    await digits.nth(3).focus();
    await digits.nth(3).evaluate((field, value) => {
      const clipboardData = new DataTransfer();
      clipboardData.setData("text/plain", value);
      field.dispatchEvent(
        new ClipboardEvent("paste", { clipboardData, bubbles: true }),
      );
    }, code);
    expect(
      await digits.evaluateAll((fields) =>
        fields.map((field) => (field as HTMLInputElement).value).join(""),
      ),
    ).toBe(code);
    await mailbox?.close();
  }
  await page.getByRole("button", { name: button, exact: true }).click();
}

function visitorToken(projectId: string, email: string, key: KeyObject) {
  const iat = Math.floor(Date.now() / 1000);
  const encode = (value: object) => Buffer.from(JSON.stringify(value)).toString("base64url");
  const input = [
    encode({ alg: "EdDSA", typ: "JWT" }),
    encode({ iss: demo, aud: team + "/feedback/v1/projects/" + projectId, sub: email, iat, exp: iat + 120 }),
  ].join(".");
  return input + "." + sign(null, Buffer.from(input), key).toString("base64url");
}

test("verified visitor and invited teammate complete a private conversation", async ({
  browser,
  page,
  request,
}) => {
  const liveAI = process.env.HINTSTITCH_LIVE_AI_TEST === "1";
  const reviewLabel = liveAI ? "Send & chat with AI" : "Review feedback";
  if (liveAI) test.setTimeout(540000);
  const stamp = Date.now(),
    member = "member" + stamp + "@example.org",
    visitor = "visitor" + stamp + "@example.org";
  const admin = process.env.HINTSTITCH_TEST_ADMIN ?? "admin@example.org";
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  await page.goto(team);
  await signIn(page, request, admin, "Sign in");
  await page.getByRole("button", { name: "Projects", exact: true }).click();
  await expect(page.getByLabel("Project ID", { exact: true })).toHaveCount(0);
  await page.getByLabel("Project name").fill("Atlas " + stamp);
  await page.getByLabel("App origin").fill(demo);
  await page.getByLabel("Visitor identity public key (optional)").fill(publicKey.export({ format: "jwk" }).x!);
  await page.getByRole("button", { name: "Save project" }).click();
  const idField = page.getByLabel("Project ID", { exact: true });
  await expect(idField).toHaveValue(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
  const projectId = await idField.inputValue();
  await expect(idField).not.toBeEditable();
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"], { origin: team });
  await page.getByRole("button", { name: "Copy project ID" }).click();
  await expect(page.getByRole("status")).toHaveText("Project ID copied.");
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(projectId);
  const projectName = "Atlas renamed " + stamp;
  await page.getByLabel("Project name").fill(projectName);
  await page.getByRole("button", { name: "Save project" }).click();
  await expect(page.getByRole("option", { name: projectName })).toHaveAttribute("value", projectId);
  await expect(page.locator("main > header")).toContainText(projectName);
  const picker = await page.getByRole("combobox", { name: "Current project" }).boundingBox();
  const sidebar = await page.locator("aside").boundingBox();
  expect(picker!.x + picker!.width).toBeLessThanOrEqual(sidebar!.x + sidebar!.width);
  if (process.env.HINTSTITCH_PREVIEW_DIR) {
    await mkdir(process.env.HINTSTITCH_PREVIEW_DIR, { recursive: true });
    await page.screenshot({ path: process.env.HINTSTITCH_PREVIEW_DIR + "/projects.png" });
  }
  await page.getByRole("button", { name: "Members", exact: true }).click();
  await page.getByLabel("Member email").fill(member);
  await page.getByRole("button", { name: "Send invitation" }).click();
  await letter(request, member, "Your Hintstitch invitation");
  const teamContext = await browser.newContext({
    ignoreHTTPSErrors: true,
    viewport: { width: 1280, height: 820 },
  });
  const teammate = await teamContext.newPage();
  await teammate.goto(team);
  await signIn(teammate, request, member, "Sign in");
  await expect(
    teammate.getByText("Team inbox", { exact: false }).first(),
  ).toBeVisible();
  const customer = await browser.newPage({
    ignoreHTTPSErrors: true,
    viewport: { width: 1000, height: 800 },
  });
  const cdp = await customer.context().newCDPSession(customer);
  await cdp.send("Network.enable");
  await cdp.send("Network.setCookieControls", {
    enableThirdPartyCookieRestriction: true,
  });
  await customer.goto(demo + "/?projectId=" + projectId + "&secret=omit#fragment");
  await customer.evaluate(() => scrollTo(0, 100));
  await expect(customer.locator("[data-hintstitch-widget]")).toHaveCount(1);
  await customer.getByRole("button", { name: "Feedback", exact: true }).focus();
  await customer.keyboard.press("Enter");
  await signIn(customer, request, visitor, "Verify code");
  await expect(customer.getByRole("toolbar")).toBeVisible();
  await customer.reload();
  const greeting = customer.getByRole("heading", { name: "Hello, world." });
  await customer.getByRole("button", { name: "Wave back" }).click();
  await expect(customer.getByRole("status")).toContainText("Wave received");
  // Add a private input to the test page to exercise screenshot redaction.
  await customer.evaluate(() => {
    const input = document.createElement("input");
    input.value = "Private test data";
    input.style.cssText = "position:fixed;left:24px;top:90px";
    document.body.append(input);
  });
  const rect = await customer.locator("body > input").boundingBox();
  await customer.getByRole("button", { name: "Feedback", exact: true }).click();
  await expect(
    customer.getByRole("toolbar", { name: "Feedback tools" }),
  ).toBeVisible();
  await expect(
    customer.getByRole("textbox", { name: "General comment", exact: true }),
  ).toHaveCount(0);
  await customer.evaluate(() => {
    const original = HTMLCanvasElement.prototype.toBlob;
    HTMLCanvasElement.prototype.toBlob = function (callback) {
      HTMLCanvasElement.prototype.toBlob = original;
      callback(null);
    };
  });
  await customer
    .getByRole("button", { name: reviewLabel, exact: true })
    .click();
  await expect(customer.getByRole("alert")).toContainText(
    "still send a text report",
  );
  await customer.getByRole("button", { name: "Back to tools" }).click();
  await customer
    .getByRole("button", { name: reviewLabel, exact: true })
    .click();
  const preview = customer.getByAltText("Screenshot preview");
  await expect(preview).toBeVisible();
  await customer.getByText("App context", { exact: true }).click();
  await expect(customer.locator(".metadata pre")).toContainText('"waves": 1');
  const bytes = await preview.evaluate(async (img: HTMLImageElement) =>
    Array.from(new Uint8Array(await (await fetch(img.src)).arrayBuffer())),
  );
  const png = PNG.sync.read(Buffer.from(bytes));
  const offset =
    4 *
    (Math.floor(rect!.y + rect!.height / 2) * png.width +
      Math.floor(rect!.x + rect!.width / 2));
  expect([...png.data.subarray(offset, offset + 3)]).toEqual([52, 57, 74]);
  await customer.getByRole("button", { name: "Remove screenshot" }).click();
  await expect(preview).toHaveCount(0);
  await customer.getByRole("button", { name: "Back to tools" }).click();
  await customer.getByRole("button", { name: "Select element" }).click();
  await greeting.click();
  await expect(customer.getByRole("toolbar")).toBeVisible();
  await expect(customer.locator(".page-marks rect")).toHaveCount(1);
  await customer.getByLabel("Comment text").fill("Check this greeting.");
  await customer.getByRole("button", { name: "Done", exact: true }).click();
  await customer.getByRole("button", { name: reviewLabel }).click();
  await expect(customer.getByText("h1 · Check this greeting.")).toBeVisible();
  await expect(preview).toBeVisible();
  const heading = (await greeting
    .boundingBox())!;
  const marked = await preview.evaluate(async (img: HTMLImageElement) =>
    Array.from(new Uint8Array(await (await fetch(img.src)).arrayBuffer())),
  );
  const markedPng = PNG.sync.read(Buffer.from(marked));
  const edge =
    4 *
    (Math.round(heading.y) * markedPng.width +
      Math.round(heading.x + heading.width / 2));
  expect([...markedPng.data.subarray(edge, edge + 3)]).toEqual([73, 54, 202]);
  await customer.getByRole("button", { name: "Back to tools" }).click();
  await customer.getByRole("button", { name: "Draw", exact: true }).click();
  const surface = customer.getByLabel("Draw on screenshot");
  await expect(surface).toBeVisible();
  await expect(customer.getByLabel("Pen color")).toHaveValue("#4936ca");
  await customer.getByLabel("Pen color").fill("#00ff00");
  await customer.mouse.move(30, 40);
  await customer.mouse.down();
  await customer.mouse.move(100, 40, { steps: 8 });
  await customer.mouse.up();
  await customer
    .getByRole("button", { name: reviewLabel, exact: true })
    .click();
  const annotated = PNG.sync.read(
    Buffer.from(
      await preview.evaluate(async (img: HTMLImageElement) =>
        Array.from(new Uint8Array(await (await fetch(img.src)).arrayBuffer())),
      ),
    ),
  );
  expect([
    ...annotated.data.subarray(
      4 * (40 * annotated.width + 65),
      4 * (40 * annotated.width + 65) + 3,
    ),
  ]).toEqual([0, 255, 0]);
  const comment = "Could we personalize the greeting? " + stamp;
  await customer
    .getByRole("textbox", { name: "General comment", exact: true })
    .fill(comment);
  if (process.env.HINTSTITCH_PREVIEW_DIR) {
    await mkdir(process.env.HINTSTITCH_PREVIEW_DIR, { recursive: true });
    await customer.screenshot({
      path: process.env.HINTSTITCH_PREVIEW_DIR + "/widget.png",
    });
  }
  // Lose the first receipt after the real browser request has committed.
  await customer.evaluate(() => {
    const original = window.fetch;
    window.fetch = async (...args) => {
      const response = await original(...args);
      if (response.status === 201 && new URL(response.url).pathname.endsWith("/feedback")) {
        window.fetch = original;
        throw new TypeError("Connection interrupted before receipt");
      }
      return response;
    };
  });
  await customer.getByRole("button", { name: liveAI ? "Send feedback" : "Send to team" }).click();
  await customer.getByRole("button", { name: "Retry submission" }).click();
  if (liveAI) {
    await expect(customer.getByText("Feedback received")).toBeVisible();
    const replies = customer
      .getByRole("log", { name: "AI conversation" })
      .locator("article p");
    const streaming = customer.locator("[data-streaming]");
    await expect(streaming).toBeVisible({ timeout: 245000 });
    await expect(customer.locator(".typing-dots")).toBeHidden();
    const first = await streaming.innerText();
    await expect(customer.getByLabel("Your reply")).toBeVisible({
      timeout: 245000,
    });
    expect(await replies.first().innerText()).toContain(first.trim());
    expect((await replies.first().innerText()).length).toBeGreaterThan(
      first.trim().length,
    );
    expect((await replies.first().innerText()).trim().length).toBeGreaterThan(
      10,
    );
    await customer
      .getByLabel("Your reply")
      .fill("I would like the greeting to include my name.");
    await customer.getByRole("button", { name: "Reply to AI" }).click();
    await expect(streaming).toBeVisible({ timeout: 245000 });
    await expect(customer.locator(".typing-dots")).toBeHidden();
    await expect(customer.getByLabel("Your reply")).toBeVisible({
      timeout: 245000,
    });
    await expect(replies).toHaveCount(3);
    expect((await replies.last().innerText()).trim().length).toBeGreaterThan(
      10,
    );
  }
  if (liveAI) {
    await customer.getByLabel("Your reply").fill("Please update the greeting first.");
    await customer.getByRole("button", { name: "Finish & send to team" }).click();
  }
  await expect(
    customer.getByRole("heading", { name: "Feedback handed to the team" }),
  ).toBeVisible();
  await expect(
    customer.getByRole("button", { name: "Reply to AI" }),
  ).toHaveCount(0);
  const link = (await letter(request, visitor, "Your Hintstitch report")).match(
    /https?:\/\/\S+/,
  )![0];
  await teammate.getByRole("button").filter({ hasText: comment }).click();
  await expect(
    teammate.getByAltText("Submitted viewport screenshot"),
  ).toBeVisible();
  await expect(
    teammate.getByRole("listitem").filter({ hasText: "Check this greeting." }),
  ).toBeVisible();
  if (liveAI)
    await expect(
      teammate.getByText("I would like the greeting to include my name.", {
        exact: true,
      }),
    ).toBeVisible();
  await expect(
    teammate.getByText("Feedback finalized for the team.", { exact: true }),
  ).toBeVisible();
  if (liveAI)
    await expect(
      teammate.getByText("Please update the greeting first.", {
        exact: true,
      }),
    ).toBeVisible();
  await expect(teammate.getByRole("region", { name: "App context" })).toContainText('"waves": 1');
  await teammate.getByLabel("Report status").selectOption("In progress");
  await teammate
    .getByPlaceholder("Write a reply…")
    .fill("Which browser did you use?");
  await teammate.getByRole("button", { name: "Send reply" }).click();
  const followup = (
    await letter(request, visitor, "A reply to your feedback")
  ).match(/https?:\/\/\S+/)![0];
  const reader = await browser.newPage({
    ignoreHTTPSErrors: true,
    viewport: { width: 390, height: 780 },
  });
  const emailed = new URL(followup);
  expect(emailed.origin).toBe(team);
  expect(emailed.pathname).toBe("/feedback/open");
  expect(emailed.hash).toMatch(/^#[A-Za-z0-9_-]{43}$/);
  await reader.goto(followup);
  await expect(
    reader.getByRole("listitem").filter({ hasText: "Check this greeting." }),
  ).toBeVisible();
  await expect(reader.getByText("Which browser did you use?")).toBeVisible();
  expect(new URL(reader.url()).hash).toBe("");
  expect(reader.url()).not.toContain(emailed.hash.slice(1));
  await reader.getByLabel("Your reply").fill("Mobile Safari.");
  await reader.getByRole("button", { name: "Send reply" }).click();
  await expect(reader.getByText("Mobile Safari.")).toBeVisible();
  await reader.goto(link);
  await expect(reader.getByText("Mobile Safari.")).toBeVisible();
  await expect(teammate.getByText("Mobile Safari.")).toBeVisible({
    timeout: 12000,
  });
  await readFinalizedReport(teammate, comment, annotated);
  if (process.env.HINTSTITCH_RESTART_TEST === "1") {
    execFileSync("docker", ["compose", "restart"], {
      cwd: "../..",
      stdio: "pipe",
    });
    await expect
      .poll(
        async () => {
          try {
            return (await reader.goto(link))?.status();
          } catch {
            return 0;
          }
        },
        { timeout: 30000 },
      )
      .toBe(200);
    await expect(reader.getByText("Mobile Safari.")).toBeVisible();
    await expect(reader.getByAltText("Submitted screenshot")).toHaveJSProperty(
      "naturalWidth",
      png.width,
    );
    await teammate.reload();
    await expect(teammate.getByText("Mobile Safari.")).toBeVisible();
  }
  if (process.env.HINTSTITCH_PREVIEW_DIR) {
    await teammate.screenshot({
      path: process.env.HINTSTITCH_PREVIEW_DIR + "/inbox.png",
    });
  }
  await teammate.setViewportSize({ width: 390, height: 780 });
  await teammate.reload();
  await teammate.getByRole("button").filter({ hasText: comment }).click();
  await expect(
    teammate.getByRole("button", { name: "Inbox", exact: true }).last(),
  ).toBeVisible();
  await page
    .locator(".record")
    .filter({ hasText: member })
    .getByRole("button", { name: "Revoke" })
    .click();
  await expect(
    teammate.getByAltText("Submitted viewport screenshot"),
  ).toHaveCount(0, { timeout: 12000 });
  await teamContext.close();
  await customer.close();
  await reader.close();

  for (const [sdk, signed] of [["browser", false], ["browser", true], ["react", true]] as const) {
    const sdkPage = await browser.newPage();
    try {
      const email = `sdk-${sdk}-${signed ? "signed" : "email"}-${stamp}@example.org`;
      if (signed) {
        await sdkPage.addInitScript((visitor) => {
          Object.assign(window, { hintstitchTestVisitor: visitor });
        }, { email, token: visitorToken(projectId, email, privateKey) });
      }
      await sdkPage.goto(`${demo}/?sdk=${sdk}&projectId=${projectId}`);
      await sdkPage.getByRole("button", { name: "Feedback", exact: true }).click();
      if (!signed) await signIn(sdkPage, request, email, "Verify code");
      await expect(sdkPage.getByRole("toolbar", { name: "Feedback tools" })).toBeVisible();
      await sdkPage.getByRole("button", { name: reviewLabel, exact: true }).click();
      const note = `SDK ${sdk} ${signed ? "signed" : "email"} ${stamp}`;
      await sdkPage.getByRole("textbox", { name: "General comment", exact: true }).fill(note);
      const accepted = sdkPage.waitForResponse((response) =>
        response.url() === `${team}/feedback/v1/projects/${projectId}/feedback` &&
        response.request().method() === "POST",
      );
      await sdkPage.getByRole("button", { name: liveAI ? "Send & chat with AI" : "Send to team", exact: true }).click();
      const receipt = await accepted;
      expect(receipt.status()).toBe(201);
      const { feedbackId } = await receipt.json();
      const report = await page.request.get(`${team}/team/api/projects/${projectId}/reports/${feedbackId}`);
      expect(report.status()).toBe(200);
      expect((await report.json()).report).toMatchObject({ email, comment: note });
    } finally {
      await sdkPage.close();
    }
  }
});

test("expired visitor session preserves the frozen draft across verification", async ({
  page,
}) => {
  let aiCalls = 0;
  let handoffCalls = 0;
  const submissions: { key: string; comment: string; path: string }[] = [];
  await page.route("**/feedback/v1/projects/*/**", async (route) => {
    const request = route.request();
    if (request.url().endsWith("/feedback")) {
      const data = await new Response(
        new Uint8Array(request.postDataBuffer()!),
        { headers: { "content-type": request.headers()["content-type"] } },
      ).formData();
      submissions.push({
        key: request.headers()["idempotency-key"],
        comment: String(data.get("comment")),
        path: String(data.get("path")),
      });
      await route.fulfill(
        submissions.length === 1
          ? { status: 401 }
          : { status: 201, json: { feedbackId: "receipt-1" } },
      );
    } else if (request.url().endsWith("/handoff")) {
      handoffCalls++;
      expect(request.postDataJSON()).toEqual({
        turn: 2,
        body: "Include this final note.",
      });
      await route.fulfill({ status: handoffCalls === 1 ? 503 : 204 });
    } else if (request.url().endsWith("/assistant")) {
      aiCalls++;
      const { turn, body } = request.postDataJSON();
      const activity = page.getByRole("dialog", { name: "Hintstitch feedback" }).getByRole("status");
      await expect(activity).toContainText(
        turn === 0 ? "Reviewing your feedback" : "Preparing a reply",
      );
      await expect(activity.locator(".typing-dots")).toBeVisible();
      expect(request.headers().accept).toBe("application/x-ndjson");
      if (aiCalls === 1)
        await route.fulfill({
          contentType: "application/x-ndjson",
          body: JSON.stringify({ type: "delta", text: "Incomplete" }) + "\n",
        });
      else {
        const history = [{ kind: "AI", body: "Which greeting would you like?" }];
        if (turn === 1)
          history.push(
            { kind: "Visitor", body },
            { kind: "AI", body: "That explains the missing confirmation." },
          );
        await route.fulfill({ status: 200, json: history });
      }
    } else if (request.url().endsWith("/challenges")) {
      await route.fulfill({ status: 202, json: { challengeId: "test" } });
    } else if (request.method() === "POST" && request.url().endsWith("/sessions")) {
      await route.fulfill({ status: 200, json: { accessToken: "visitor-token" } });
    } else await route.fulfill({ status: 204 });
  });
  await page.goto(demo + "/?private=omitted#secret");
  await page.getByRole("button", { name: "Feedback", exact: true }).click();
  await page
    .getByRole("toolbar")
    .getByRole("button", { name: "Send & chat with AI" })
    .click();
  await page
    .getByLabel("General comment", { exact: true })
    .fill("Keep this exact comment.");
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Feedback", exact: true }).click();
  await page
    .getByRole("toolbar")
    .getByRole("button", { name: "Send & chat with AI" })
    .click();
  await expect(
    page.getByRole("textbox", { name: "General comment", exact: true }),
  ).toHaveValue("Keep this exact comment.");
  await page.getByRole("button", { name: "Send feedback" }).click();
  await page.getByLabel("Email address").fill("visitor@example.org");
  await page.getByRole("button", { name: "Email me a code" }).click();
  const digits = page
    .getByRole("group", { name: "Verification code" })
    .getByRole("textbox");
  await expect(digits).toHaveCount(6);
  await digits.first().pressSequentially("01");
  await expect(digits.nth(2)).toBeFocused();
  await digits.nth(2).press("Backspace");
  await expect(digits.nth(1)).toHaveValue("");
  await digits.nth(1).evaluate((input) => {
    const clipboardData = new DataTransfer();
    clipboardData.setData("text/plain", "012345");
    input.dispatchEvent(
      new ClipboardEvent("paste", { clipboardData, bubbles: true }),
    );
  });
  expect(
    await digits.evaluateAll((nodes) =>
      nodes.map((n) => (n as HTMLInputElement).value).join(""),
    ),
  ).toBe("012345");
  const reset = page.getByRole("button", { name: "Use another code" });
  const centered = await reset.evaluate((b) => {
    const button = b.getBoundingClientRect(),
      form = b.closest("form")!.getBoundingClientRect();
    return (
      getComputedStyle(b).borderTopWidth === "0px" &&
      Math.abs(button.left + button.width / 2 - form.left - form.width / 2) < 1
    );
  });
  expect(centered).toBe(true);
  await page.getByRole("button", { name: "Verify code" }).click();
  await page
    .getByRole("toolbar")
    .getByRole("button", { name: "Send & chat with AI" })
    .click();
  await expect(
    page.getByRole("textbox", { name: "General comment", exact: true }),
  ).toHaveAttribute("readonly", "");
  await page.getByRole("button", { name: "Retry submission" }).click();
  await expect(page.getByText("Feedback received")).toBeVisible();
  await page.getByRole("button", { name: "Retry AI response" }).click();
  await expect(page.getByRole("log")).toContainText(
    "Which greeting would you like?",
  );
  await page.getByLabel("Your reply").fill("The confirmation was missing.");
  await page.getByRole("button", { name: "Reply to AI" }).click();
  await expect(page.getByRole("log")).toContainText(
    "That explains the missing confirmation.",
  );
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Feedback", exact: true }).click();
  await expect(page.getByRole("log")).toContainText(
    "The confirmation was missing.",
  );
  await expect(page.getByRole("dialog", { name: "Hintstitch feedback" }).getByRole("status")).toHaveCount(0);
  await page.getByLabel("Your reply").fill("Include this final note.");
  await page.getByRole("button", { name: "Finish & send to team" }).click();
  await page.getByRole("button", { name: "Retry handoff" }).click();
  await expect(
    page.getByRole("heading", { name: "Feedback handed to the team" }),
  ).toBeVisible();
  expect(handoffCalls).toBe(2);
  expect(aiCalls).toBe(3);
  expect(submissions).toHaveLength(2);
  expect(submissions[0]).toEqual(submissions[1]);
  expect(submissions[0].path).toBe("/");
});

test("toolbar replaces its launcher and grows left from the same corner", async ({
  page,
}) => {
  await page.setViewportSize({ width: 788, height: 854 });
  await page.route("**/projects/*/sessions", (route) =>
    route.fulfill({ status: 204 }),
  );
  await page.goto(demo);
  const launcher = page.getByRole("button", { name: "Feedback", exact: true });
  const initial = (await launcher.boundingBox())!;
  await launcher.click();
  const dialog = page.getByRole("dialog");
  const toolbar = page.getByRole("toolbar");
  await expect(toolbar).toBeVisible();
  await expect(launcher).toBeHidden();
  const rightEdge = async () => {
    const rect = (await dialog.boundingBox())!;
    return rect.x + rect.width;
  };
  await expect.poll(rightEdge).toBe(initial.x + initial.width);
  const compact = (await dialog.boundingBox())!;
  expect(compact.y + compact.height).toBe(initial.y + initial.height);
  await toolbar.getByRole("button", { name: "Draw", exact: true }).click();
  await expect(page.getByLabel("Pen color")).toBeVisible();
  await expect.poll(rightEdge).toBe(initial.x + initial.width);
  expect((await dialog.boundingBox())!.x).toBeLessThan(compact.x);
  await page.setViewportSize({ width: 390, height: 780 });
  // Font metrics differ by platform. On a narrow viewport the toolbar
  // preserves its left gutter when its full width cannot fit at the anchor.
  await expect.poll(async () => {
    const rect = (await dialog.boundingBox())!;
    const anchoredEdge = 390 - (788 - initial.x - initial.width);
    return Math.abs(rect.x + rect.width - Math.max(anchoredEdge, 8 + rect.width));
  }).toBeLessThan(1);
  const action = toolbar.getByRole("button", {
    name: "Send & chat with AI",
    exact: true,
  });
  await expect(
    action.getByText("Send & chat with AI", { exact: true }),
  ).toBeInViewport({ ratio: 1 });
  await toolbar.getByRole("button", { name: "Close feedback" }).click();
  await expect(launcher).toBeVisible();
  await expect(launcher).toBeFocused();
});

test("selecting a live control pins it without activating it", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 780 });
  await page.route("**/projects/*/sessions", (route) =>
    route.fulfill({ status: 204 }),
  );
  await page.goto(demo);
  await page.evaluate(() => {
    const button = document.createElement("button");
    button.textContent = "Assign task";
    button.style.cssText = "position:fixed;inset:8px auto auto 8px";
    for (const type of ["pointerdown", "click"])
      button.addEventListener(type, () => (button.dataset.activated = "yes"));
    document.body.append(button);
  });
  await page.getByRole("button", { name: "Feedback", exact: true }).click();
  const target = page.getByRole("button", { name: "Assign task" });
  await page.getByRole("button", { name: "Select element" }).click();
  await target.hover();
  await expect(page.locator(".page-marks rect")).toHaveCount(1);
  await target.click();
  await expect(target).not.toHaveAttribute("data-activated", "yes");
  await expect(page.getByRole("toolbar")).toBeVisible();
  await page.getByLabel("Comment text").fill("Assignment is missing.");
  await page.getByRole("button", { name: "Done" }).click();
  await page.getByRole("button", { name: "Comment", exact: true }).click();
  await page.mouse.move(30, 280);
  await expect(page.locator(".page-marks rect")).toHaveCount(1);
  await page.mouse.click(30, 280);
  await page.getByLabel("Comment text").fill("First version");
  await page.getByRole("button", { name: "Done" }).click();
  const pin = page.getByRole("button", { name: "Edit comment 2" });
  await expect(pin).toBeVisible();
  expect(await pin.boundingBox()).toMatchObject({ x: 30, y: 280 });
  await pin.click();
  await expect(page.getByLabel("Comment text")).toHaveValue("First version");
  await page.getByLabel("Comment text").fill("Updated page note");
  await page.getByLabel("Comment text").press("Enter");
  await page.getByRole("button", { name: "Send & chat with AI" }).click();
  await expect(page.getByAltText("Screenshot preview")).toBeVisible();
  await expect(page.getByRole("listitem")).toHaveText([
    "button · Assignment is missing.",
    "Page note · Updated page note",
  ]);
  await page.setViewportSize({ width: 390, height: 480 });
  const send = page.getByRole("button", { name: "Send feedback", exact: true });
  const hint =
    "Your comment, annotations and any screenshot will be shared with the configured AI service for follow-up questions.";
  await expect(send).toHaveAccessibleDescription(hint);
  await expect(page.getByText(hint)).toBeInViewport({ ratio: 1 });
  await expect(send).toBeInViewport({ ratio: 1 });
  const initial = await send.boundingBox();
  const scrolled = await page.locator(".review-content").evaluate((el) => {
    el.scrollTop = el.scrollHeight;
    return el.scrollTop;
  });
  expect(scrolled).toBeGreaterThan(0);
  expect(await send.boundingBox()).toEqual(initial);
  await expect(page.getByLabel("General comment")).toHaveValue("");
});

test("streaming follows the latest text and preserves a visitor's reading position", async ({
  page,
}) => {
  await page.route("**/projects/*/sessions", (route) =>
    route.fulfill({ status: 204 }),
  );
  await page.route("**/projects/*/feedback", (route) =>
    route.fulfill({ status: 201, json: { feedbackId: "scroll-test" } }),
  );
  await page.goto(demo);
  await page.evaluate(() => {
    const fetchPage = window.fetch.bind(window);
    window.fetch = (input, init) => {
      if (!String(input).endsWith("/assistant")) return fetchPage(input, init);
      let answer = "";
      const stream = new ReadableStream({
        start(controller) {
          const encoder = new TextEncoder();
          const emit = (event: unknown) =>
            controller.enqueue(encoder.encode(JSON.stringify(event) + "\n"));
          window.addEventListener("test-chat-delta", (event) => {
            const text = (event as CustomEvent<string>).detail;
            answer += text;
            emit({ type: "delta", text });
          });
          window.addEventListener(
            "test-chat-done",
            () => {
              emit({ type: "done", messages: [{ kind: "AI", body: answer }] });
              controller.close();
            },
            { once: true },
          );
        },
      });
      return Promise.resolve(
        new Response(stream, {
          headers: { "Content-Type": "application/x-ndjson" },
        }),
      );
    };
  });
  await page.getByRole("button", { name: "Feedback", exact: true }).click();
  await page.getByRole("button", { name: "Send & chat with AI" }).click();
  await page
    .getByRole("button", { name: "Send feedback", exact: true })
    .click();
  await expect(page.getByRole("dialog", { name: "Hintstitch feedback" }).getByRole("status")).toContainText("Reviewing");
  const log = page.getByRole("log");
  const position = () => log.evaluate((el) => el.scrollTop);
  const gap = () =>
    log.evaluate((el) => el.scrollHeight - el.clientHeight - el.scrollTop);
  const chunk = async (text: string) => {
    await page.evaluate(
      (detail) =>
        window.dispatchEvent(new CustomEvent("test-chat-delta", { detail })),
      text,
    );
    await expect(log).toContainText(text.trim().split("\n").pop()!);
  };
  await chunk("First line\n".repeat(50) + "Initial bottom\n");
  await expect.poll(position).toBeGreaterThan(0);
  await chunk("Next line\n".repeat(12) + "Following\n");
  await expect.poll(gap).toBeLessThanOrEqual(1);
  await log.hover();
  await page.mouse.wheel(0, -180);
  await expect.poll(gap).toBeGreaterThan(100);
  const jump = page.getByRole("button", { name: "Jump to latest reply" });
  await expect(jump).toBeVisible();
  await expect(jump).not.toHaveAttribute("data-unread", "");
  const paused = await position();
  await chunk("Reading above\n");
  await expect(jump).toHaveAccessibleDescription("Unread reply text below");
  await expect(jump).toHaveAttribute("data-unread", "");
  expect(await position()).toBe(paused);
  await jump.click();
  await expect(jump).toBeHidden();
  await expect.poll(gap).toBeLessThanOrEqual(1);
  await chunk("Following again\n");
  expect(await gap()).toBeLessThanOrEqual(1);
  await page.mouse.wheel(0, -180);
  await expect.poll(gap).toBeGreaterThan(100);
  await expect(jump).not.toHaveAttribute("data-unread", "");
  await chunk("Last words");
  await expect(jump).toHaveAttribute("data-unread", "");
  const beforeCompletion = await position();
  await page.evaluate(() => window.dispatchEvent(new Event("test-chat-done")));
  await expect(page.getByLabel("Your reply")).toBeVisible();
  expect(await position()).toBe(beforeCompletion);
  await expect(jump).toBeVisible();
  await expect(jump).toHaveAttribute("data-unread", "");
  await expect(jump).toHaveAccessibleDescription("Unread reply text below");
  await log.hover();
  await page.mouse.wheel(0, 2000);
  await expect(jump).toBeHidden();
  await page.mouse.wheel(0, -180);
  await expect(jump).toBeVisible();
  await expect(jump).not.toHaveAttribute("data-unread", "");
  await jump.press("Enter");
  await expect.poll(gap).toBeLessThanOrEqual(1);
  await expect(jump).toBeHidden();
});

test("a direct submission stays a handoff if AI is enabled after preview", async ({ page }) => {
  await page.route("**/projects/*/sessions", (route) =>
    route.fulfill({ status: 204, headers: { "Hintstitch-AI-Enabled": "false", "Access-Control-Expose-Headers": "Hintstitch-AI-Enabled" } }),
  );
  await page.route("**/projects/*/feedback", (route) =>
    route.fulfill({ status: 201, json: { feedbackId: "direct", finalized: false } }),
  );
  const actions: string[] = [];
  await page.route("**/feedback/direct/*", (route) => {
    actions.push(new URL(route.request().url()).pathname.split("/").pop()!);
    return route.fulfill({ status: 204 });
  });
  await page.goto(demo);
  await page.getByRole("button", { name: "Feedback", exact: true }).click();
  await page.getByRole("button", { name: "Review feedback" }).click();
  await page.getByRole("button", { name: "Send to team" }).click();
  await expect(page.getByRole("heading", { name: "Feedback handed to the team" })).toBeVisible();
  expect(actions).toEqual(["handoff"]);
});
