import path from "node:path";
import type { WallpaperImage } from "@dither/ui/shell";

const types = new Map([
  [".html", "text/html; charset=utf-8"],
  [".js", "text/javascript; charset=utf-8"],
  [".css", "text/css; charset=utf-8"],
  [".json", "application/json"],
  [".svg", "image/svg+xml"],
  [".png", "image/png"],
  [".jpg", "image/jpeg"],
  [".woff2", "font/woff2"],
]);

export function assetPath(root: string, url: URL): string | null {
  if (url.protocol !== "app:" || url.host !== "dither") {
    return null;
  }
  let pathname: string;
  try {
    pathname = decodeURIComponent(url.pathname);
  } catch {
    return null;
  }
  const base = path.resolve(root);
  const file = path.resolve(base, `.${pathname}`);
  if (file !== base && !file.startsWith(base + path.sep)) {
    return null;
  }
  return path.extname(file) === "" ? path.join(base, "index.html") : file;
}

export function contentType(file: string): string {
  return types.get(path.extname(file)) ?? "application/octet-stream";
}

const wallpaperFile = /^\/wallpapers\/([0-9a-f-]{36})(\.thumb)?\.(jpg|png)$/;

export function wallpaperPath(dir: string, url: URL, library: readonly WallpaperImage[]): string | null {
  if (url.protocol !== "app:" || url.host !== "dither" || url.search !== "") {
    return null;
  }
  const [, id, thumb = "", format] = wallpaperFile.exec(url.pathname) ?? [];
  const image = library.find((known) => known.id === id && known.format === format);
  return image === undefined ? null : path.join(dir, `${image.id}${thumb}.${image.format}`);
}
