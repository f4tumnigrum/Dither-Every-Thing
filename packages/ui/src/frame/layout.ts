export const sidebarBounds = { min: 220, max: 420, initial: 280 } as const;

export interface Layout {
  readonly width: number;
  readonly open: boolean;
}

const key = "dither.layout";
const initial: Layout = { width: sidebarBounds.initial, open: true };

export function clampWidth(width: number): number {
  return Math.min(sidebarBounds.max, Math.max(sidebarBounds.min, Math.round(width)));
}

export function parseLayout(text: string | null): Layout {
  let value: unknown;
  try {
    value = JSON.parse(text ?? "null");
  } catch {
    return initial;
  }
  if (typeof value !== "object" || value === null) {
    return initial;
  }
  const width =
    "width" in value && typeof value.width === "number" && Number.isFinite(value.width)
      ? clampWidth(value.width)
      : initial.width;
  const open = "open" in value && typeof value.open === "boolean" ? value.open : initial.open;
  return { width, open };
}

export function loadLayout(): Layout {
  try {
    return parseLayout(window.localStorage.getItem(key));
  } catch {
    return initial;
  }
}

export function saveLayout(layout: Layout): void {
  try {
    window.localStorage.setItem(key, JSON.stringify(layout));
  } catch {
    return;
  }
}

export function splitterKey(key: string, width: number, large: boolean): number | "collapse" | null {
  const step = large ? 64 : 16;
  switch (key) {
    case "ArrowLeft":
      return clampWidth(width - step);
    case "ArrowRight":
      return clampWidth(width + step);
    case "Home":
      return sidebarBounds.min;
    case "End":
      return sidebarBounds.max;
    case "Enter":
      return "collapse";
    default:
      return null;
  }
}
