import { defineConfig } from "@playwright/test";
export default defineConfig({
  testDir: "e2e",
  timeout: 120_000,
  workers: 1,
  webServer: {
    command: "npm exec -- vite --config e2e/board.vite.mjs --host 127.0.0.1 --port 4173 --strictPort",
    env: { VITE_HINTSTITCH_SERVER_URL: process.env.HINTSTITCH_TEST_TEAM_URL ?? "http://localhost:8080" },
    url: "http://127.0.0.1:4173",
  },
  use: { viewport: { width: 1280, height: 820 } },
});
