const schemes = new Set(["https:", "http:", "mailto:"]);

export function externalUrl(value: unknown): string | null {
  if (typeof value !== "string") {
    return null;
  }
  const url = URL.parse(value);
  return url !== null && schemes.has(url.protocol) ? url.href : null;
}

export const maxCopiedText = 262_144;

export function copiedText(value: unknown): string | null {
  return typeof value === "string" && value.length <= maxCopiedText ? value : null;
}

export function attentionCount(value: unknown): number | null {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0 ? value : null;
}

export interface Source {
  readonly name: string;
  readonly bytes: Uint8Array;
}

const maxSources = 24;

export function wallpaperSources(value: unknown): Source[] {
  const listed: unknown[] = Array.isArray(value) ? value.slice(0, maxSources) : [];
  return listed.flatMap((item): Source[] => {
    if (typeof item !== "object" || item === null || !("name" in item) || !("bytes" in item)) {
      return [];
    }
    const { name, bytes } = item;
    if (typeof name !== "string" || name.length > 255) {
      return [];
    }
    if (bytes instanceof Uint8Array) {
      return [{ name, bytes }];
    }
    return bytes instanceof ArrayBuffer ? [{ name, bytes: new Uint8Array(bytes) }] : [];
  });
}
