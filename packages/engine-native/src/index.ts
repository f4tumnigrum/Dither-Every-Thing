import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

/** Mirrors `crates/dither-node`, which takes it from the Rust protocol. Bump both together. */
export const PROTOCOL = 2;

export interface EngineInfo {
  readonly version: string;
  readonly protocol: number;
}

/**
 * One window's session with the engine, which every session in the process shares. Nothing here
 * waits: messages queue for the session's thread, and what it sends comes back through the
 * callbacks given to the constructor, on this thread, in order.
 */
export interface NativeSession {
  /** Queues a control request (JSON text). The answer comes through `onEvent`. */
  send(json: string): void;
  /** Queues the bytes of asset `id`, which an `asset/put` request names. They are copied. */
  putAsset(id: string, bytes: Uint8Array): void;
  /** Ends the session and releases the callbacks. Later calls do nothing. */
  close(): void;
  readonly closed: boolean;
}

export type EventCallback = (json: string) => void;
/** A frame: its header as JSON text and its payload. */
export type FrameCallback = (header: string, payload: Buffer) => void;

export interface Engine {
  engineInfo(): EngineInfo;
  readonly Session: new (onEvent: EventCallback, onFrame: FrameCallback) => NativeSession;
}

/** The binary's file name for this platform, such as `dither.darwin-arm64.node`. */
export function binaryName(platform: string = process.platform, arch: string = process.arch): string {
  return `dither.${platform}-${arch}.node`;
}

/** Where `npm run build:engine` leaves the binary, next to this package. Only for tools and tests:
 * a bundled host must be told where the binary is. */
export function builtBinary(): string {
  return path.join(path.dirname(fileURLToPath(import.meta.url)), "..", binaryName());
}

/** Loads the engine binary at `file` and checks that it speaks this protocol. */
export function loadEngine(file: string): Engine {
  const engine = createRequire(file)(file) as Engine;
  const { protocol } = engine.engineInfo();
  if (protocol !== PROTOCOL) {
    throw new Error(`engine speaks protocol ${String(protocol)}, expected ${String(PROTOCOL)}`);
  }
  return engine;
}
