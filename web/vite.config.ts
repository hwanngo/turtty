import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

const hub = process.env.HUB ?? "http://localhost:7681";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  // Inlined assets would need a looser content security policy.
  build: { target: "es2023", assetsInlineLimit: 0, chunkSizeWarningLimit: 800 },
  server: { proxy: { "/api": hub, "/ws": { target: hub.replace("http", "ws"), ws: true } } },
  test: { include: ["src/**/*.test.ts"] },
});
