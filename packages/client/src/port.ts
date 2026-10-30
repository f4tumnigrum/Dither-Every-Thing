import { MAX_MESSAGE_BYTES, MessageTooLarge, utf8Length, type Transport } from "./transport";

export type Dropped = "not_text" | "too_large";

export class PortTransport implements Transport {
  readonly #port: MessagePort;
  readonly #onDropped: (reason: Dropped) => void;
  readonly #messageHandlers = new Set<(text: string) => void>();
  readonly #closeHandlers = new Set<() => void>();
  #closed = false;

  constructor(port: MessagePort, onDropped: (reason: Dropped) => void = () => undefined) {
    this.#port = port;
    this.#onDropped = onDropped;
    port.addEventListener("message", this.#receive);
    port.addEventListener("close", this.#finish);
    port.start();
  }

  send(text: string): void {
    if (this.#closed) {
      return;
    }
    const bytes = utf8Length(text);
    if (bytes > MAX_MESSAGE_BYTES) {
      throw new MessageTooLarge(bytes);
    }
    this.#port.postMessage(text);
  }

  onMessage(handler: (text: string) => void): () => void {
    this.#messageHandlers.add(handler);
    return () => {
      this.#messageHandlers.delete(handler);
    };
  }

  onClose(handler: () => void): () => void {
    this.#closeHandlers.add(handler);
    return () => {
      this.#closeHandlers.delete(handler);
    };
  }

  close(): void {
    this.#port.close();
    this.#finish();
  }

  readonly #receive = (event: MessageEvent<unknown>): void => {
    const { data } = event;
    if (typeof data !== "string") {
      this.#onDropped("not_text");
      return;
    }
    if (utf8Length(data) > MAX_MESSAGE_BYTES) {
      this.#onDropped("too_large");
      return;
    }
    for (const handler of this.#messageHandlers) {
      handler(data);
    }
  };

  readonly #finish = (): void => {
    if (this.#closed) {
      return;
    }
    this.#closed = true;
    this.#port.removeEventListener("message", this.#receive);
    this.#port.removeEventListener("close", this.#finish);
    const handlers = [...this.#closeHandlers];
    this.#closeHandlers.clear();
    this.#messageHandlers.clear();
    for (const handler of handlers) {
      handler();
    }
  };
}
