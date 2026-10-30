import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { randomUUID } from "node:crypto";
import { defineConfig, type Rolldown } from "vite";

const quietDirectives: NonNullable<Rolldown.InputOptions["onLog"]> = (level, log, handler) => {
  if (log.code !== "MODULE_LEVEL_DIRECTIVE") {
    handler(level, log);
  }
};

function headers(self: string): Record<string, string> {
  return {
    "content-security-policy": [
      "default-src 'none'",
      `script-src ${self}`,
      `style-src ${self}`,
      "img-src 'self' data: blob:",
      "media-src blob:",
      "font-src 'self'",
      "connect-src 'self'",
      "worker-src 'self'",
      "object-src 'none'",
      "base-uri 'none'",
      "form-action 'none'",
      "frame-ancestors 'none'",
      "require-trusted-types-for 'script'",
    ].join("; "),
    "x-content-type-options": "nosniff",
    "referrer-policy": "no-referrer",
    "cross-origin-opener-policy": "same-origin",
  };
}

export default defineConfig(({ command, isPreview }) => {
  const nonce = randomUUID();
  return {
    plugins: [react(), tailwindcss()],
    ...(command === "serve" && isPreview !== true
      ? { html: { cspNonce: nonce }, server: { headers: headers(`'self' 'nonce-${nonce}'`) } }
      : {}),
    build: {
      target: "es2022",
      assetsInlineLimit: 0,
      modulePreload: { polyfill: false },
      rolldownOptions: { onLog: quietDirectives },
    },
    preview: { headers: headers("'self'") },
  };
});
