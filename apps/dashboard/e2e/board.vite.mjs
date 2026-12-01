import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";

const dashboard = fileURLToPath(new URL("../", import.meta.url));
const board = resolve(process.env.HINTSTITCH_TEST_BOARD_DIR ??
  fileURLToPath(new URL("../../../../hintstitch-sdk/examples/board/", import.meta.url)));
const fixture = fileURLToPath(new URL("./board-sdk.ts", import.meta.url));
const boardEntry = resolve(board, "src/main.tsx");

export default defineConfig({
  root: board,
  cacheDir: resolve(dashboard, "node_modules/.vite-hintstitch-board"),
  resolve: { dedupe: ["react", "react-dom"] },
  server: { fs: { allow: [dirname(dirname(board)), dashboard] } },
  esbuild: { jsx: "automatic" },
  plugins: [{
    name: "hintstitch-board-fixture",
    enforce: "pre",
    transform(source, id) {
      if (id !== boardEntry) return;
      return source.replace('from "@hintstitch/react";', `from ${JSON.stringify(fixture)};`);
    },
  }],
});
