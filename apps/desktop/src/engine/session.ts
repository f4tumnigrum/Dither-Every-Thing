import {
  blobMessage,
  frameMessage,
  isId,
  requestProblem,
  type ErrorCode,
  type FrameHeader,
  type FrameMessage,
  type LogEvent,
} from "@dither/protocol";
import type { Engine, NativeSession } from "@dither/engine-native";
import { checkMessage } from "../main/connection/check";
import { log } from "../main/log";

/** The two ends a window talks to the engine through. */
export interface Ends {
  /** JSON text both ways. */
  readonly control: Port;
  /** Asset bytes in, frames out. */
  readonly frames: Port;
}

/** What the session needs of a MessagePortMain, so tests can stand in for it. */
export interface Port {
  postMessage(message: unknown): void;
  onMessage(listener: (data: unknown) => void): void;
  onClose(listener: () => void): void;
  close(): void;
}

/**
 * `bytes` over a buffer of their own: cloning a view clones its whole buffer, and Node may hand out
 * Buffers that share a pool. (`Buffer#slice` does not copy, so this copies with `new Uint8Array`.)
 */
function owned(bytes: Uint8Array): Uint8Array {
  return bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength ? bytes : new Uint8Array(bytes);
}

/** How an `engine/log` event begins; the engine writes keys in order. */
const logPrefix = '{"method":"engine/log"';

/**
 * One window's conversation with the engine. Requests are checked here, then the native session
 * checks their parameters strictly and answers them; its events, answers and frames go straight
 * back to the window. Everything goes when either port closes.
 */
export class Session {
  readonly #native: NativeSession;
  readonly #ends: Ends;
  #closed = false;

  constructor(engine: Engine, ends: Ends) {
    this.#ends = ends;
    this.#native = new engine.Session(this.#event, this.#frame);
    ends.control.onMessage((data) => {
      this.#request(data);
    });
    ends.frames.onMessage((data) => {
      this.#blob(data);
    });
    ends.control.onClose(this.#close);
    ends.frames.onClose(this.#close);
  }

  get closed(): boolean {
    return this.#closed;
  }

  /** Ends the session and closes both ports. */
  close(): void {
    this.#close();
    this.#ends.control.close();
    this.#ends.frames.close();
  }

  readonly #close = (): void => {
    if (this.#closed) {
      return;
    }
    this.#closed = true;
    this.#native.close();
  };

  #refuse(id: unknown, code: ErrorCode, message: string): void {
    if (isId(id)) {
      this.#ends.control.postMessage(JSON.stringify({ id, error: { code, message } }));
    }
  }

  #request(data: unknown): void {
    if (this.#closed) {
      return;
    }
    const problem = checkMessage(data);
    if (problem !== null) {
      log("warn", `engine: dropped a message (${problem})`);
      return;
    }
    const text = data as string;
    const message = JSON.parse(text) as Record<string, unknown>;
    const refused = requestProblem(message);
    if (refused !== null) {
      this.#refuse(message["id"], refused.code, refused.message);
      return;
    }
    this.#native.send(text);
  }

  #blob(data: unknown): void {
    if (this.#closed) {
      return;
    }
    const blob = blobMessage(data);
    if (blob === null) {
      log("warn", "engine: dropped a frame-channel message that is not a blob");
      return;
    }
    this.#native.putAsset(blob.id, new Uint8Array(blob.bytes));
  }

  readonly #event = (json: string): void => {
    if (this.#closed) {
      return;
    }
    if (json.startsWith(logPrefix)) {
      const { params } = JSON.parse(json) as { params: LogEvent };
      if (params.level === "warn" || params.level === "error") {
        log(params.level, `engine: ${params.message}`);
      }
    }
    this.#ends.control.postMessage(json);
  };

  readonly #frame = (header: string, payload: Buffer): void => {
    if (this.#closed) {
      return;
    }
    const candidate = { kind: "frame", header: JSON.parse(header) as FrameHeader, payload: owned(payload) };
    const message: FrameMessage | null = frameMessage(candidate);
    if (message === null) {
      log("error", `engine: dropped a malformed frame ${header.slice(0, 200)}`);
      return;
    }
    this.#ends.frames.postMessage(message);
  };
}
