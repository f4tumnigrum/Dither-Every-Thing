import type { Picture } from "@dither/render";
import { bayerRank } from "./algorithms";

const canvases = new WeakMap<Picture, HTMLCanvasElement>();

/** A canvas holding `picture` at its own resolution, made once per picture. */
export function pictureCanvas(picture: Picture): HTMLCanvasElement {
  const known = canvases.get(picture);
  if (known !== undefined) {
    return known;
  }
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, picture.width);
  canvas.height = Math.max(1, picture.height);
  canvas.getContext("2d")?.putImageData(new ImageData(picture.rgba, picture.width, picture.height), 0, 0);
  canvases.set(picture, canvas);
  return canvas;
}

/**
 * `source` fitted into `side` on its longer edge. Pictures that are already small, such as a
 * dithered result at a large pixel scale, are enlarged by whole pixels so they stay crisp.
 */
export function thumbnail(source: HTMLCanvasElement, side: number, scale = 1): HTMLCanvasElement | null {
  const longest = Math.max(source.width, source.height);
  if (longest === 0) {
    return null;
  }
  const fit = side / longest;
  const whole = fit >= 1 ? Math.max(1, Math.floor(fit)) : fit;
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(source.width * whole));
  canvas.height = Math.max(1, Math.round(source.height * whole));
  const g = canvas.getContext("2d");
  if (g === null) {
    return null;
  }
  g.imageSmoothingEnabled = whole < 1 && scale <= 1;
  g.imageSmoothingQuality = "high";
  g.drawImage(source, 0, 0, canvas.width, canvas.height);
  return canvas;
}

const levels = new Map<number, HTMLCanvasElement>();

/** An 8×8 tile whose cells of Bayer rank below `level` (0 to 64) are opaque. */
export function bayerTile(level: number): HTMLCanvasElement {
  const known = levels.get(level);
  if (known !== undefined) {
    return known;
  }
  const canvas = document.createElement("canvas");
  canvas.width = 8;
  canvas.height = 8;
  const g = canvas.getContext("2d");
  if (g !== null) {
    g.fillStyle = "#000";
    for (let y = 0; y < 8; y++) {
      for (let x = 0; x < 8; x++) {
        if (bayerRank(3, x, y) < level) {
          g.fillRect(x, y, 1, 1);
        }
      }
    }
  }
  levels.set(level, canvas);
  return canvas;
}
