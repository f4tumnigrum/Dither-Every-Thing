import { ApngWriter } from "./apng";

/**
 * Moving pictures, made ready for the engine, which reads animated GIF, APNG and WebP as videos. A
 * video is played here frame by frame into an APNG; an animated image too large for the engine to
 * hold every frame of is drawn again smaller. Everything else goes as it is.
 */

/** The longer side a moving source is brought in at, at most. */
export const motionSide = 640;
/** The most frames a second, and seconds, a video brings in. */
export const motionFps = 24;
export const motionSeconds = 8;
/** What the engine may spend holding a moving source's frames, at twelve bytes a pixel. */
const budget = 640 * 1024 * 1024;

const videoTypes = /\.(mp4|m4v|mov|webm|mkv|ogv)$/i;

export function isVideo(file: File): boolean {
  return file.type.startsWith("video/") || videoTypes.test(file.name);
}

export type Progress = (done: number, total: number) => void;

function fitted(width: number, height: number, side: number): readonly [number, number] {
  const scale = Math.min(1, side / Math.max(width, height));
  return [Math.max(1, Math.round(width * scale)), Math.max(1, Math.round(height * scale))];
}

function surface(width: number, height: number): CanvasRenderingContext2D {
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const g = canvas.getContext("2d", { willReadFrequently: true });
  if (g === null) {
    throw new Error("no 2D canvas");
  }
  g.imageSmoothingQuality = "high";
  return g;
}

function stopped(signal: AbortSignal | undefined): void {
  if (signal?.aborted === true) {
    throw new DOMException("stopped", "AbortError");
  }
}

function once(target: EventTarget, type: string): Promise<void> {
  return new Promise((resolve, reject) => {
    const done = (): void => {
      target.removeEventListener(type, done);
      target.removeEventListener("error", failed);
      resolve();
    };
    const failed = (): void => {
      target.removeEventListener(type, done);
      target.removeEventListener("error", failed);
      reject(new Error("the video could not be played"));
    };
    target.addEventListener(type, done);
    target.addEventListener("error", failed);
  });
}

/** The first `motionSeconds` of `file`, at `motionFps`, as an APNG of at most `motionSide`. */
export async function captureVideo(file: Blob, progress?: Progress, signal?: AbortSignal): Promise<Blob> {
  const url = URL.createObjectURL(file);
  const video = document.createElement("video");
  video.muted = true;
  video.playsInline = true;
  video.preload = "auto";
  try {
    const loaded = once(video, "loadeddata");
    video.src = url;
    await loaded;
    const length = Number.isFinite(video.duration) ? Math.min(video.duration, motionSeconds) : motionSeconds;
    const frames = Math.max(1, Math.round(length * motionFps));
    const [width, height] = fitted(video.videoWidth, video.videoHeight, motionSide);
    const g = surface(width, height);
    const writer = new ApngWriter(width, height, frames);
    for (let frame = 0; frame < frames; frame++) {
      stopped(signal);
      // Halfway into each frame's time, so that rounding never lands on the frame before.
      const seeked = once(video, "seeked");
      video.currentTime = Math.min((frame + 0.5) / motionFps, Math.max(0, video.duration - 0.001));
      await seeked;
      g.drawImage(video, 0, 0, width, height);
      await writer.add(g.getImageData(0, 0, width, height).data, 1 / motionFps);
      progress?.(frame + 1, frames);
    }
    return writer.finish();
  } finally {
    video.removeAttribute("src");
    video.load();
    URL.revokeObjectURL(url);
  }
}

/**
 * `file` as the engine can hold it: an animated image whose frames would not fit is drawn again
 * at `motionSide`, and cut short if even that is too long. Anything else is returned as it is.
 */
export async function fitAnimation(file: Blob, progress?: Progress, signal?: AbortSignal): Promise<Blob> {
  if (typeof ImageDecoder === "undefined" || !/^image\/(gif|png|apng|webp)$/.test(file.type)) {
    return file;
  }
  if (!(await ImageDecoder.isTypeSupported(file.type))) {
    return file;
  }
  const decoder = new ImageDecoder({ data: file.stream(), type: file.type });
  try {
    await decoder.completed;
    const track = decoder.tracks.selectedTrack;
    if (track === null || !track.animated || track.frameCount < 2) {
      return file;
    }
    const first = await decoder.decode({ frameIndex: 0 });
    const width = first.image.displayWidth;
    const height = first.image.displayHeight;
    first.image.close();
    const count = track.frameCount;
    if (Math.max(width, height) <= motionSide * 1.5 && width * height * 12 * count <= budget) {
      return file;
    }
    const [w, h] = fitted(width, height, motionSide);
    const frames = Math.max(1, Math.min(count, Math.floor(budget / (w * h * 12))));
    const g = surface(w, h);
    const writer = new ApngWriter(w, h, frames);
    for (let frame = 0; frame < frames; frame++) {
      stopped(signal);
      const { image } = await decoder.decode({ frameIndex: frame });
      g.clearRect(0, 0, w, h);
      g.drawImage(image, 0, 0, w, h);
      // Durations are in microseconds; a frame without one is held a tenth of a second.
      const held = (image.duration ?? 100_000) / 1_000_000;
      image.close();
      await writer.add(g.getImageData(0, 0, w, h).data, held);
      progress?.(frame + 1, frames);
    }
    return writer.finish();
  } finally {
    decoder.close();
  }
}

/** `file` made ready to become a work: a video played into frames, an animation fitted. */
export function prepare(file: File, progress?: Progress, signal?: AbortSignal): Promise<Blob> {
  return isVideo(file) ? captureVideo(file, progress, signal) : fitAnimation(file, progress, signal);
}
