import { ApngWriter } from "../motion/apng";
import { AsciiRenderer, paletteOf, type Lettering } from "./ascii";
import { World } from "./world";

/**
 * The sea on a canvas, as ascii-sharks wires it (see LICENSE here): a fixed step, sizing with the
 * canvas, the pointer from anywhere in the window, a pause while the canvas is out of sight, and a
 * single settled frame when motion is unwelcome. The glyphs are in the canvas's own font family, and
 * the water is the color of what the canvas lies on. A title over the canvas is lettered into the sea
 * where the page lays it out, in its own font, and the page shows only the sea's.
 */

const step = 1 / 60;
const most = 4;

/** The words of `title`, where they lie over `canvas`, in `title`'s font. */
function letteringOf(title: HTMLElement, canvas: HTMLCanvasElement): Lettering {
  const style = getComputedStyle(title);
  const box = canvas.getBoundingClientRect();
  const words: { text: string; x: number; top: number }[] = [];
  const walker = document.createTreeWalker(title, NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    const content = node.textContent ?? "";
    for (const match of content.matchAll(/\S+/g)) {
      range.setStart(node, match.index);
      range.setEnd(node, match.index + match[0].length);
      const rect = range.getBoundingClientRect();
      words.push({ text: match[0], x: rect.left - box.left, top: rect.top - box.top });
    }
  }
  return {
    font: `${style.fontStyle} ${style.fontWeight} ${style.fontSize} ${style.fontFamily}`,
    letterSpacing: style.letterSpacing === "normal" ? "0px" : style.letterSpacing,
    words,
  };
}

/** `color`, any CSS color, as the bytes it paints, or black if it paints nothing. */
function bytesOf(color: string): readonly [number, number, number] {
  const probe = document.createElement("canvas");
  probe.width = 1;
  probe.height = 1;
  const g = probe.getContext("2d", { willReadFrequently: true });
  if (g === null) {
    return [0, 0, 0];
  }
  g.fillStyle = "#000";
  g.fillStyle = color;
  g.fillRect(0, 0, 1, 1);
  const [r = 0, gr = 0, b = 0] = g.getImageData(0, 0, 1, 1).data;
  return [r, gr, b];
}

export class Ocean {
  readonly #canvas: HTMLCanvasElement;
  readonly #title: HTMLElement | null;
  readonly #world = new World();
  readonly #renderer: AsciiRenderer;
  readonly #motion = window.matchMedia("(prefers-reduced-motion: reduce)");
  readonly #resizer: ResizeObserver;
  readonly #seen: IntersectionObserver;
  #frame = 0;
  #last = 0;
  #spent = 0;
  #visible = true;
  #destroyed = false;
  /** While the sea is being recorded, it is stepped by the recording rather than by the display. */
  #recording = false;

  constructor(canvas: HTMLCanvasElement, title: HTMLElement | null = null) {
    this.#canvas = canvas;
    this.#title = title;
    this.#renderer = new AsciiRenderer(canvas);
    const family = getComputedStyle(canvas).fontFamily;
    this.#renderer.setFont(family);
    this.#readColors();
    this.#resizer = new ResizeObserver(() => {
      this.#resize();
    });
    this.#resizer.observe(canvas);
    if (title !== null) {
      this.#resizer.observe(title);
    }
    this.#seen = new IntersectionObserver(([entry]) => {
      this.#visible = entry?.isIntersecting ?? true;
      this.#schedule();
    });
    this.#seen.observe(canvas);
    this.#motion.addEventListener("change", this.#onMotion);
    window.addEventListener("pointermove", this.#onPointerMove, { passive: true });
    window.addEventListener("pointerdown", this.#onPointerDown, { passive: true });
    document.documentElement.addEventListener("pointerleave", this.#onPointerLeave);
    window.addEventListener("blur", this.#onPointerLeave);
    this.#resize();
    // Text on a canvas cannot ask for a web font to load; once the monospace face is in, draw again.
    void Promise.all([document.fonts.load(`600 16px ${family}`), document.fonts.ready]).then(() => {
      if (!this.#destroyed) {
        this.#letter();
        if (this.#motion.matches) {
          this.#still();
        }
      }
    });
    this.#schedule();
  }

  /** Takes the water's color again from what the canvas lies on, after the theme has changed. */
  refreshColors(): void {
    this.#readColors();
    if (this.#motion.matches) {
      this.#still();
    }
  }

  /** Throws a stone in at `x`, `y` over the canvas. */
  splash(x: number, y: number): void {
    if (!this.#motion.matches) {
      this.#world.splash(x, y);
    }
  }

  /** The sea as it is now, as a PNG to begin a work from. */
  snapshot(): Promise<Blob | null> {
    return new Promise((resolve) => {
      this.#canvas.toBlob(resolve, "image/png");
    });
  }

  /**
   * The sea from now on for `seconds`, as an APNG of `fps` frames a second at most `side` pixels on
   * its longer edge, without the lettering. It is played on as fast as it can be drawn, on screen,
   * and carries on from there. With motion unwelcome, it is the sea as it is, still.
   */
  async record(seconds: number, fps: number, side: number, progress?: (done: number, total: number) => void) {
    if (this.#motion.matches || this.#recording) {
      return this.snapshot();
    }
    this.#recording = true;
    cancelAnimationFrame(this.#frame);
    const source = this.#canvas;
    const scale = Math.min(1, side / Math.max(source.width, source.height));
    const width = Math.max(1, Math.round(source.width * scale));
    const height = Math.max(1, Math.round(source.height * scale));
    const target = document.createElement("canvas");
    target.width = width;
    target.height = height;
    const g = target.getContext("2d", { willReadFrequently: true });
    const frames = Math.max(1, Math.round(seconds * fps));
    const writer = new ApngWriter(width, height, frames);
    const substeps = Math.max(1, Math.round(1 / fps / step));
    this.#renderer.setLettering(null);
    try {
      if (g === null) {
        return null;
      }
      g.imageSmoothingQuality = "high";
      for (let frame = 0; frame < frames && !this.#destroyed; frame++) {
        for (let k = 0; k < substeps; k++) {
          this.#world.step(step);
        }
        this.#renderer.render(this.#world, 1 / fps);
        g.drawImage(source, 0, 0, width, height);
        await writer.add(g.getImageData(0, 0, width, height).data, 1 / fps);
        progress?.(frame + 1, frames);
      }
      return writer.finish();
    } finally {
      this.#recording = false;
      this.#spent = 0;
      this.#letter();
      this.#schedule();
    }
  }

  destroy(): void {
    this.#destroyed = true;
    cancelAnimationFrame(this.#frame);
    this.#resizer.disconnect();
    this.#seen.disconnect();
    this.#motion.removeEventListener("change", this.#onMotion);
    window.removeEventListener("pointermove", this.#onPointerMove);
    window.removeEventListener("pointerdown", this.#onPointerDown);
    document.documentElement.removeEventListener("pointerleave", this.#onPointerLeave);
    window.removeEventListener("blur", this.#onPointerLeave);
  }

  #readColors(): void {
    const under = this.#canvas.parentElement ?? this.#canvas;
    this.#renderer.setPalette(paletteOf(bytesOf(getComputedStyle(under).backgroundColor)));
  }

  #resize(): void {
    const box = this.#canvas.getBoundingClientRect();
    if (box.width < 1 || box.height < 1) {
      return;
    }
    this.#renderer.resize(box.width, box.height, Math.min(window.devicePixelRatio || 1, 2));
    this.#world.resize(box.width, box.height, this.#renderer.cellWidth, this.#renderer.cellHeight);
    this.#letter();
    if (this.#motion.matches) {
      this.#still();
    }
  }

  #letter(): void {
    this.#renderer.setLettering(this.#title === null ? null : letteringOf(this.#title, this.#canvas));
  }

  #schedule(): void {
    cancelAnimationFrame(this.#frame);
    if (this.#destroyed || this.#recording || !this.#visible || this.#motion.matches) {
      return;
    }
    this.#last = performance.now();
    this.#frame = requestAnimationFrame(this.#tick);
  }

  readonly #tick = (now: number): void => {
    const dt = Math.min(0.1, (now - this.#last) / 1000);
    this.#last = now;
    this.#spent += dt;
    let steps = 0;
    while (this.#spent >= step && steps < most) {
      this.#world.step(step);
      this.#spent -= step;
      steps++;
    }
    if (steps === most) {
      this.#spent = 0;
    }
    this.#renderer.render(this.#world, dt);
    this.#frame = requestAnimationFrame(this.#tick);
  };

  /** With motion unwelcome: the sea settles for a few seconds unseen, then shows one frame. */
  #still(): void {
    if (this.#world.time < 4) {
      for (let i = 0; i < 240; i++) {
        this.#world.step(step);
      }
    }
    this.#renderer.render(this.#world, step);
  }

  readonly #onMotion = (): void => {
    if (this.#motion.matches) {
      cancelAnimationFrame(this.#frame);
      this.#still();
    } else {
      this.#schedule();
    }
  };

  #local(event: PointerEvent): { x: number; y: number; inside: boolean } {
    const box = this.#canvas.getBoundingClientRect();
    const x = event.clientX - box.left;
    const y = event.clientY - box.top;
    return { x, y, inside: x >= 0 && y >= 0 && x <= box.width && y <= box.height };
  }

  readonly #onPointerMove = (event: PointerEvent): void => {
    const { x, y, inside } = this.#local(event);
    this.#world.pointer = inside && event.pointerType !== "touch" ? { x, y } : null;
  };

  readonly #onPointerDown = (event: PointerEvent): void => {
    const { x, y, inside } = this.#local(event);
    // Only on the water itself, not on what floats over it.
    if (inside && event.target === this.#canvas && !this.#motion.matches) {
      this.#world.splash(x, y);
    }
  };

  readonly #onPointerLeave = (): void => {
    this.#world.pointer = null;
  };
}
