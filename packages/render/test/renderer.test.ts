import { expect, test } from "vitest";
import { handle } from "../src/pipeline";
import { Renderer, type RenderPort } from "../src/renderer";
import type { RenderRequest } from "../src/request";

class FakeWorker implements RenderPort {
  onmessage: RenderPort["onmessage"] = null;
  readonly requests: RenderRequest[] = [];

  postMessage(request: RenderRequest): void {
    this.requests.push(request);
  }

  answer(index: number): void {
    const request = this.requests[index];
    if (request !== undefined) {
      this.onmessage?.({ data: handle(request) });
    }
  }
}

test("a newer request for the same key supersedes the older one", async () => {
  const worker = new FakeWorker();
  const renderer = new Renderer(worker);
  const older = renderer.render({ itemId: "i1", version: 1 }, "old");
  const newer = renderer.render({ itemId: "i1", version: 1 }, "new");
  worker.answer(0);
  worker.answer(1);
  expect(await older).toBeNull();
  expect(await newer).toEqual([{ kind: "text", text: "new" }]);
});

test("different keys do not supersede each other", async () => {
  const worker = new FakeWorker();
  const renderer = new Renderer(worker);
  const first = renderer.render({ itemId: "i1", version: 1 }, "a");
  const second = renderer.render({ itemId: "i1", version: 2 }, "b");
  worker.answer(1);
  worker.answer(0);
  expect(await first).toEqual([{ kind: "text", text: "a" }]);
  expect(await second).toEqual([{ kind: "text", text: "b" }]);
});
