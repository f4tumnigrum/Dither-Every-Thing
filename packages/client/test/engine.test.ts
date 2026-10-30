import { PROTOCOL, type FrameMessage } from "@dither/protocol";
import { expect, test } from "vitest";
import { EngineClient, EngineError, type EngineLink } from "../src/engine";
import { PortFrames } from "../src/frames";
import { PortTransport } from "../src/port";

interface Fake {
  readonly link: EngineLink;
  /** What the client sent on control, parsed. */
  readonly requests: Record<string, unknown>[];
  /** What the client sent on the frame channel. */
  readonly blobs: unknown[];
  readonly reply: (text: string) => void;
  readonly frame: (message: unknown) => void;
  readonly close: () => void;
}

/** An engine end that answers hello and echoes every other request's params as its result. */
function fake(
  answer: (request: Record<string, unknown>) => unknown = (request) => ({
    id: request["id"],
    result: request["params"],
  }),
): Fake {
  const control = new MessageChannel();
  const frames = new MessageChannel();
  const requests: Record<string, unknown>[] = [];
  const blobs: unknown[] = [];
  control.port2.addEventListener("message", (event: MessageEvent<string>) => {
    const request = JSON.parse(event.data) as Record<string, unknown>;
    requests.push(request);
    const reply =
      request["method"] === "engine/hello"
        ? { id: request["id"], result: { protocol: PROTOCOL, version: "9.9.9" } }
        : answer(request);
    if (reply !== undefined) {
      control.port2.postMessage(JSON.stringify(reply));
    }
  });
  control.port2.start();
  frames.port2.addEventListener("message", (event: MessageEvent<unknown>) => {
    blobs.push(event.data);
  });
  frames.port2.start();
  return {
    link: { control: new PortTransport(control.port1), frames: new PortFrames(frames.port1) },
    requests,
    blobs,
    reply: (text) => {
      control.port2.postMessage(text);
    },
    frame: (message) => {
      frames.port2.postMessage(message);
    },
    close: () => {
      control.port2.close();
      frames.port2.close();
    },
  };
}

test("connecting says hello with this protocol and keeps the engine's version", async () => {
  const engine = fake();
  const client = await EngineClient.connect(engine.link);
  expect(engine.requests[0]).toMatchObject({ method: "engine/hello", params: { protocol: PROTOCOL } });
  expect(client.version).toBe("9.9.9");
  client.close();
  engine.close();
});

test("answers resolve their requests and errors reject them with the engine's code", async () => {
  const engine = fake((request) =>
    request["method"] === "view/close"
      ? { id: request["id"], error: { code: "bad_params", message: "no view 7" } }
      : { id: request["id"], result: null },
  );
  const client = await EngineClient.connect(engine.link);
  await expect(client.call("view/open", { view: 1, spec: { comp: "main" } })).resolves.toBeNull();
  const refused = client.call("view/close", { view: 7 });
  await expect(refused).rejects.toBeInstanceOf(EngineError);
  await expect(refused).rejects.toMatchObject({ code: "bad_params", message: "no view 7" });
  client.close();
  engine.close();
});

test("events reach their handlers and frames that fit their header reach frame handlers", async () => {
  const engine = fake();
  const client = await EngineClient.connect(engine.link);
  const logged = new Promise((resolve) => {
    client.on("engine/log", resolve);
  });
  const framed = new Promise<FrameMessage>((resolve) => {
    client.onFrame(resolve);
  });
  engine.reply(JSON.stringify({ method: "engine/log", params: { level: "info", message: "hi" } }));
  const header = {
    view: 1,
    generation: 1,
    rev: 3,
    time: [0, 1],
    target: { node: "d", port: "indexed" },
    format: { type: "gray8" },
    size: [2, 1],
    scale: 1,
    partial: false,
    approximate: false,
    timings: [],
  };
  engine.frame({ kind: "frame", header, payload: new Uint8Array(3) });
  engine.frame({ kind: "frame", header, payload: new Uint8Array(2) });
  expect(await logged).toEqual({ level: "info", message: "hi" });
  const frame = await framed;
  expect(frame.payload.byteLength).toBe(2);
  expect(frame.header.rev).toBe(3);
  client.close();
  engine.close();
});

test("an asset's bytes go on the frame channel before its put", async () => {
  const engine = fake();
  const client = await EngineClient.connect(engine.link);
  const bytes = new Uint8Array([1, 2, 3]).buffer;
  await client.putAsset("photo", "image", "photo.png", bytes);
  expect(engine.blobs).toHaveLength(1);
  expect(engine.blobs[0]).toMatchObject({ kind: "blob", id: "photo" });
  expect(engine.requests.at(-1)).toMatchObject({
    method: "asset/put",
    params: { id: "photo", kind: "image", name: "photo.png" },
  });
  client.close();
  engine.close();
});

test("closing rejects what is still waiting and runs the close handlers once", async () => {
  const engine = fake(() => undefined);
  const client = await EngineClient.connect(engine.link);
  let closed = 0;
  client.onClose(() => {
    closed++;
  });
  const waiting = client.call("cache/stats", {});
  client.close();
  client.close();
  await expect(waiting).rejects.toMatchObject({ code: "engine_unavailable" });
  expect(closed).toBe(1);
  expect(client.closed).toBe(true);
  await expect(client.call("cache/stats", {})).rejects.toMatchObject({ code: "engine_unavailable" });
  engine.close();
});

test("an engine that never answers hello fails the connection", async () => {
  const control = new MessageChannel();
  const frames = new MessageChannel();
  const link = { control: new PortTransport(control.port1), frames: new PortFrames(frames.port1) };
  await expect(EngineClient.connect(link, 20)).rejects.toMatchObject({ code: "engine_unavailable" });
  control.port2.close();
  frames.port2.close();
});
