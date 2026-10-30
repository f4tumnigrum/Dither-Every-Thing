import type { Block, RenderKey, RenderRequest, RenderResponse } from "./request";

export interface RenderPort {
  postMessage(request: RenderRequest): void;
  onmessage: ((event: { readonly data: RenderResponse }) => void) | null;
}

interface Waiting {
  readonly key: string;
  readonly resolve: (blocks: readonly Block[] | null) => void;
}

export class Renderer {
  readonly #port: RenderPort;
  readonly #latest = new Map<string, number>();
  readonly #waiting = new Map<number, Waiting>();
  #next = 1;

  constructor(port: RenderPort) {
    this.#port = port;
    port.onmessage = (event) => {
      this.#settle(event.data);
    };
  }

  render(key: RenderKey, text: string): Promise<readonly Block[] | null> {
    const id = this.#next++;
    const name = `${key.itemId}\u0000${String(key.version)}`;
    const previous = this.#latest.get(name);
    if (previous !== undefined) {
      this.#waiting.get(previous)?.resolve(null);
      this.#waiting.delete(previous);
    }
    this.#latest.set(name, id);
    return new Promise((resolve) => {
      this.#waiting.set(id, { key: name, resolve });
      this.#port.postMessage({ id, key, text });
    });
  }

  #settle(response: RenderResponse): void {
    const waiting = this.#waiting.get(response.id);
    if (waiting === undefined) {
      return;
    }
    this.#waiting.delete(response.id);
    if (this.#latest.get(waiting.key) === response.id) {
      this.#latest.delete(waiting.key);
    }
    waiting.resolve(response.blocks);
  }
}
