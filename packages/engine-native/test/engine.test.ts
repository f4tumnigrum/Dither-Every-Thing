import { existsSync } from "node:fs";
import { describe, expect, test } from "vitest";
import { builtBinary, loadEngine, PROTOCOL, type NativeSession } from "../src/index.ts";
import { gradient } from "./png.ts";

interface Received {
  readonly messages: Record<string, unknown>[];
  readonly frames: { header: Record<string, unknown>; payload: Buffer }[];
}

// `npm run build:engine` builds the binary; `npm run check` does so before the tests.
describe.runIf(existsSync(builtBinary()))("the native engine", () => {
  const engine = loadEngine(builtBinary());

  function open(): {
    session: NativeSession;
    received: Received;
    call: (method: string, params?: unknown) => Promise<Record<string, unknown>>;
  } {
    const received: Received = { messages: [], frames: [] };
    const waiting = new Map<number, (message: Record<string, unknown>) => void>();
    const session = new engine.Session(
      (json) => {
        const message = JSON.parse(json) as Record<string, unknown>;
        received.messages.push(message);
        if (typeof message["id"] === "number") {
          waiting.get(message["id"])?.(message);
        }
      },
      (header, payload) => {
        received.frames.push({ header: JSON.parse(header) as Record<string, unknown>, payload });
      },
    );
    let next = 0;
    const call = (method: string, params?: unknown): Promise<Record<string, unknown>> => {
      const id = ++next;
      return new Promise((resolve) => {
        waiting.set(id, resolve);
        session.send(JSON.stringify({ id, method, params }));
      });
    };
    return { session, received, call };
  }

  test("describes itself", async () => {
    expect(engine.engineInfo().protocol).toBe(PROTOCOL);
    const { session, call } = open();
    expect(await call("engine/hello", { protocol: PROTOCOL })).toMatchObject({ result: { protocol: PROTOCOL } });
    expect(await call("engine/hello", { protocol: 1 })).toMatchObject({ error: { code: "bad_params" } });
    const list = (await call("registry/list")) as { result: { nodes: { kind: string }[] } };
    expect(list.result.nodes.map((n) => n.kind)).toContain("halftone.dither");
    session.close();
    expect(session.closed).toBe(true);
  });

  test("an image through a graph comes back as indexed frames", async () => {
    const { session, received, call } = open();
    session.putAsset("photo", gradient(64, 40));
    const put = await call("asset/put", { id: "photo", kind: "image", name: "photo.png" });
    expect(put).toMatchObject({ result: { image: { width: 64, height: 40, format: "png" } } });
    const project = {
      schema_version: 1,
      compositions: {
        main: {
          name: "Main",
          width: 64,
          height: 40,
          fps: [30, 1],
          duration: [1, 1],
          nodes: {
            image: { kind: "source.image", version: 1, params: { asset: { const: "photo" } } },
            dither: {
              kind: "halftone.dither",
              version: 1,
              params: { palette: { const: "gameboy" }, algorithm: { const: "bayer-4" }, scale: { const: 2 } },
            },
          },
          edges: [{ from: { node: "image", port: "image" }, to: { node: "dither", port: "image" } }],
          outputs: [{ node: "dither", port: "indexed" }],
        },
      },
    };
    expect(await call("doc/set", { rev: 1, project })).toMatchObject({ result: { status: "applied", rev: 1 } });
    await call("view/open", { view: 1, spec: { comp: "main" } });
    await expect.poll(() => received.frames.length).toBe(1);
    const frame = received.frames[0];
    expect(frame?.header).toMatchObject({
      view: 1,
      rev: 1,
      size: [32, 20],
      scale: 2,
      format: { type: "indexed8", colors: 4 },
    });
    expect(frame?.payload).toHaveLength(4 * 3 + 32 * 20);
    session.close();
  });
});
