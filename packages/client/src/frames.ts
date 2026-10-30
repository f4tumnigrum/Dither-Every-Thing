import type { BlobMessage } from "@dither/protocol";

/**
 * The frame channel of a window: asset bytes go to the engine, frames come back. Unlike the
 * control channel it carries structured-cloned objects, never JSON.
 */
export interface FramePort {
  postMessage(message: BlobMessage): void;
  onMessage(handler: (data: unknown) => void): () => void;
  close(): void;
}

/** A frame channel over a `MessagePort`. */
export class PortFrames implements FramePort {
  readonly #port: MessagePort;
  readonly #handlers = new Set<(data: unknown) => void>();

  constructor(port: MessagePort) {
    this.#port = port;
    port.addEventListener("message", this.#receive);
    port.start();
  }

  postMessage(message: BlobMessage): void {
    this.#port.postMessage(message);
  }

  onMessage(handler: (data: unknown) => void): () => void {
    this.#handlers.add(handler);
    return () => {
      this.#handlers.delete(handler);
    };
  }

  close(): void {
    this.#port.removeEventListener("message", this.#receive);
    this.#handlers.clear();
    this.#port.close();
  }

  readonly #receive = (event: MessageEvent<unknown>): void => {
    for (const handler of this.#handlers) {
      handler(event.data);
    }
  };
}
