import {
  frameMessage,
  isEvent,
  PROTOCOL,
  type AssetKind,
  type AssetPutResult,
  type ErrorCode,
  type Event,
  type Events,
  type FrameMessage,
  type Method,
  type Methods,
} from "@dither/protocol";
import type { FramePort } from "./frames";
import type { Transport } from "./transport";

/** The two channels a window talks to the engine through. */
export interface EngineLink {
  readonly control: Transport;
  readonly frames: FramePort;
}

/** A request the engine refused, or one that never got an answer. */
export class EngineError extends Error {
  readonly code: ErrorCode;

  constructor(code: ErrorCode, message: string) {
    super(message);
    this.name = "EngineError";
    this.code = code;
  }
}

interface Pending {
  readonly method: Method;
  readonly resolve: (result: unknown) => void;
  readonly reject: (error: EngineError) => void;
}

function record(value: unknown): Readonly<Record<string, unknown>> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function errorOf(value: unknown): EngineError {
  const body = record(value);
  const code = body?.["code"];
  const message = body?.["message"];
  return new EngineError(
    code === "bad_message" ||
      code === "unknown_method" ||
      code === "bad_params" ||
      code === "failed" ||
      code === "engine_unavailable"
      ? code
      : "failed",
    typeof message === "string" ? message : "the engine refused the request",
  );
}

/**
 * The engine protocol over a window's two channels: typed requests and answers, events and frames.
 * `connect` says hello first, so a client exists only for an engine that speaks this protocol.
 */
export class EngineClient {
  readonly #link: EngineLink;
  readonly #pending = new Map<number, Pending>();
  readonly #events = new Map<Event, Set<(params: never) => void>>();
  readonly #frames = new Set<(frame: FrameMessage) => void>();
  readonly #closers = new Set<() => void>();
  readonly #stops: (() => void)[] = [];
  #next = 1;
  #closed = false;
  #version = "";

  private constructor(link: EngineLink) {
    this.#link = link;
    this.#stops.push(
      link.control.onMessage((text) => {
        this.#receive(text);
      }),
      link.control.onClose(() => {
        this.#finish();
      }),
      link.frames.onMessage((data) => {
        const frame = frameMessage(data);
        if (frame !== null) {
          for (const handler of [...this.#frames]) {
            handler(frame);
          }
        }
      }),
    );
  }

  /** Says hello over `link`. Rejects, and closes the link, when no engine answers within `timeout`. */
  static async connect(link: EngineLink, timeout = 5000): Promise<EngineClient> {
    const client = new EngineClient(link);
    let timer: ReturnType<typeof setTimeout> | undefined;
    const late = new Promise<never>((_, reject) => {
      timer = setTimeout(() => {
        reject(new EngineError("engine_unavailable", "the engine did not answer"));
      }, timeout);
    });
    try {
      const hello = await Promise.race([client.call("engine/hello", { protocol: PROTOCOL }), late]);
      client.#version = hello.version;
      return client;
    } catch (error) {
      client.close();
      throw error;
    } finally {
      clearTimeout(timer);
    }
  }

  /** The engine's version, from its hello. */
  get version(): string {
    return this.#version;
  }

  get closed(): boolean {
    return this.#closed;
  }

  call<M extends Method>(method: M, params: Methods[M]["params"]): Promise<Methods[M]["result"]> {
    if (this.#closed) {
      return Promise.reject(new EngineError("engine_unavailable", "the engine connection is closed"));
    }
    const id = this.#next++;
    return new Promise((resolve, reject) => {
      this.#pending.set(id, { method, resolve: resolve as (result: unknown) => void, reject });
      try {
        this.#link.control.send(JSON.stringify({ id, method, params }));
      } catch (error) {
        this.#pending.delete(id);
        reject(new EngineError("bad_message", error instanceof Error ? error.message : String(error)));
      }
    });
  }

  on<E extends Event>(event: E, handler: (params: Events[E]) => void): () => void {
    let handlers = this.#events.get(event);
    if (handlers === undefined) {
      handlers = new Set();
      this.#events.set(event, handlers);
    }
    const stored = handler as (params: never) => void;
    handlers.add(stored);
    return () => {
      handlers.delete(stored);
    };
  }

  onFrame(handler: (frame: FrameMessage) => void): () => void {
    this.#frames.add(handler);
    return () => {
      this.#frames.delete(handler);
    };
  }

  /** Runs `handler` once the connection is gone, whichever side closed it. */
  onClose(handler: () => void): () => void {
    if (this.#closed) {
      handler();
      return () => undefined;
    }
    this.#closers.add(handler);
    return () => {
      this.#closers.delete(handler);
    };
  }

  /** Sends `bytes` on the frame channel, then registers them as asset `id`. */
  putAsset(id: string, kind: AssetKind, name: string, bytes: ArrayBuffer): Promise<AssetPutResult> {
    if (this.#closed) {
      return Promise.reject(new EngineError("engine_unavailable", "the engine connection is closed"));
    }
    this.#link.frames.postMessage({ kind: "blob", id, bytes });
    return this.call("asset/put", { id, kind, name });
  }

  close(): void {
    if (this.#closed) {
      return;
    }
    this.#link.control.close();
    this.#link.frames.close();
    this.#finish();
  }

  #receive(text: string): void {
    let message: Readonly<Record<string, unknown>> | null;
    try {
      message = record(JSON.parse(text));
    } catch {
      return;
    }
    if (message === null) {
      return;
    }
    const id = message["id"];
    if (typeof id === "number") {
      const pending = this.#pending.get(id);
      if (pending === undefined) {
        return;
      }
      this.#pending.delete(id);
      if ("error" in message) {
        pending.reject(errorOf(message["error"]));
      } else {
        pending.resolve(message["result"] ?? null);
      }
      return;
    }
    const method = message["method"];
    if (isEvent(method)) {
      for (const handler of [...(this.#events.get(method) ?? [])]) {
        (handler as (params: unknown) => void)(message["params"]);
      }
    }
  }

  #finish(): void {
    if (this.#closed) {
      return;
    }
    this.#closed = true;
    for (const stop of this.#stops) {
      stop();
    }
    const pending = [...this.#pending.values()];
    this.#pending.clear();
    for (const { method, reject } of pending) {
      reject(new EngineError("engine_unavailable", `${method}: the engine connection closed`));
    }
    const closers = [...this.#closers];
    this.#closers.clear();
    this.#events.clear();
    this.#frames.clear();
    for (const closer of closers) {
      closer();
    }
  }
}
