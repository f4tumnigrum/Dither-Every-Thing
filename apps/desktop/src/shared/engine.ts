/** What main tells the engine host. A `connect` carries a window's control and frame ports. */
export type EngineMessage =
  { readonly type: "connect"; readonly window: number } | { readonly type: "disconnect"; readonly window: number };

/** What the engine host tells main once it has tried to load the engine. */
export type HostMessage =
  | { readonly type: "ready"; readonly version: string; readonly protocol: number }
  | { readonly type: "failed"; readonly reason: string };

function fields(data: unknown): Readonly<Record<string, unknown>> {
  return typeof data === "object" && data !== null ? (data as Record<string, unknown>) : {};
}

export function engineMessage(data: unknown): EngineMessage | null {
  const { type, window } = fields(data);
  if (typeof window !== "number" || !Number.isInteger(window)) {
    return null;
  }
  return type === "connect" || type === "disconnect" ? { type, window } : null;
}

export function hostMessage(data: unknown): HostMessage | null {
  const { type, version, protocol, reason } = fields(data);
  if (type === "ready" && typeof version === "string" && typeof protocol === "number") {
    return { type, version, protocol };
  }
  if (type === "failed" && typeof reason === "string") {
    return { type, reason };
  }
  return null;
}
