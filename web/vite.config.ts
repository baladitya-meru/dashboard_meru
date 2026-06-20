import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Dev server proxies /api (REST + WebSocket) to the Rust engine's API on :8080,
// so the browser talks to a single origin and the live WS upgrades cleanly.
export default defineConfig({
  plugins: [react()],
  server: {
    // 5174, pinned: 5173 belongs to another local project. strictPort makes a
    // clash fail loudly instead of silently hopping ports.
    port: 5175,
    strictPort: true,
    proxy: {
      "/api": {
        target: "http://127.0.0.1:8081",
        changeOrigin: true,
        ws: true,
      },
    },
  },
});
