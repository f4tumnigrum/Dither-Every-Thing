import { net, protocol } from "electron";
import { readFile } from "node:fs/promises";
import { assetPath, contentType } from "./assets";

interface Sources {
  readonly script: string;
  readonly style: string;
  readonly connect: string;
}

function policyOf(sources: Sources): string {
  return [
    "default-src 'none'",
    `script-src ${sources.script}`,
    `style-src ${sources.style}`,
    "img-src 'self' data: blob:",
    // Videos brought in play from object URLs, to be drawn frame by frame.
    "media-src blob:",
    "font-src 'self'",
    `connect-src ${sources.connect}`,
    "worker-src 'self'",
    "object-src 'none'",
    "base-uri 'none'",
    "form-action 'none'",
    "frame-ancestors 'none'",
    "require-trusted-types-for 'script'",
  ].join("; ");
}

export const policy = policyOf({ script: "'self'", style: "'self'", connect: "'none'" });

function devPolicy(nonce: string | null): string {
  const server = new URL(DITHER_DEV_SERVER);
  const self = nonce === null ? "'self'" : `'self' 'nonce-${nonce}'`;
  return policyOf({ script: self, style: self, connect: `ws://${server.host} ${server.origin}` });
}

const nonceTag = /<meta property="csp-nonce" nonce="([\w-]+)"/;

async function fromDevServer(request: Request, url: URL): Promise<Response> {
  const accept = request.headers.get("accept");
  try {
    const upstream = await net.fetch(new URL(`${url.pathname}${url.search}`, DITHER_DEV_SERVER).href, {
      headers: accept === null ? {} : { accept },
    });
    const type = upstream.headers.get("content-type") ?? "application/octet-stream";
    const body = await upstream.arrayBuffer();
    const nonce = type.startsWith("text/html") ? (nonceTag.exec(new TextDecoder().decode(body))?.[1] ?? null) : null;
    return new Response(body, {
      status: upstream.status,
      headers: {
        "content-type": type,
        "content-security-policy": devPolicy(nonce),
        "x-content-type-options": "nosniff",
      },
    });
  } catch {
    return new Response(null, { status: 502 });
  }
}

export function registerScheme(): void {
  protocol.registerSchemesAsPrivileged([{ scheme: "app", privileges: { standard: true, secure: true } }]);
}

export function serveContent(root: string, wallpaper: (url: URL) => string | null): void {
  protocol.handle("app", async (request) => {
    const url = new URL(request.url);
    const picture = wallpaper(url);
    if (DITHER_BUILD === "dev" && picture === null && url.host === "dither") {
      return fromDevServer(request, url);
    }
    const file = picture ?? assetPath(root, url);
    if (file === null) {
      return new Response(null, { status: 404 });
    }
    try {
      const body = await readFile(file);
      return new Response(body, {
        headers: {
          "content-type": contentType(file),
          "content-security-policy": policy,
          "x-content-type-options": "nosniff",
        },
      });
    } catch {
      return new Response(null, { status: 404 });
    }
  });
}
