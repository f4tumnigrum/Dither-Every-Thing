import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { randomUUID } from "node:crypto";
import { defineConfig, type Rolldown, type UserConfig } from "vite";

type Build = "release" | "test" | "dev";

const devPort = 5273;

const quietDirectives: NonNullable<Rolldown.InputOptions["onLog"]> = (level, log, handler) => {
  if (log.code !== "MODULE_LEVEL_DIRECTIVE") {
    handler(level, log);
  }
};

function node(entry: string, outDir: string, file: string, build: Build): UserConfig {
  return {
    define: {
      DITHER_BUILD: JSON.stringify(build),
      DITHER_DEV_SERVER: JSON.stringify(`http://localhost:${String(devPort)}`),
    },
    build: {
      outDir,
      emptyOutDir: true,
      target: "es2022",
      minify: false,
      sourcemap: false,
      lib: { entry, formats: ["cjs"], fileName: () => file },
      rolldownOptions: { external: ["electron", /^node:/] },
    },
  };
}

export default defineConfig(({ command, mode }) => {
  switch (mode) {
    case "main":
      return node("src/main/main.ts", "dist/main", "main.cjs", "release");
    case "main-test":
      return node("src/main/main.ts", "dist/main", "main.cjs", "test");
    case "main-dev":
      return node("src/main/main.ts", "dist/main", "main.cjs", "dev");
    case "preload":
      return node("src/preload/preload.ts", "dist/preload", "preload.cjs", "release");
    case "engine":
      return node("src/engine/host.ts", "dist/engine", "host.cjs", "release");
    default:
      return {
        root: "src/renderer",
        base: "/",
        plugins: [react(), tailwindcss()],
        ...(command === "serve"
          ? {
              server: {
                port: devPort,
                strictPort: true,
                hmr: { protocol: "ws", host: "localhost", clientPort: devPort },
              },
              html: { cspNonce: randomUUID() },
            }
          : {}),
        build: {
          outDir: "../../dist/renderer",
          emptyOutDir: true,
          target: "es2022",
          assetsInlineLimit: 0,
          modulePreload: { polyfill: false },
          rolldownOptions: { onLog: quietDirectives },
        },
      };
  }
});
