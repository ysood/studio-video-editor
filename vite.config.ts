import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";

// Tauri expects a fixed port and must see Rust compile errors, so the screen is not
// cleared and the port is strict.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    // The scene frame is a sandboxed iframe with an opaque origin, which loads its module
    // scripts with `Origin: null`. Vite's default only answers localhost origins, so
    // without this the frame's scripts are refused. Development only.
    cors: true,
    watch: { ignored: ["**/src-tauri/**", "**/target/**"] },
  },
  // The scene runtime's worker is started as a module worker (see src/scene3d/frame/spawn.ts),
  // so the chunk it imports must be an ES module; the default `iife` cannot be imported.
  worker: { format: "es" },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    target: "safari16",
    sourcemap: true,
    rollupOptions: {
      // The scene frame is its own page, loaded in a sandboxed iframe. The demo under
      // src/scene3d is deliberately not here: the dev server serves it, a build skips it.
      input: {
        main: fileURLToPath(new URL("./index.html", import.meta.url)),
        "scene-frame": fileURLToPath(new URL("./scene-frame.html", import.meta.url)),
      },
    },
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
  },
});
