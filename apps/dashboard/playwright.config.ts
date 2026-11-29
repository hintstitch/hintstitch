import { defineConfig } from "@playwright/test";
export default defineConfig({
  testDir: "e2e",
  timeout: 120_000,
  workers: 1,
  use: {
    ignoreHTTPSErrors: true,
    viewport: { width: 1280, height: 820 },
    launchOptions: {
      args: [
        "--no-proxy-server",
        "--host-resolver-rules=MAP *.localhost 127.0.0.1",
      ],
    },
  },
});
