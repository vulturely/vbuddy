import { svelte } from "@sveltejs/vite-plugin-svelte";
import { svelteTesting } from "@testing-library/svelte/vite";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [svelte(), svelteTesting()],
  build: { outDir: "../../target/device-display", emptyOutDir: true },
  server: {
    proxy: process.env.BUDDY_API_ORIGIN
      ? { "/api": { target: process.env.BUDDY_API_ORIGIN, changeOrigin: true } }
      : undefined,
  },
  test: {
    environment: "jsdom",
    setupFiles: ["src/test/setup.ts"],
    include: ["src/**/*.test.ts"],
    // The shared CI runner is slow; typing-heavy screen tests can take over 5s there.
    testTimeout: 30_000,
    coverage: {
      provider: "v8",
      include: [
        "src/modules/buddy/{domain,services,repositories}/**/*.ts",
        "src/modules/buddy/views/**/*.svelte",
        "src/App.svelte",
      ],
      exclude: ["**/*.test.ts"],
      reportsDirectory: "../../target/device-display-coverage",
      reporter: ["text", "json", "json-summary"],
      thresholds: {
        perFile: true,
        lines: 90,
        branches: 90,
        functions: 90,
        statements: 90,
      },
    },
  },
});
