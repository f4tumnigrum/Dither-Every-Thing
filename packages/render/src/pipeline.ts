import type { Block, RenderRequest, RenderResponse } from "./request";

export function renderText(text: string): readonly Block[] {
  return text
    .split(/\n[ \t]*\n/)
    .map((paragraph) => paragraph.trim())
    .filter((paragraph) => paragraph !== "")
    .map((paragraph) => ({ kind: "text", text: paragraph }));
}

export function handle(request: RenderRequest): RenderResponse {
  return { id: request.id, blocks: renderText(request.text) };
}
