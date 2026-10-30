/** Where the stage looks: `s` screen pixels per composition pixel, centred on (`cx`, `cy`). */
export interface Camera {
  readonly s: number;
  readonly cx: number;
  readonly cy: number;
}

export interface Box {
  readonly x0: number;
  readonly y0: number;
  readonly x1: number;
  readonly y1: number;
}

export interface Viewport {
  readonly width: number;
  readonly height: number;
}

export function toScreen(camera: Camera, viewport: Viewport, x: number, y: number): readonly [number, number] {
  return [viewport.width / 2 + (x - camera.cx) * camera.s, viewport.height / 2 + (y - camera.cy) * camera.s];
}

export function toWorld(camera: Camera, viewport: Viewport, x: number, y: number): readonly [number, number] {
  return [camera.cx + (x - viewport.width / 2) / camera.s, camera.cy + (y - viewport.height / 2) / camera.s];
}

/** The camera that shows `box` whole, `pad` screen pixels in from every edge. */
export function fit(box: Box, viewport: Viewport, pad = 24): Camera {
  const width = Math.max(1, viewport.width - 2 * pad);
  const height = Math.max(1, viewport.height - 2 * pad);
  const s = Math.min(width / Math.max(1e-6, box.x1 - box.x0), height / Math.max(1e-6, box.y1 - box.y0));
  return { s, cx: (box.x0 + box.x1) / 2, cy: (box.y0 + box.y1) / 2 };
}

/** Zooms by `factor` about screen point (`x`, `y`), which stays over the same composition point. */
export function zoomAt(
  camera: Camera,
  viewport: Viewport,
  x: number,
  y: number,
  factor: number,
  min: number,
  max: number,
): Camera {
  const s = Math.min(max, Math.max(min, camera.s * factor));
  const [wx, wy] = toWorld(camera, viewport, x, y);
  return { s, cx: wx - (x - viewport.width / 2) / s, cy: wy - (y - viewport.height / 2) / s };
}

/** One step of `k` towards `target`, scale in log space so zooming feels even at every size. */
export function ease(camera: Camera, target: Camera, k: number): Camera {
  const s = Math.exp(Math.log(camera.s) + (Math.log(target.s) - Math.log(camera.s)) * k);
  return { s, cx: camera.cx + (target.cx - camera.cx) * k, cy: camera.cy + (target.cy - camera.cy) * k };
}

export function arrived(camera: Camera, target: Camera): boolean {
  return (
    Math.abs(Math.log(camera.s / target.s)) < 0.002 &&
    Math.abs(camera.cx - target.cx) * camera.s < 0.3 &&
    Math.abs(camera.cy - target.cy) * camera.s < 0.3
  );
}

export const stopIds = ["history", "pipeline", "work", "pixel", "biography"] as const;
export type StopId = (typeof stopIds)[number];

/** The stop whose scale is nearest the camera's, in log space. */
export function nearestStop(s: number, scales: readonly number[]): number {
  let best = 0;
  let distance = Infinity;
  scales.forEach((scale, k) => {
    const d = Math.abs(Math.log(s / scale));
    if (d < distance) {
      distance = d;
      best = k;
    }
  });
  return best;
}
