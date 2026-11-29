import { defineConfig } from "vite";
import tailwind from "@tailwindcss/vite";
export default defineConfig({
  plugins: [tailwind()],
  resolve: { alias: { "@": new URL("./src/", import.meta.url).pathname } },
});
