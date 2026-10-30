export type ImageFormat = "jpg" | "png";

export interface ImageHeader {
  readonly format: ImageFormat;
  readonly width: number;
  readonly height: number;
}

export const maxImageBytes = 50 * 1024 * 1024;
export const maxImageSide = 16_384;
export const maxImagePixels = 40_000_000;
export const wallpaperSide = 3840;
export const thumbnailWidth = 480;

const pngSignature = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
const standalone = new Set([0x01, 0xd0, 0xd1, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8]);
const notFrames = new Set([0xc4, 0xc8, 0xcc]);

function u16(bytes: Uint8Array, at: number): number {
  return ((bytes[at] ?? 0) << 8) | (bytes[at + 1] ?? 0);
}

function u32(bytes: Uint8Array, at: number): number {
  return u16(bytes, at) * 0x10000 + u16(bytes, at + 2);
}

function pngHeader(bytes: Uint8Array): ImageHeader | null {
  const ihdr = String.fromCharCode(...bytes.subarray(12, 16));
  return bytes.length >= 24 && ihdr === "IHDR"
    ? { format: "png", width: u32(bytes, 16), height: u32(bytes, 20) }
    : null;
}

function jpegHeader(bytes: Uint8Array): ImageHeader | null {
  let at = 2;
  while (at + 4 <= bytes.length) {
    if (bytes[at] !== 0xff) {
      return null;
    }
    const marker = bytes[at + 1] ?? 0;
    if (marker === 0xff) {
      at += 1;
    } else if (standalone.has(marker)) {
      at += 2;
    } else if (marker === 0xd9 || marker === 0xda) {
      return null;
    } else if (marker >= 0xc0 && marker <= 0xcf && !notFrames.has(marker)) {
      return at + 9 <= bytes.length ? { format: "jpg", width: u16(bytes, at + 7), height: u16(bytes, at + 5) } : null;
    } else {
      at += 2 + u16(bytes, at + 2);
    }
  }
  return null;
}

export function imageHeader(bytes: Uint8Array): ImageHeader | null {
  if (pngSignature.every((byte, index) => bytes[index] === byte)) {
    return pngHeader(bytes);
  }
  if (bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) {
    return jpegHeader(bytes);
  }
  return null;
}

export function decodable(header: ImageHeader): boolean {
  const { width, height } = header;
  return width > 0 && height > 0 && width <= maxImageSide && height <= maxImageSide && width * height <= maxImagePixels;
}

export function fitted(width: number, height: number, side: number): { width: number; height: number } {
  const scale = Math.min(1, side / Math.max(width, height));
  return { width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)) };
}

export function imageName(file: string): string {
  const base = file
    .replace(/^.*[\\/]/, "")
    .replace(/\.[^.]*$/, "")
    .replace(/\p{Cc}/gu, "")
    .replace(/\s+/g, " ")
    .trim();
  let name = "";
  for (const { segment } of new Intl.Segmenter().segment(base)) {
    if (name.length + segment.length > 120) {
      break;
    }
    name += segment;
  }
  return name === "" ? "Wallpaper" : name;
}

export function fingerprint(bytes: Uint8Array): string {
  let first = 0xdeadbeef ^ bytes.length;
  let second = 0x41c6ce57 ^ bytes.length;
  for (const byte of bytes) {
    first = Math.imul(first ^ byte, 2654435761);
    second = Math.imul(second ^ byte, 1597334677);
  }
  first = Math.imul(first ^ (first >>> 16), 2246822507) ^ Math.imul(second ^ (second >>> 13), 3266489909);
  second = Math.imul(second ^ (second >>> 16), 2246822507) ^ Math.imul(first ^ (first >>> 13), 3266489909);
  return [second >>> 0, first >>> 0].map((part) => part.toString(16).padStart(8, "0")).join("");
}
