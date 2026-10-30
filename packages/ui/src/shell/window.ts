export type Os = "mac" | "windows" | "linux" | "other";

export function osOf(platform: string): Os {
  switch (platform) {
    case "darwin":
      return "mac";
    case "win32":
      return "windows";
    case "linux":
      return "linux";
    default:
      return "other";
  }
}

export const titleBarHeight = 38;

export const windowSize = { width: 1200, height: 800, minWidth: 480, minHeight: 400 } as const;
