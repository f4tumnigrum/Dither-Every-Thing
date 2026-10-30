// Measures the graph engine end to end: the page uploads an image over its frame port, sends a
// small document (source.image → halftone.dither), opens a view and patches parameters; the engine
// host renders in Rust and frames come back to the page. Run with test:e2e, which builds the engine
// binary first.
import { spawn, type ChildProcess } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";
import { chromium, type Browser, type Page } from "playwright-core";
import { afterAll, beforeAll, expect, test } from "vitest";

const appDir = path.resolve(import.meta.dirname, "../..");
const electron = createRequire(import.meta.url)("electron") as string;

let child: ChildProcess;
let browser: Browser;
let page: Page;
let userData: string;

function devtools(proc: ChildProcess): Promise<string> {
  return new Promise((resolve, reject) => {
    let output = "";
    proc.stderr?.on("data", (chunk: Buffer) => {
      output += chunk.toString();
      const url = /DevTools listening on (ws:\/\/\S+)/.exec(output)?.[1];
      if (url !== undefined) {
        resolve(url);
      }
    });
    proc.once("exit", (code) => {
      reject(new Error(`electron exited with ${String(code)}: ${output}`));
    });
  });
}

beforeAll(async () => {
  userData = mkdtempSync(path.join(tmpdir(), "dither-engine-e2e-"));
  writeFileSync(path.join(userData, "shell-state.json"), JSON.stringify({ language: "en" }));
  child = spawn(electron, [appDir, "--remote-debugging-port=0", `--user-data-dir=${userData}`], {
    stdio: ["ignore", "ignore", "pipe"],
  });
  browser = await chromium.connectOverCDP(await devtools(child));
  const context = browser.contexts()[0];
  if (context === undefined) {
    throw new Error("no browser context");
  }
  const isApp = (candidate: Page): boolean => candidate.url().startsWith("app://dither/");
  page = context.pages().find(isApp) ?? (await context.waitForEvent("page", { predicate: isApp }));
  await page.locator("main").waitFor();
});

afterAll(async () => {
  const exited = new Promise((resolve) => child.once("exit", resolve));
  await browser.close();
  child.kill();
  await exited;
  rmSync(userData, { recursive: true, force: true });
});

interface Timing {
  readonly node: string;
  readonly kind: string;
  readonly ms: number;
  readonly cached: boolean;
}

interface Case {
  readonly name: string;
  readonly width: number;
  readonly height: number;
  readonly scale: number;
  readonly colors: number;
  /** Median time from sending a patch to holding its frame. */
  readonly latency: number;
  /** Median time the nodes took, as the frame reports. */
  readonly engine: number;
  /** The node timings of the run with the median engine time. */
  readonly timings: readonly Timing[];
  readonly bytes: number;
}

interface Measured {
  readonly protocol: number;
  readonly asset: { readonly width: number; readonly height: number; readonly format: string };
  readonly encode: number;
  readonly upload: number;
  readonly first: { readonly ms: number; readonly size: readonly number[]; readonly format: string };
  readonly visible: { readonly before: number; readonly after: number; readonly changed: boolean };
  readonly cases: readonly Case[];
  readonly coalesced: {
    readonly patches: number;
    readonly frames: number;
    readonly lastRev: number;
    readonly rev: number;
  };
  readonly failed: { readonly node: unknown; readonly type: unknown };
  readonly closed: { readonly frames: number };
  readonly cache: Record<string, unknown>;
}

test("the page renders a graph through the engine host and gets frames back", async () => {
  const measured = await page.evaluate(async (): Promise<Measured> => {
    interface Shell {
      requestPort(): void;
    }
    interface Header {
      view: number;
      generation: number;
      rev: number;
      size: [number, number];
      scale: number;
      partial: boolean;
      format: { type: string; colors?: number };
      timings: Timing[];
    }
    interface Frame {
      header: Header;
      payload: Uint8Array;
    }
    const shell = Reflect.get(window, "ditherShell") as Shell;
    const ports = new Map<string, MessagePort>();
    const both = new Promise<void>((resolve) => {
      const receive = (event: MessageEvent<unknown>): void => {
        const data = event.data as { type?: unknown };
        const port = event.ports[0];
        if (event.source !== window || port === undefined || typeof data.type !== "string") {
          return;
        }
        ports.set(data.type, port);
        if (ports.has("dither:port") && ports.has("dither:frame-port")) {
          window.removeEventListener("message", receive);
          resolve();
        }
      };
      window.addEventListener("message", receive);
    });
    shell.requestPort();
    await both;
    const control = ports.get("dither:port");
    const framePort = ports.get("dither:frame-port");
    if (control === undefined || framePort === undefined) {
      throw new Error("no ports");
    }

    let next = 1;
    const waiting = new Map<number, (message: Record<string, unknown>) => void>();
    const events: Record<string, unknown>[] = [];
    control.onmessage = (event: MessageEvent<string>) => {
      const message = JSON.parse(event.data) as Record<string, unknown>;
      if (typeof message["id"] === "number") {
        waiting.get(message["id"])?.(message);
      } else {
        events.push(message);
      }
    };
    const call = async (method: string, params: unknown): Promise<Record<string, unknown>> => {
      const id = next++;
      const answer = await new Promise<Record<string, unknown>>((resolve) => {
        waiting.set(id, resolve);
        control.postMessage(JSON.stringify({ id, method, params }));
      });
      if ("error" in answer) {
        throw new Error(`${method}: ${JSON.stringify(answer["error"])}`);
      }
      return answer["result"] as Record<string, unknown>;
    };

    // Frames, each kept until a test takes it. The channels keep no order, so frames are matched to
    // patches by revision.
    const frames: Frame[] = [];
    let arrived: (() => void) | null = null;
    framePort.onmessage = (event: MessageEvent<{ kind: string; header: Header; payload: Uint8Array }>) => {
      if (event.data.kind === "frame") {
        frames.push({ header: event.data.header, payload: event.data.payload });
        arrived?.();
      }
    };
    const until = async <T>(found: () => T | undefined, ms = 30_000): Promise<T> => {
      const deadline = performance.now() + ms;
      for (;;) {
        const value = found();
        if (value !== undefined) {
          return value;
        }
        if (performance.now() > deadline) {
          throw new Error("timed out");
        }
        await new Promise<void>((resolve) => {
          arrived = resolve;
          setTimeout(resolve, 50);
        });
      }
    };
    const frameOf = (rev: number): Promise<Frame> =>
      until(() => frames.find((f) => f.header.rev === rev && !f.header.partial));

    const hello = await call("engine/hello", { protocol: 2 });

    // A 1920×1080 photo stand-in: smooth gradients under a soft highlight.
    const encodeStart = performance.now();
    const canvas = new OffscreenCanvas(1920, 1080);
    const context = canvas.getContext("2d");
    if (context === null) {
      throw new Error("no canvas");
    }
    const gradient = context.createLinearGradient(0, 0, 1920, 1080);
    gradient.addColorStop(0, "#1d2b53");
    gradient.addColorStop(0.5, "#ff77a8");
    gradient.addColorStop(1, "#ffec27");
    context.fillStyle = gradient;
    context.fillRect(0, 0, 1920, 1080);
    const radial = context.createRadialGradient(960, 540, 10, 960, 540, 600);
    radial.addColorStop(0, "rgba(255,255,255,0.8)");
    radial.addColorStop(1, "rgba(0,0,0,0)");
    context.fillStyle = radial;
    context.fillRect(0, 0, 1920, 1080);
    const bytes = await (await canvas.convertToBlob({ type: "image/png" })).arrayBuffer();
    const encode = performance.now() - encodeStart;

    const uploadStart = performance.now();
    // Copied, not transferred: a MessagePortMain receives null for a message that transfers an ArrayBuffer.
    framePort.postMessage({ kind: "blob", id: "photo", bytes });
    const put = await call("asset/put", { id: "photo", kind: "image", name: "photo.png" });
    const upload = performance.now() - uploadStart;

    const project = {
      schema_version: 1,
      compositions: {
        main: {
          name: "Main",
          width: 1920,
          height: 1080,
          fps: [30, 1],
          duration: [10, 1],
          nodes: {
            image: { kind: "source.image", version: 1, params: { asset: { const: "photo" } } },
            dither: {
              kind: "halftone.dither",
              version: 1,
              params: { palette: { const: "1bit" }, algorithm: { const: "floyd-steinberg" } },
            },
          },
          edges: [{ from: { node: "image", port: "image" }, to: { node: "dither", port: "image" } }],
          outputs: [{ node: "dither", port: "indexed" }],
        },
      },
    };
    let rev = 1;
    await call("doc/set", { rev, project });
    const openStart = performance.now();
    await call("view/open", { view: 1, spec: { comp: "main" } });
    const firstFrame = await frameOf(rev);
    const first = {
      ms: performance.now() - openStart,
      size: firstFrame.header.size,
      format: firstFrame.header.format.type,
    };

    const set = (param: string, value: unknown) => ({
      op: "set_param",
      comp: "main",
      node: "dither",
      param,
      value: { const: value },
    });
    const patch = async (ops: unknown[]): Promise<Frame> => {
      rev += 1;
      const answer = await call("doc/patch", { rev, ops });
      if (answer["status"] !== "applied") {
        throw new Error(`patch refused: ${JSON.stringify(answer)}`);
      }
      return frameOf(rev);
    };

    // A visible change: a four-color palette.
    const before = firstFrame.header.format.colors ?? 0;
    const gameboy = await patch([set("palette", "gameboy")]);
    const visible = {
      before,
      after: gameboy.header.format.colors ?? 0,
      changed: gameboy.payload.some((v, i) => v !== firstFrame.payload[i]),
    };

    // Latency: each run changes the seed, so the dither runs again (the image node comes from the
    // cache) and the result is a new frame, while the look stays the same.
    const settings = [
      { name: "floyd-steinberg 1bit", palette: "1bit", algorithm: "floyd-steinberg", scale: 1 },
      { name: "bayer-8 gameboy", palette: "gameboy", algorithm: "bayer-8", scale: 1 },
      { name: "floyd-steinberg pico-8", palette: "pico-8", algorithm: "floyd-steinberg", scale: 1 },
      { name: "floyd-steinberg 1bit", palette: "1bit", algorithm: "floyd-steinberg", scale: 2 },
      { name: "bayer-8 gameboy", palette: "gameboy", algorithm: "bayer-8", scale: 2 },
      { name: "floyd-steinberg pico-8", palette: "pico-8", algorithm: "floyd-steinberg", scale: 2 },
    ];
    const cases: Case[] = [];
    let seed = 0;
    for (const { name, palette, algorithm, scale } of settings) {
      await patch([set("palette", palette), set("algorithm", algorithm), set("scale", scale)]);
      const latencies: number[] = [];
      const runs: Timing[][] = [];
      let last: Frame | null = null;
      for (let run = 0; run < 7; run++) {
        const start = performance.now();
        last = await patch([set("seed", ++seed)]);
        latencies.push(performance.now() - start);
        runs.push(last.header.timings);
      }
      if (last === null) {
        throw new Error("no runs");
      }
      const median = (values: number[]): number => [...values].sort((a, b) => a - b)[values.length >> 1] ?? 0;
      const total = (timings: Timing[]): number => timings.reduce((sum, t) => sum + t.ms, 0);
      const engine = median(runs.map(total));
      cases.push({
        name,
        width: last.header.size[0],
        height: last.header.size[1],
        scale: last.header.scale,
        colors: last.header.format.colors ?? 0,
        latency: median(latencies),
        engine,
        timings: runs.find((run) => total(run) === engine) ?? [],
        bytes: last.payload.byteLength,
      });
    }

    // A drag: patches sent without waiting coalesce, and the last one always shows.
    const dragFrom = frames.length;
    const patches = 8;
    const sent: Promise<Record<string, unknown>>[] = [];
    for (let i = 0; i < patches; i++) {
      rev += 1;
      sent.push(call("doc/patch", { rev, ops: [set("seed", ++seed)] }));
    }
    await Promise.all(sent);
    const last = await frameOf(rev);
    const coalesced = {
      patches,
      frames: frames.length - dragFrom,
      lastRev: last.header.rev,
      rev,
    };

    // A missing asset fails the view and blames the image node.
    rev += 1;
    const op = { op: "set_param", comp: "main", node: "image", param: "asset", value: { const: "missing" } };
    await call("doc/patch", { rev, ops: [op] });
    const failedEvent = await until(() =>
      events.find((e) => e["method"] === "view/failed" && (e["params"] as { rev: number }).rev === rev),
    );
    const failedParams = failedEvent["params"] as { node: unknown; error: { type: unknown } };
    const failed = { node: failedParams.node, type: failedParams.error.type };

    // A closed view gets no more frames.
    await call("view/close", { view: 1 });
    const closedFrom = frames.length;
    rev += 1;
    await call("doc/patch", { rev, ops: [{ ...op, value: { const: "photo" } }] });
    await new Promise((resolve) => setTimeout(resolve, 300));
    const cache = await call("cache/stats", {});

    return {
      protocol: hello["protocol"] as number,
      asset: put["image"] as Measured["asset"],
      encode,
      upload,
      first,
      visible,
      cases,
      coalesced,
      failed,
      closed: { frames: frames.length - closedFrom },
      cache,
    };
  });

  expect(measured.protocol).toBe(2);
  expect(measured.asset).toMatchObject({ width: 1920, height: 1080, format: "png" });
  expect(measured.first).toMatchObject({ size: [1920, 1080], format: "indexed8" });
  expect(measured.visible).toEqual({ before: 2, after: 4, changed: true });
  for (const c of measured.cases) {
    expect([c.width * c.scale, c.height * c.scale]).toEqual([1920, 1080]);
    expect(c.bytes).toBe(c.colors * 3 + c.width * c.height);
    expect(c.timings.find((t) => t.kind === "source.image")?.cached).toBe(true);
  }
  expect(measured.coalesced.lastRev).toBe(measured.coalesced.rev);
  expect(measured.coalesced.frames).toBeLessThanOrEqual(measured.coalesced.patches);
  expect(measured.failed).toEqual({ node: "image", type: "node" });
  expect(measured.closed.frames).toBe(0);

  const rows = measured.cases.map(
    (c) =>
      `${c.name.padEnd(24)} ${`${String(c.width)}×${String(c.height)}`.padEnd(10)} scale ${String(c.scale)} ` +
      `patch → frame ${c.latency.toFixed(1).padStart(6)} ms, nodes ${c.engine.toFixed(1).padStart(6)} ms, ` +
      `encode + transport ${(c.latency - c.engine).toFixed(1).padStart(5)} ms (${String(c.bytes)} bytes); ` +
      c.timings.map((t) => `${t.kind} ${t.cached ? "cached" : t.ms.toFixed(1)}`).join(", "),
  );
  console.log(
    [
      `png encode in page ${measured.encode.toFixed(1)} ms; upload + asset/put ${measured.upload.toFixed(1)} ms; ` +
        `view/open → first frame ${measured.first.ms.toFixed(1)} ms`,
      ...rows,
      `${String(measured.coalesced.patches)} back-to-back patches → ${String(measured.coalesced.frames)} frames, ` +
        `the last at rev ${String(measured.coalesced.lastRev)}`,
      `cache: ${JSON.stringify(measured.cache)}`,
    ].join("\n"),
  );
});
