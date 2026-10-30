import type { Engine, EventCallback, FrameCallback, NativeSession } from "@dither/engine-native";
import { PROTOCOL, type FrameHeader } from "@dither/protocol";
import { expect, test, vi } from "vitest";
import { Session, type Port } from "../src/engine/session";

class FakePort implements Port {
  readonly sent: unknown[] = [];
  #message: ((data: unknown) => void) | null = null;
  #close: (() => void)[] = [];
  closed = false;

  postMessage(message: unknown): void {
    this.sent.push(message);
  }
  onMessage(listener: (data: unknown) => void): void {
    this.#message = listener;
  }
  onClose(listener: () => void): void {
    this.#close.push(listener);
  }
  close(): void {
    this.closed = true;
    for (const listener of this.#close) {
      listener();
    }
  }
  receive(data: unknown): void {
    this.#message?.(data);
  }
}

/** Stands in for the native session: records what it is given and lets a test speak for it. */
class FakeNative implements NativeSession {
  readonly requests: string[] = [];
  readonly assets: { id: string; bytes: Uint8Array }[] = [];
  closed = false;
  readonly event: EventCallback;
  readonly frame: FrameCallback;

  constructor(event: EventCallback, frame: FrameCallback) {
    this.event = event;
    this.frame = frame;
  }
  send(json: string): void {
    this.requests.push(json);
  }
  putAsset(id: string, bytes: Uint8Array): void {
    this.assets.push({ id, bytes });
  }
  close(): void {
    this.closed = true;
  }
}

function setUp() {
  const natives: FakeNative[] = [];
  const engine: Engine = {
    engineInfo: () => ({ version: "0.0.0", protocol: PROTOCOL }),
    Session: class extends FakeNative {
      constructor(event: EventCallback, frame: FrameCallback) {
        super(event, frame);
        natives.push(this);
      }
    },
  };
  const control = new FakePort();
  const frames = new FakePort();
  const session = new Session(engine, { control, frames });
  const native = natives[0];
  if (native === undefined) {
    throw new Error("no native session");
  }
  return { control, frames, session, native };
}

const header: FrameHeader = {
  view: 1,
  generation: 4,
  rev: 2,
  time: [0, 1],
  target: { node: "dither", port: "indexed" },
  format: { type: "indexed8", colors: 2 },
  size: [4, 2],
  scale: 2,
  partial: false,
  approximate: false,
  timings: [{ node: "dither", kind: "halftone.dither", ms: 1.5, cached: false }],
};
const payload = Buffer.from([0, 0, 0, 255, 255, 255, 0, 1, 0, 1, 1, 0, 1, 0]);

test("requests go to the engine as they came", () => {
  const { control, native } = setUp();
  const hello = JSON.stringify({ id: 1, method: "engine/hello", params: { protocol: PROTOCOL } });
  const patch = JSON.stringify({
    id: 2,
    method: "doc/patch",
    params: {
      rev: 3,
      ops: [{ op: "set_param", comp: "main", node: "d", param: "scale", value: { const: 2 } }],
    },
  });
  control.receive(hello);
  control.receive(patch);
  control.receive(JSON.stringify({ id: 3, method: "cache/stats" }));
  expect(native.requests).toEqual([hello, patch, JSON.stringify({ id: 3, method: "cache/stats" })]);
  expect(control.sent).toHaveLength(0);
});

test("bad envelopes are answered here, and what cannot be answered is dropped", () => {
  const { control, native } = setUp();
  control.receive(JSON.stringify({ id: 1, method: "view/render", params: {} }));
  control.receive(JSON.stringify({ id: 2, method: "doc/set", params: [1] }));
  control.receive(JSON.stringify({ id: 3, method: "cache/stats", extra: true }));
  control.receive(JSON.stringify({ id: 4 }));
  control.receive(JSON.stringify({ id: -1, method: "cache/stats" }));
  control.receive(JSON.stringify({ method: "cache/stats" }));
  control.receive("{not json");
  control.receive(42);
  expect(native.requests).toHaveLength(0);
  const answers = control.sent.map((m) => JSON.parse(m as string) as Record<string, unknown>);
  expect(answers).toEqual([
    { id: 1, error: { code: "unknown_method", message: 'no method "view/render"' } },
    { id: 2, error: { code: "bad_params", message: "doc/set: params must be an object" } },
    { id: 3, error: { code: "bad_message", message: 'unknown field "extra"' } },
    { id: 4, error: { code: "bad_message", message: "a request needs a method" } },
  ]);
});

test("asset bytes go to the engine under their id", () => {
  const { frames, native } = setUp();
  frames.receive({ kind: "blob", id: "photo", bytes: new Uint8Array([1, 2, 3]).buffer });
  frames.receive({ kind: "blob", id: "", bytes: new ArrayBuffer(1) });
  frames.receive({ kind: "blob", id: "x".repeat(257), bytes: new ArrayBuffer(1) });
  frames.receive({ kind: "blob", id: "view", bytes: new Uint8Array(3) });
  frames.receive({ kind: "blob", blob: 1, bytes: new ArrayBuffer(1) });
  frames.receive("text");
  expect(native.assets).toEqual([{ id: "photo", bytes: new Uint8Array([1, 2, 3]) }]);
});

test("answers and events go back to the window as the engine wrote them", () => {
  const { control, native } = setUp();
  const answer = JSON.stringify({ id: 1, result: { protocol: PROTOCOL, version: "0.0.0" } });
  const failed = JSON.stringify({ method: "view/failed", params: { view: 1, node: "dither", message: "boom" } });
  const logged = JSON.stringify({ method: "engine/log", params: { level: "warn", message: "careful" } });
  const write = vi.spyOn(process.stderr, "write").mockImplementation(() => true);
  try {
    native.event(answer);
    native.event(failed);
    native.event(logged);
    expect(write).toHaveBeenCalledWith(expect.stringContaining("warn engine: careful"));
  } finally {
    write.mockRestore();
  }
  expect(control.sent).toEqual([answer, failed, logged]);
});

test("frames go out with a header and a payload that fits it", () => {
  const { frames, native } = setUp();
  native.frame(JSON.stringify(header), payload);
  expect(frames.sent).toHaveLength(1);
  const sent = frames.sent[0] as { kind: string; header: FrameHeader; payload: Uint8Array };
  expect(sent.kind).toBe("frame");
  expect(sent.header).toEqual(header);
  expect([...sent.payload]).toEqual([...payload]);
  // A view of a larger buffer goes out as a copy of just its bytes.
  const pooled = Buffer.alloc(64);
  payload.copy(pooled, 10);
  native.frame(JSON.stringify(header), pooled.subarray(10, 10 + payload.length));
  const copied = frames.sent[1] as { payload: Uint8Array };
  expect(copied.payload.buffer.byteLength).toBe(payload.length);
});

test("frames whose payload does not fit their header are dropped", () => {
  const { frames, native } = setUp();
  const write = vi.spyOn(process.stderr, "write").mockImplementation(() => true);
  try {
    native.frame(JSON.stringify(header), payload.subarray(1));
    native.frame(JSON.stringify({ ...header, format: { type: "indexed8", colors: 0 } }), payload);
    native.frame(JSON.stringify({ ...header, view: -1 }), payload);
    native.frame(JSON.stringify({ ...header, format: { type: "rgba8" } }), payload);
  } finally {
    write.mockRestore();
  }
  expect(frames.sent).toHaveLength(0);
  const rgba = { ...header, format: { type: "rgba8" }, size: [2, 1] };
  native.frame(JSON.stringify(rgba), Buffer.alloc(8));
  const signal = { ...header, format: { type: "signal", value: { scalar: 0.5 } }, size: [0, 0] };
  native.frame(JSON.stringify(signal), Buffer.alloc(0));
  expect(frames.sent).toHaveLength(2);
});

test("closing either port ends the session and the native one with it", () => {
  const { control, frames, session, native } = setUp();
  frames.close();
  expect(session.closed).toBe(true);
  expect(native.closed).toBe(true);
  control.receive(JSON.stringify({ id: 99, method: "engine/hello", params: { protocol: PROTOCOL } }));
  frames.receive({ kind: "blob", id: "a", bytes: new ArrayBuffer(1) });
  native.event(JSON.stringify({ id: 1, result: null }));
  native.frame(JSON.stringify(header), payload);
  expect(native.requests).toHaveLength(0);
  expect(native.assets).toHaveLength(0);
  expect(control.sent).toHaveLength(0);
  expect(frames.sent).toHaveLength(0);
});

test("closing the session closes both ports", () => {
  const { control, frames, session, native } = setUp();
  session.close();
  expect([control.closed, frames.closed, native.closed]).toEqual([true, true, true]);
  session.close();
});
