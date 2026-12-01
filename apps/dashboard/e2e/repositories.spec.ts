import { expect, test } from "@playwright/test";

const team = "http://localhost:8080";
const repositoryUrl = "https://gitlab.com/example/app";
const projects = [
  { id: "8e6ab9a5-62c2-4655-a454-d74356544bb0", name: "Help", origin: "https://help.example.org" },
  { id: "55138a24-d3eb-4487-aadb-2f7fc727a484", name: "Storefront", origin: "https://storefront.example.org" },
] as const;
const [help, storefront] = projects;
const source = "<em>Help for visitors</em>";
const preview = {
  draft: {
    id: "repository-test",
    url: repositoryUrl,
    ref: null,
    paths: ["README.md"],
    files: [{ path: "README.md", text: source }],
    expiresAt: 1_800_000_000,
    revision: null,
  },
  signature: "test-signature",
};

test("admins approve repository files for the selected project", async ({ page }) => {
  const projectPath = `/team/api/projects/${storefront.id}/repositories`;
  const token = "test-read-token";
  const writes: { method: string; path: string; body: unknown }[] = [];
  let linked = false;

  await page.route(team + "/team/api/**", async (route) => {
    const request = route.request();
    const path = new URL(request.url()).pathname;
    const method = request.method();
    if (path === "/team/api/sessions") {
      return route.fulfill({ json: { email: "admin@example.org", admin: true } });
    }
    if (path === "/team/api/projects") {
      return route.fulfill({ json: projects });
    }
    if (method === "GET") {
      const { id, url, ref, paths } = preview.draft;
      return route.fulfill({
        json: path === projectPath && linked
          ? [{ id, url, ref, paths, updatedAt: 1_700_000_000 }]
          : [],
      });
    }
    writes.push({ method, path, body: request.postDataJSON() });
    if (method === "POST") return route.fulfill({ json: preview });
    linked = method === "PUT";
    return route.fulfill({ status: 204 });
  });

  await page.goto(team);
  await page.getByRole("button", { name: "Projects", exact: true }).click();
  const project = page.getByRole("combobox", { name: "Current project" });
  await page.getByRole("button", { name: /^Storefront/ }).click();
  await expect(project).toHaveValue(storefront.id);
  await expect(page.getByLabel("Project name")).toHaveValue(storefront.name);
  await page.getByRole("button", { name: "Add repository" }).click();
  await page.getByRole("textbox", { name: /^Repository URL/ }).fill(repositoryUrl);
  await page.getByLabel("File paths, one per line").fill("README.md");
  const tokenInput = page.getByLabel("Read-only access token");
  await tokenInput.fill(token);
  await page.getByRole("button", { name: "Preview files" }).click();

  const approve = page.getByRole("button", { name: "Approve and save" });
  await expect(page.getByLabel("Contents of README.md")).toHaveText(source);
  await expect(page.locator("pre em")).toHaveCount(0);
  await expect(approve).toBeDisabled();
  await page.getByRole("button", { name: "Back to editing" }).click();
  await expect(tokenInput).toHaveValue("");
  await page.getByRole("button", { name: "Preview files" }).click();
  await page.getByRole("checkbox", { name: /I have reviewed these files/ }).check();
  await approve.click();

  const link = page.getByText(repositoryUrl, { exact: true });
  await expect(link).toBeVisible();
  await project.selectOption(help.id);
  await expect(page.getByRole("button", { name: "Add repository" })).toBeVisible();
  await expect(link).toHaveCount(0);
  await project.selectOption(storefront.id);
  await expect(link).toBeVisible();
  await page.getByRole("button", { name: "Remove", exact: true }).click();
  await page.getByRole("button", { name: "Confirm removal" }).click();
  await expect(link).toHaveCount(0);

  const input = { url: repositoryUrl, ref: null, paths: ["README.md"] };
  expect(writes).toEqual([
    { method: "POST", path: projectPath + "/preview", body: { ...input, token } },
    { method: "POST", path: projectPath + "/preview", body: input },
    { method: "PUT", path: projectPath, body: preview },
    { method: "DELETE", path: projectPath + "/" + preview.draft.id, body: null },
  ]);
});
