import path from "node:path";
import { expect, test } from "vitest";
import type { WallpaperImage } from "@dither/ui/shell";
import { assetPath, contentType, wallpaperPath } from "../src/main/content/assets";

const root = path.resolve("/srv/app/renderer");

test("app pages map into the renderer directory", () => {
  expect(assetPath(root, new URL("app://dither/"))).toBe(path.join(root, "index.html"));
  expect(assetPath(root, new URL("app://dither/assets/index-1.js"))).toBe(path.join(root, "assets", "index-1.js"));
});

test("views without a file extension load the page", () => {
  expect(assetPath(root, new URL("app://dither/settings/appearance"))).toBe(path.join(root, "index.html"));
});

test("nothing outside the renderer directory is served", () => {
  for (const tricky of ["app://dither/../secret", "app://dither/%2e%2e/%2e%2e/etc/passwd", "app://dither/a/../../b"]) {
    expect(assetPath(root, new URL(tricky))?.startsWith(root + path.sep), tricky).toBe(true);
  }
  expect(assetPath(root, new URL("app://dither/a%2f..%2f..%2fx"))).toBeNull();
  expect(assetPath(root, new URL("app://dither/..%2f..%2fetc%2fpasswd"))).toBeNull();
  expect(assetPath(root, new URL("app://dither/%E0%A4%A"))).toBeNull();
  expect(assetPath(root, new URL("app://other/index.html"))).toBeNull();
  expect(assetPath(root, new URL("https://dither/index.html"))).toBeNull();
});

test("content types follow the extension", () => {
  expect(contentType("a/index.html")).toBe("text/html; charset=utf-8");
  expect(contentType("a/x.js")).toBe("text/javascript; charset=utf-8");
  expect(contentType("a/x.bin")).toBe("application/octet-stream");
});

test("wallpapers are served only for images in the library", () => {
  const dir = path.resolve("/data/dither/wallpapers");
  const library: WallpaperImage[] = [
    {
      id: "0b9a1c52-5f0e-4d1a-9a37-2f3b8f0d6a11",
      name: "Dunes",
      format: "jpg",
      width: 3840,
      height: 2400,
      checksum: "a".repeat(64),
    },
  ];
  const served = (url: string): string | null => wallpaperPath(dir, new URL(url), library);
  expect(served("app://dither/wallpapers/0b9a1c52-5f0e-4d1a-9a37-2f3b8f0d6a11.jpg")).toBe(
    path.join(dir, "0b9a1c52-5f0e-4d1a-9a37-2f3b8f0d6a11.jpg"),
  );
  expect(served("app://dither/wallpapers/0b9a1c52-5f0e-4d1a-9a37-2f3b8f0d6a11.thumb.jpg")).toBe(
    path.join(dir, "0b9a1c52-5f0e-4d1a-9a37-2f3b8f0d6a11.thumb.jpg"),
  );
  for (const refused of [
    "app://dither/wallpapers/0b9a1c52-5f0e-4d1a-9a37-2f3b8f0d6a11.png",
    "app://dither/wallpapers/4f1c2d3e-0000-4000-8000-000000000000.jpg",
    "app://dither/wallpapers/0b9a1c52-5f0e-4d1a-9a37-2f3b8f0d6a11.jpg?x=1",
    "app://dither/wallpapers/../shell-state.json",
    "app://dither/wallpapers/%2e%2e%2fshell-state.json",
    "app://other/wallpapers/0b9a1c52-5f0e-4d1a-9a37-2f3b8f0d6a11.jpg",
  ]) {
    expect(served(refused), refused).toBeNull();
  }
  expect(contentType("a/x.jpg")).toBe("image/jpeg");
});
