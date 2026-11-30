import { defineConfig } from "@playwright/test";
export default defineConfig({
  testDir: "e2e",
  timeout: 120_000,
  workers: 1,
  webServer: {
    cwd: "../../../hintstitch-sdk",
    command: "npm run build && npm exec -w board -- vite preview --host 127.0.0.1 --port 4173 --strictPort",
    env: { VITE_HINTSTITCH_SERVER_URL: "http://localhost:8080" },
    url: "http://127.0.0.1:4173",
  },
  use: { viewport: { width: 1280, height: 820 } },
});
