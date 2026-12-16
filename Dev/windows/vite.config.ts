import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

// Tauri points the window at this port in development, so it has to be fixed.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1430,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    // WebView2 on Windows; WKWebView when the app runs on a Mac for testing.
    target: ["chrome120", "safari17"],
    sourcemap: false,
  },
  test: {
    environment: "happy-dom",
    maxWorkers: 4,
  },
});
