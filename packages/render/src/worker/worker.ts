import { handle } from "../pipeline";
import type { RenderRequest } from "../request";

self.addEventListener("message", (event: MessageEvent<RenderRequest>) => {
  self.postMessage(handle(event.data));
});
