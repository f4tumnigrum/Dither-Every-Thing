import { Store } from "@dither/client";
import type { Picture } from "@dither/render";
import type { Kernel, Reveal } from "../algorithms";
import type { Print, RevealCue } from "../studio";
import { bayerTile, pictureCanvas } from "../surface";
import {
  arrived,
  ease,
  fit,
  nearestStop,
  stopIds,
  toScreen,
  toWorld,
  zoomAt,
  type Box,
  type Camera,
  type Viewport,
} from "./camera";

export interface StageCard {
  /** A step id, or "source". */
  readonly id: string;
  readonly title: string;
  readonly detail: string;
  readonly picture: Picture | null;
  readonly selected: boolean;
  readonly failed: boolean;
}

export interface StageModel {
  readonly output: Picture | null;
  readonly before: Picture | null;
  /** What comes before the result, first first. */
  readonly cards: readonly StageCard[];
  readonly prints: readonly Print[];
  readonly printLabel: (print: Print) => string;
  /** What the result's tab says in the pipeline. */
  readonly title: string;
  readonly kernel: Kernel | null;
  readonly serpentine: boolean;
  readonly reveal: RevealCue | null;
  readonly pending: boolean;
}

export interface StageLabels {
  readonly continuous: string;
  readonly discrete: string;
  readonly history: string;
  readonly historyEmpty: string;
}

export interface Hover {
  /** The output pixel under the pointer. */
  readonly x: number;
  readonly y: number;
  /** The pointer, in stage pixels. */
  readonly sx: number;
  readonly sy: number;
}

/** What the overlays need to know, updated as the stage moves. */
export interface StageState {
  readonly stop: number;
  readonly scales: readonly number[];
  readonly s: number;
  /** Screen pixels per output pixel. */
  readonly pixel: number;
  readonly hover: Hover | null;
  /** The output pixel the biography is about, once one is clicked. */
  readonly pin: Pixel | null;
  readonly far: boolean;
  readonly bar: number;
}

export interface Pixel {
  readonly x: number;
  readonly y: number;
}

export interface StageActions {
  readonly select: (card: string) => void;
  readonly restore: (print: Print) => void;
}

interface Colors {
  readonly stage: string;
  readonly ink: string;
  readonly muted: string;
  readonly faint: string;
  readonly edge: string;
  readonly accent: string;
  readonly card: string;
  readonly font: string;
  readonly mono: string;
}

interface Running {
  readonly from: HTMLCanvasElement;
  readonly to: Picture;
  readonly mode: Reveal;
  readonly start: number;
  readonly duration: number;
}

interface Hit {
  readonly box: Box;
  readonly act: () => void;
}

function copy(source: HTMLCanvasElement): HTMLCanvasElement {
  const canvas = document.createElement("canvas");
  canvas.width = source.width;
  canvas.height = source.height;
  canvas.getContext("2d")?.drawImage(source, 0, 0);
  return canvas;
}

const reduce = (): boolean => window.matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Rows of prints on the contact sheet. */
const printColumns = 5;

/**
 * Draws a work on a canvas as one continuous space: the history of prints, the pipeline that
 * made it, the work, its pixel grid and a single pixel, all at once at different distances.
 * Nothing re-renders in React while it moves; overlays follow `state`.
 */
export class StageController {
  readonly state: Store<StageState>;
  readonly #canvas: HTMLCanvasElement;
  readonly #g: CanvasRenderingContext2D;
  readonly #actions: StageActions;
  readonly #mix = document.createElement("canvas");
  readonly #layer = document.createElement("canvas");
  readonly #glows = new Map<string, CanvasPattern>();
  readonly #cleanup: (() => void)[] = [];
  #labels: StageLabels;
  #model: StageModel | null = null;
  #colors: Colors | null = null;
  #viewport: Viewport = { width: 1, height: 1 };
  #dpr = 1;
  /** Screen pixels on the right that overlays cover, which fitting keeps clear. */
  #inset = 0;
  #camera: Camera = { s: 1, cx: 0, cy: 0 };
  #target: Camera | null = null;
  #placed = false;
  #size: readonly [number, number] = [0, 0];
  #bar = 0;
  #sweep: { from: number; to: number; start: number; duration: number } | null = null;
  #reveal: Running | null = null;
  #revealSeq = 0;
  #shown: Picture | null = null;
  #hover: Hover | null = null;
  #pin: Pixel | null = null;
  #focus: readonly [number, number] | null = null;
  #drag: { kind: "pan" | "bar"; x: number; y: number; cx: number; cy: number; moved: boolean } | null = null;
  #hits: Hit[] = [];
  #frame = 0;
  #lastState = 0;

  constructor(canvas: HTMLCanvasElement, labels: StageLabels, actions: StageActions) {
    const g = canvas.getContext("2d");
    if (g === null) {
      throw new Error("no 2D canvas");
    }
    this.#canvas = canvas;
    this.#g = g;
    this.#labels = labels;
    this.#actions = actions;
    this.state = new Store<StageState>({
      stop: 2,
      scales: [],
      s: 1,
      pixel: 1,
      hover: null,
      pin: null,
      far: false,
      bar: 0,
    });
    this.#listen();
  }

  destroy(): void {
    cancelAnimationFrame(this.#frame);
    for (const stop of this.#cleanup) {
      stop();
    }
  }

  setLabels(labels: StageLabels): void {
    this.#labels = labels;
    this.invalidate();
  }

  setModel(model: StageModel): void {
    const previous = this.#model;
    this.#model = model;
    const output = model.output;
    if (output !== null && output !== this.#shown) {
      const size: readonly [number, number] = [output.width * output.scale, output.height * output.scale];
      const resized = size[0] !== this.#size[0] || size[1] !== this.#size[1];
      const cue = model.reveal;
      if (
        cue !== null &&
        cue.seq !== this.#revealSeq &&
        this.#shown !== null &&
        !resized &&
        !reduce() &&
        this.#placed
      ) {
        this.#revealSeq = cue.seq;
        this.#reveal = {
          from: this.#reveal === null ? pictureCanvas(this.#shown) : copy(this.#composite(performance.now())),
          to: output,
          mode: cue.mode,
          start: performance.now(),
          duration: cue.mode === "dissolve" ? 720 : 1100,
        };
      } else if (this.#reveal !== null && !resized) {
        // A later frame of the same change carries on the reveal already under way.
        this.#reveal = { ...this.#reveal, to: output };
        if (cue !== null) {
          this.#revealSeq = cue.seq;
        }
      } else if (cue !== null) {
        this.#revealSeq = cue.seq;
      }
      this.#shown = output;
      this.#size = size;
      if (this.#pin !== null && (this.#pin.x >= output.width || this.#pin.y >= output.height)) {
        this.#pin = null;
      }
      if (!this.#placed || resized) {
        this.#place();
      }
    }
    if (previous?.pending !== model.pending || previous.cards.length !== model.cards.length) {
      this.#publish(true);
    }
    this.invalidate();
  }

  resize(width: number, height: number, dpr: number): void {
    const before = this.#viewport;
    this.#viewport = { width: Math.max(1, width), height: Math.max(1, height) };
    this.#dpr = dpr;
    this.#canvas.width = Math.round(this.#viewport.width * dpr);
    this.#canvas.height = Math.round(this.#viewport.height * dpr);
    if (!this.#placed) {
      this.#place();
    } else if (before.width > 1) {
      // Keep what was in view in view: scale with the stage's width.
      const ratio = this.#viewport.width / before.width;
      this.#camera = { ...this.#camera, s: this.#camera.s * ratio };
      if (this.#target !== null) {
        this.#target = { ...this.#target, s: this.#target.s * ratio };
      }
    }
    this.#readColors();
    this.invalidate();
  }

  /** Keeps `right` screen pixels on the right clear of what each stop frames. */
  setInset(right: number): void {
    if (right !== this.#inset) {
      this.#inset = right;
      this.#publish(true);
      this.invalidate();
    }
  }

  /** Reads the theme's colors again, after the appearance changed. */
  refreshColors(): void {
    this.#readColors();
    this.invalidate();
  }

  goTo(stop: number): void {
    const cameras = this.#stops();
    const target = cameras[stop];
    if (target === undefined) {
      return;
    }
    if (reduce()) {
      this.#camera = target;
      this.#target = null;
    } else {
      this.#target = target;
    }
    this.invalidate();
  }

  zoom(factor: number): void {
    const { width, height } = this.#viewport;
    const [min, max] = this.#limits();
    this.#target = zoomAt(this.#target ?? this.#camera, this.#viewport, width / 2, height / 2, factor, min, max);
    this.invalidate();
  }

  /** Sweeps the A/B bar across the work, from continuous light to discrete grain. */
  scan(): void {
    const width = this.#size[0];
    this.#sweep = { from: width, to: 0, start: performance.now(), duration: reduce() ? 1 : 1500 };
    this.invalidate();
  }

  /** Parks the bar at the left edge, or brings it to the middle. */
  toggleCompare(): void {
    const width = this.#size[0];
    const to = this.#bar > 0.5 ? 0 : width / 2;
    this.#sweep = { from: this.#bar, to, start: performance.now(), duration: reduce() ? 1 : 420 };
    this.invalidate();
  }

  /** Moves the pinned pixel by (`dx`, `dy`), pinning the one in the middle first, and follows it. */
  nudge(dx: number, dy: number): void {
    const output = this.#model?.output ?? null;
    if (output === null) {
      return;
    }
    const [wx, wy] = [this.#camera.cx / output.scale, this.#camera.cy / output.scale];
    const from = this.#pin ?? { x: Math.floor(wx), y: Math.floor(wy) };
    const pin = {
      x: Math.min(output.width - 1, Math.max(0, from.x + (this.#pin === null ? 0 : dx))),
      y: Math.min(output.height - 1, Math.max(0, from.y + (this.#pin === null ? 0 : dy))),
    };
    this.#pinAt(pin);
    if (this.state.get().stop >= 3) {
      const [cx, cy] = this.#focus ?? [this.#camera.cx, this.#camera.cy];
      this.#target = { ...(this.#target ?? this.#camera), cx, cy };
    }
    this.invalidate();
  }

  unpin(): void {
    if (this.#pin !== null) {
      this.#pin = null;
      this.#publish(true);
      this.invalidate();
    }
  }

  #pinAt(pixel: Pixel | null): void {
    const output = this.#model?.output ?? null;
    this.#pin = pixel;
    if (pixel !== null && output !== null) {
      this.#focus = [(pixel.x + 0.5) * output.scale, (pixel.y + 0.5) * output.scale];
    }
    this.#publish(true);
  }

  invalidate(): void {
    if (this.#frame === 0) {
      this.#frame = requestAnimationFrame((now) => {
        this.#frame = 0;
        this.#tick(now);
      });
    }
  }

  #place(): void {
    // Wait for both a picture and a size to fit it into; whichever comes second places it.
    if (this.#size[0] === 0 || this.#viewport.width <= 1) {
      return;
    }
    const first = !this.#placed;
    this.#placed = true;
    this.#camera = this.#stops()[2] ?? this.#camera;
    this.#target = null;
    if (first && !reduce()) {
      // A work opens as continuous light that the bar develops into grain.
      this.#bar = this.#size[0];
      this.#sweep = { from: this.#size[0], to: 0, start: performance.now() + 250, duration: 1400 };
    } else {
      this.#bar = 0;
    }
  }

  #readColors(): void {
    this.#glows.clear();
    const style = getComputedStyle(this.#canvas);
    const read = (name: string): string => style.getPropertyValue(name).trim() || "#888";
    this.#colors = {
      stage: read("--stage-bg"),
      ink: read("--stage-ink"),
      muted: read("--stage-muted"),
      faint: read("--stage-faint"),
      edge: read("--stage-edge"),
      accent: read("--stage-accent"),
      card: read("--stage-card"),
      font: style.fontFamily,
      mono: read("--stage-mono") || "monospace",
    };
  }

  // Layout, in composition pixels.

  #cardBox(index: number, count: number): Box {
    const [width, height] = this.#size;
    const w = width * 0.5;
    const h = height * 0.5;
    const gap = width * 0.18;
    const x0 = -(count - index) * (w + gap);
    const y0 = (height - h) / 2;
    return { x0, y0, x1: x0 + w, y1: y0 + h };
  }

  #printBox(index: number): Box {
    const [width, height] = this.#size;
    const count = this.#model?.cards.length ?? 0;
    const left = count === 0 ? 0 : this.#cardBox(0, count).x0;
    const w = width * 0.4;
    const h = height * 0.4;
    const gx = width * 0.08;
    const gy = height * 0.22;
    const column = index % printColumns;
    const row = Math.floor(index / printColumns);
    const x0 = left + column * (w + gx);
    const y0 = height * 1.45 + row * (h + gy);
    return { x0, y0, x1: x0 + w, y1: y0 + h };
  }

  #stops(): Camera[] {
    const [width, height] = this.#size;
    const output = this.#model?.output;
    const scale = output?.scale ?? 1;
    const count = this.#model?.cards.length ?? 0;
    const left = count === 0 ? 0 : this.#cardBox(0, count).x0;
    const pipeline: Box = { x0: left, y0: -height * 0.18, x1: width, y1: height * 1.05 };
    const prints = Math.max(1, Math.min(printColumns, this.#model?.prints.length ?? 0));
    const lastPrint = this.#printBox(Math.max(0, (this.#model?.prints.length ?? 1) - 1));
    const history: Box = {
      x0: Math.min(left, 0),
      y0: pipeline.y0,
      x1: Math.max(width, this.#printBox(prints - 1).x1),
      y1: Math.max(lastPrint.y1 + height * 0.12, height * 1.9),
    };
    // Frame each stop in the part of the stage the overlays leave clear.
    const inset = Math.min(this.#inset, this.#viewport.width / 3);
    const area: Viewport = { width: Math.max(1, this.#viewport.width - inset), height: this.#viewport.height };
    const clear = (camera: Camera): Camera => ({ ...camera, cx: camera.cx + inset / (2 * camera.s) });
    const work = fit({ x0: 0, y0: 0, x1: width, y1: height }, area, 28);
    const [fx, fy] = this.#focus ?? [width / 2, height / 2];
    const pixel = Math.max(work.s * 2.5, 16 / scale);
    const close = Math.max(pixel * 2.4, 46 / scale);
    return [
      clear(fit(history, area, 32)),
      clear(fit(pipeline, area, 32)),
      clear(work),
      clear({ s: pixel, cx: fx, cy: fy }),
      clear({ s: close, cx: fx, cy: fy }),
    ];
  }

  #limits(): readonly [number, number] {
    const stops = this.#stops();
    const scale = this.#model?.output?.scale ?? 1;
    return [(stops[0]?.s ?? 0.05) * 0.5, Math.max(140 / scale, (stops[4]?.s ?? 1) * 1.5)];
  }

  // Input.

  #listen(): void {
    const canvas = this.#canvas;
    const on = <K extends keyof HTMLElementEventMap>(
      name: K,
      handler: (event: HTMLElementEventMap[K]) => void,
      options?: AddEventListenerOptions,
    ): void => {
      canvas.addEventListener(name, handler, options);
      this.#cleanup.push(() => {
        canvas.removeEventListener(name, handler, options);
      });
    };
    const local = (event: MouseEvent): readonly [number, number] => {
      const rect = canvas.getBoundingClientRect();
      return [event.clientX - rect.left, event.clientY - rect.top];
    };
    on("pointerdown", (event) => {
      if (event.button !== 0) {
        return;
      }
      const [x, y] = local(event);
      canvas.setPointerCapture(event.pointerId);
      this.#target = null;
      this.#sweep = null;
      const kind = this.#nearBar(x, y) ? "bar" : "pan";
      this.#drag = { kind, x, y, cx: this.#camera.cx, cy: this.#camera.cy, moved: false };
      canvas.dataset["drag"] = kind;
    });
    on("pointermove", (event) => {
      const [x, y] = local(event);
      const drag = this.#drag;
      if (drag !== null) {
        if (Math.abs(x - drag.x) + Math.abs(y - drag.y) > 3) {
          drag.moved = true;
        }
        if (drag.kind === "bar") {
          const [wx] = toWorld(this.#camera, this.#viewport, x, y);
          this.#bar = Math.min(this.#size[0], Math.max(0, wx));
        } else {
          this.#camera = {
            ...this.#camera,
            cx: drag.cx - (x - drag.x) / this.#camera.s,
            cy: drag.cy - (y - drag.y) / this.#camera.s,
          };
        }
      } else {
        canvas.dataset["over"] = this.#nearBar(x, y) ? "bar" : this.#hitAt(x, y) === null ? "" : "card";
      }
      this.#setHover(x, y);
      this.invalidate();
    });
    const end = (event: PointerEvent): void => {
      const drag = this.#drag;
      this.#drag = null;
      delete canvas.dataset["drag"];
      if (drag !== null && !drag.moved && event.type === "pointerup") {
        const [x, y] = local(event);
        const hit = this.#hitAt(x, y);
        const hover = this.#hover;
        if (hit !== null) {
          hit.act();
        } else if (drag.kind === "pan" && hover !== null && this.#camera.s * (this.#model?.output?.scale ?? 1) >= 6) {
          const same = this.#pin?.x === hover.x && this.#pin.y === hover.y;
          this.#pinAt(same ? null : { x: hover.x, y: hover.y });
        }
      }
      this.#publish(true);
    };
    on("pointerup", end);
    on("pointercancel", end);
    on("pointerleave", () => {
      if (this.#drag === null) {
        this.#hover = null;
        this.#publish(true);
        this.invalidate();
      }
    });
    on(
      "wheel",
      (event) => {
        event.preventDefault();
        const [x, y] = local(event);
        const [min, max] = this.#limits();
        this.#target = null;
        if (event.ctrlKey || event.metaKey) {
          const factor = Math.exp(-event.deltaY * (event.deltaMode === 1 ? 0.05 : 0.0105));
          this.#camera = zoomAt(this.#camera, this.#viewport, x, y, factor, min, max);
        } else {
          const lines = event.deltaMode === 1 ? 16 : 1;
          this.#camera = {
            ...this.#camera,
            cx: this.#camera.cx + (event.deltaX * lines) / this.#camera.s,
            cy: this.#camera.cy + (event.deltaY * lines) / this.#camera.s,
          };
        }
        this.#setHover(x, y);
        this.invalidate();
      },
      { passive: false },
    );
    on("dblclick", (event) => {
      const [x, y] = local(event);
      this.#setHover(x, y);
      const stop = this.state.get().stop;
      const hover = this.#hover;
      if (stop < 3 && hover !== null) {
        this.#pinAt({ x: hover.x, y: hover.y });
        this.goTo(4);
      } else {
        this.goTo(2);
      }
    });
  }

  #nearBar(x: number, y: number): boolean {
    if (this.#size[0] === 0 || this.#model?.before === null) {
      return false;
    }
    const [bx, top] = toScreen(this.#camera, this.#viewport, this.#bar, 0);
    const [, bottom] = toScreen(this.#camera, this.#viewport, 0, this.#size[1]);
    const handle = Math.abs(x - Math.max(8, bx)) < 10 && y >= top && y <= bottom;
    return handle;
  }

  #hitAt(x: number, y: number): Hit | null {
    const [wx, wy] = toWorld(this.#camera, this.#viewport, x, y);
    return this.#hits.find(({ box }) => wx >= box.x0 && wx <= box.x1 && wy >= box.y0 && wy <= box.y1) ?? null;
  }

  #setHover(x: number, y: number): void {
    const output = this.#model?.output ?? null;
    if (output === null) {
      this.#hover = null;
      return;
    }
    const [wx, wy] = toWorld(this.#camera, this.#viewport, x, y);
    const px = Math.floor(wx / output.scale);
    const py = Math.floor(wy / output.scale);
    if (px >= 0 && py >= 0 && px < output.width && py < output.height) {
      this.#hover = { x: px, y: py, sx: x, sy: y };
      this.#focus = [(px + 0.5) * output.scale, (py + 0.5) * output.scale];
    } else {
      this.#hover = null;
    }
    this.#publish(false);
  }

  #publish(now: boolean): void {
    const t = performance.now();
    if (!now && t - this.#lastState < 50) {
      return;
    }
    this.#lastState = t;
    const scales = this.#stops().map((camera) => camera.s);
    const scale = this.#model?.output?.scale ?? 1;
    const work = scales[2] ?? 1;
    this.state.set({
      stop: nearestStop(this.#camera.s, scales),
      scales,
      s: this.#camera.s,
      pixel: this.#camera.s * scale,
      hover: this.#hover,
      pin: this.#pin,
      far: this.#camera.s < work * 0.9,
      bar: this.#bar,
    });
  }

  // Drawing.

  #tick(now: number): void {
    let more = false;
    if (this.#target !== null) {
      this.#camera = ease(this.#camera, this.#target, 0.2);
      if (arrived(this.#camera, this.#target)) {
        this.#camera = this.#target;
        this.#target = null;
      }
      more = true;
      this.#publish(false);
    }
    if (this.#sweep !== null) {
      const u = Math.min(1, Math.max(0, (now - this.#sweep.start) / this.#sweep.duration));
      const e = u < 0.5 ? 4 * u * u * u : 1 - (-2 * u + 2) ** 3 / 2;
      this.#bar = this.#sweep.from + (this.#sweep.to - this.#sweep.from) * e;
      if (u >= 1) {
        this.#sweep = null;
      }
      more = true;
    }
    if (this.#reveal !== null) {
      if (now - this.#reveal.start >= this.#reveal.duration) {
        this.#reveal = null;
      }
      more = true;
    }
    const far = this.#camera.s < (this.#stops()[2]?.s ?? 1) * 0.9;
    if (far && this.#model?.pending === true && !reduce()) {
      more = true;
    }
    this.#draw(now, far);
    if (more) {
      this.invalidate();
    } else {
      this.#publish(true);
    }
  }

  #draw(now: number, far: boolean): void {
    const g = this.#g;
    const colors = this.#colors;
    const model = this.#model;
    const dpr = this.#dpr;
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.clearRect(0, 0, this.#canvas.width, this.#canvas.height);
    if (colors === null || model === null) {
      return;
    }
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    this.#hits = [];
    this.#grain(g, colors);
    if (model.output === null || this.#size[0] === 0) {
      return;
    }
    if (far) {
      this.#drawPipeline(g, colors, model, now);
      this.#drawPrints(g, colors, model);
    }
    this.#drawWork(g, colors, model, now);
    const pixel = this.#camera.s * model.output.scale;
    if (pixel >= 10 && this.#reveal === null) {
      this.#drawGrid(g, colors, model.output, pixel);
    }
    this.#drawHover(g, colors, model, pixel);
    this.#drawBar(g, colors, model);
    if (this.#reveal !== null && this.#reveal.mode !== "dissolve") {
      this.#drawHead(g, colors, this.#reveal, now);
    }
  }

  /** The light table: a sparse dot grid that marks out the space between things. */
  #grain(g: CanvasRenderingContext2D, colors: Colors): void {
    const { width, height } = this.#viewport;
    const unit = this.#size[0] === 0 ? 64 : this.#size[0] / 24;
    let step = unit * this.#camera.s;
    while (step < 14) {
      step *= 4;
    }
    while (step > 56) {
      step /= 4;
    }
    const [ox, oy] = toScreen(this.#camera, this.#viewport, 0, 0);
    const x0 = ((ox % step) + step) % step;
    const y0 = ((oy % step) + step) % step;
    g.fillStyle = colors.faint;
    for (let y = y0; y < height; y += step) {
      for (let x = x0; x < width; x += step) {
        g.fillRect(Math.round(x), Math.round(y), 1, 1);
      }
    }
  }

  #worldRect(box: Box): readonly [number, number, number, number] {
    const [x0, y0] = toScreen(this.#camera, this.#viewport, box.x0, box.y0);
    const [x1, y1] = toScreen(this.#camera, this.#viewport, box.x1, box.y1);
    return [x0, y0, x1 - x0, y1 - y0];
  }

  #drawPicture(g: CanvasRenderingContext2D, picture: Picture | HTMLCanvasElement, box: Box, smooth: boolean): void {
    const source = picture instanceof HTMLCanvasElement ? picture : pictureCanvas(picture);
    const [x, y, w, h] = this.#worldRect(box);
    g.imageSmoothingEnabled = smooth || w < source.width;
    g.imageSmoothingQuality = "high";
    g.drawImage(source, x, y, w, h);
  }

  #label(
    g: CanvasRenderingContext2D,
    text: string,
    x: number,
    y: number,
    color: string,
    weight = 500,
    size = 11,
    width = Infinity,
  ): void {
    g.font = `${String(weight)} ${String(size)}px ${this.#colors?.font ?? "sans-serif"}`;
    g.fillStyle = color;
    let shown = text;
    // Too long for the space it labels: cut it back to an ellipsis.
    if (g.measureText(shown).width > width) {
      while (shown.length > 1 && g.measureText(`${shown}…`).width > width) {
        shown = shown.slice(0, -1);
      }
      shown = `${shown.trimEnd()}…`;
    }
    g.fillText(shown, x, y);
  }

  #drawPipeline(g: CanvasRenderingContext2D, colors: Colors, model: StageModel, now: number): void {
    const count = model.cards.length;
    const [width, height] = this.#size;
    const boxes = model.cards.map((_, i) => this.#cardBox(i, count));
    const ends: Box[] = [...boxes, { x0: 0, y0: 0, x1: width, y1: height }];
    g.lineWidth = 1.5;
    for (let i = 0; i + 1 < ends.length; i++) {
      const a = ends[i] as Box;
      const b = ends[i + 1] as Box;
      const [ax, ay] = toScreen(this.#camera, this.#viewport, a.x1, (a.y0 + a.y1) / 2);
      const [bx, by] = toScreen(this.#camera, this.#viewport, b.x0, (b.y0 + b.y1) / 2);
      const bend = (bx - ax) * 0.45;
      g.strokeStyle = colors.edge;
      g.setLineDash([3, 4]);
      g.beginPath();
      g.moveTo(ax, ay);
      g.bezierCurveTo(ax + bend, ay, bx - bend, by, bx, by);
      g.stroke();
      g.setLineDash([]);
      if (model.pending && !reduce()) {
        // Data in flight while the engine computes.
        g.fillStyle = colors.accent;
        for (let k = 0; k < 3; k++) {
          const u = (now / 1400 + k / 3) % 1;
          const m = 1 - u;
          const px = m * m * m * ax + 3 * m * m * u * (ax + bend) + 3 * m * u * u * (bx - bend) + u * u * u * bx;
          const py = m * m * m * ay + 3 * m * m * u * ay + 3 * m * u * u * by + u * u * u * by;
          g.fillRect(Math.round(px) - 2, Math.round(py) - 2, 4, 4);
        }
      }
    }
    model.cards.forEach((card, i) => {
      const box = boxes[i] as Box;
      const [x, y, w, h] = this.#worldRect(box);
      g.fillStyle = colors.card;
      g.fillRect(x, y, w, h);
      if (card.picture !== null) {
        this.#drawPicture(g, card.picture, box, card.id === "source");
      }
      g.lineWidth = card.selected ? 2 : 1;
      g.strokeStyle = card.failed ? "#e5484d" : card.selected ? colors.accent : colors.edge;
      g.strokeRect(Math.round(x) + 0.5, Math.round(y) + 0.5, Math.round(w) - 1, Math.round(h) - 1);
      this.#label(g, card.title, x, y - 22, colors.ink, 600, 11, Math.max(w, 60));
      this.#label(g, card.detail, x, y - 8, colors.muted, 400, 10.5, Math.max(w, 60));
      this.#hits.push({
        box,
        act: () => {
          this.#actions.select(card.id);
        },
      });
    });
    const [x, y] = toScreen(this.#camera, this.#viewport, 0, 0);
    this.#label(g, model.title, x, y - 9, colors.ink, 600);
  }

  #drawPrints(g: CanvasRenderingContext2D, colors: Colors, model: StageModel): void {
    const first = this.#printBox(0);
    const [hx, hy] = toScreen(this.#camera, this.#viewport, first.x0, first.y0);
    this.#label(
      g,
      model.prints.length === 0 ? this.#labels.historyEmpty : this.#labels.history,
      hx,
      hy - 12,
      colors.muted,
      500,
    );
    model.prints.forEach((print, i) => {
      const box = this.#printBox(i);
      const [x, y, w, h] = this.#worldRect(box);
      g.fillStyle = colors.card;
      g.fillRect(x - 4, y - 4, w + 8, h + 24);
      g.strokeStyle = colors.edge;
      g.lineWidth = 1;
      g.strokeRect(Math.round(x - 4) + 0.5, Math.round(y - 4) + 0.5, Math.round(w + 8) - 1, Math.round(h + 24) - 1);
      this.#drawPicture(g, print.image, box, false);
      this.#label(
        g,
        `#${String(print.id)}  ${model.printLabel(print)}`,
        x,
        y + h + 14,
        colors.muted,
        500,
        10.5,
        Math.max(w, 40),
      );
      this.#hits.push({
        box: { ...box, y1: box.y1 + 20 / this.#camera.s },
        act: () => {
          this.#actions.restore(print);
        },
      });
    });
  }

  #composite(now: number): HTMLCanvasElement {
    const running = this.#reveal;
    const mix = this.#mix;
    if (running === null) {
      return mix;
    }
    const to = pictureCanvas(running.to);
    if (mix.width !== to.width || mix.height !== to.height) {
      mix.width = to.width;
      mix.height = to.height;
    }
    const g = mix.getContext("2d");
    if (g === null) {
      return to;
    }
    const p = Math.min(1, Math.max(0, (now - running.start) / running.duration));
    g.globalCompositeOperation = "source-over";
    g.imageSmoothingEnabled = false;
    g.clearRect(0, 0, mix.width, mix.height);
    g.drawImage(running.from, 0, 0, mix.width, mix.height);
    if (running.mode === "dissolve") {
      const level = Math.round(p * 64);
      const layer = this.#layer;
      if (layer.width !== mix.width || layer.height !== mix.height) {
        layer.width = mix.width;
        layer.height = mix.height;
      }
      const lg = layer.getContext("2d");
      const pattern = lg?.createPattern(bayerTile(level), "repeat");
      if (lg !== null && pattern !== null && pattern !== undefined) {
        lg.globalCompositeOperation = "source-over";
        lg.clearRect(0, 0, layer.width, layer.height);
        lg.imageSmoothingEnabled = false;
        lg.drawImage(to, 0, 0);
        lg.globalCompositeOperation = "destination-in";
        lg.fillStyle = pattern;
        lg.fillRect(0, 0, layer.width, layer.height);
        g.drawImage(layer, 0, 0);
      }
    } else {
      const total = mix.width * mix.height;
      const done = Math.floor(p * total);
      const row = Math.floor(done / mix.width);
      const column = done % mix.width;
      g.drawImage(to, 0, 0, mix.width, row, 0, 0, mix.width, row);
      if (row < mix.height && column > 0) {
        const left = running.mode === "serpentine" && row % 2 === 1 ? mix.width - column : 0;
        g.drawImage(to, left, row, column, 1, left, row, column, 1);
      }
    }
    return mix;
  }

  #drawWork(g: CanvasRenderingContext2D, colors: Colors, model: StageModel, now: number): void {
    const output = model.output;
    if (output === null) {
      return;
    }
    const [width, height] = this.#size;
    const bar = Math.min(width, Math.max(0, this.#bar));
    const whole: Box = { x0: 0, y0: 0, x1: width, y1: height };
    const [x, y, w, h] = this.#worldRect(whole);
    g.fillStyle = colors.card;
    g.fillRect(x, y, w, h);
    if (model.before !== null && bar > 0) {
      const [cx] = toScreen(this.#camera, this.#viewport, bar, 0);
      g.save();
      g.beginPath();
      g.rect(x, y, cx - x, h);
      g.clip();
      this.#drawPicture(g, model.before, whole, true);
      g.restore();
    }
    if (bar < width) {
      const [cx] = toScreen(this.#camera, this.#viewport, bar, 0);
      g.save();
      g.beginPath();
      g.rect(cx, y, x + w - cx, h);
      g.clip();
      const source = this.#reveal !== null && this.#reveal.to === output ? this.#composite(now) : pictureCanvas(output);
      this.#drawPicture(g, source, whole, false);
      g.restore();
    }
    g.strokeStyle = colors.edge;
    g.lineWidth = 1;
    g.strokeRect(Math.round(x) - 0.5, Math.round(y) - 0.5, Math.round(w) + 1, Math.round(h) + 1);
  }

  #drawGrid(g: CanvasRenderingContext2D, colors: Colors, output: Picture, pixel: number): void {
    const s = output.scale;
    const [x0w, y0w] = toWorld(this.#camera, this.#viewport, 0, 0);
    const [x1w, y1w] = toWorld(this.#camera, this.#viewport, this.#viewport.width, this.#viewport.height);
    const px0 = Math.max(0, Math.floor(x0w / s));
    const py0 = Math.max(0, Math.floor(y0w / s));
    const px1 = Math.min(output.width, Math.ceil(x1w / s));
    const py1 = Math.min(output.height, Math.ceil(y1w / s));
    const barPixel = Math.ceil(this.#bar / s);
    const from = Math.max(px0, barPixel);
    if (from >= px1 || py0 >= py1) {
      return;
    }
    const [ax, ay] = toScreen(this.#camera, this.#viewport, from * s, py0 * s);
    const [bx, by] = toScreen(this.#camera, this.#viewport, px1 * s, py1 * s);
    g.globalAlpha = Math.min(1, (pixel - 10) / 14) * 0.55;
    g.fillStyle = colors.stage;
    for (let px = from; px <= px1; px++) {
      const [sx] = toScreen(this.#camera, this.#viewport, px * s, 0);
      g.fillRect(Math.round(sx) - 0.5, ay, 1, by - ay);
    }
    for (let py = py0; py <= py1; py++) {
      const [, sy] = toScreen(this.#camera, this.#viewport, 0, py * s);
      g.fillRect(ax, Math.round(sy) - 0.5, bx - ax, 1);
    }
    g.globalAlpha = 1;
    if (pixel < 28 || output.indices === null || output.palette === null) {
      return;
    }
    const palette = output.palette;
    const shades = palette.map((color) => {
      const v = Number.parseInt(color.slice(1), 16);
      const light = 0.2126 * ((v >> 16) & 255) + 0.7152 * ((v >> 8) & 255) + 0.0722 * (v & 255);
      return light > 140 ? "rgba(0,0,0,0.62)" : "rgba(255,255,255,0.7)";
    });
    g.font = `600 ${String(Math.min(13, Math.floor(pixel * 0.34)))}px ${this.#colors?.mono ?? "monospace"}`;
    g.textAlign = "center";
    g.textBaseline = "middle";
    for (let py = py0; py < py1; py++) {
      for (let px = from; px < px1; px++) {
        const k = output.indices[py * output.width + px] ?? 0;
        const [sx, sy] = toScreen(this.#camera, this.#viewport, (px + 0.5) * s, (py + 0.5) * s);
        g.fillStyle = shades[k] ?? colors.ink;
        g.fillText(String(k), sx, sy);
      }
    }
    g.textAlign = "start";
    g.textBaseline = "alphabetic";
  }

  #drawHover(g: CanvasRenderingContext2D, colors: Colors, model: StageModel, pixel: number): void {
    const output = model.output;
    if (output === null || pixel < 6) {
      return;
    }
    const s = output.scale;
    const hover = this.#drag?.kind === "pan" ? null : this.#hover;
    const pin = this.#pin;
    if (hover !== null && (pin === null || hover.x !== pin.x || hover.y !== pin.y)) {
      const [hx, hy] = toScreen(this.#camera, this.#viewport, hover.x * s, hover.y * s);
      g.strokeStyle = colors.accent;
      g.globalAlpha = pin === null ? 1 : 0.5;
      g.lineWidth = 2;
      g.strokeRect(hx + 1, hy + 1, pixel - 2, pixel - 2);
      g.globalAlpha = 1;
    }
    const subject = pin ?? hover;
    if (subject === null) {
      return;
    }
    const [x, y] = toScreen(this.#camera, this.#viewport, subject.x * s, subject.y * s);
    if (pin !== null) {
      // A pinned pixel keeps a second, outer edge so it reads on any color.
      g.strokeStyle = colors.stage;
      g.lineWidth = 1;
      g.strokeRect(x - 0.5, y - 0.5, pixel + 1, pixel + 1);
      g.strokeStyle = colors.accent;
      g.lineWidth = 2;
      g.strokeRect(x + 1, y + 1, pixel - 2, pixel - 2);
    }
    const kernel = model.kernel;
    if (kernel === null || pixel < 18 || subject.x * s < this.#bar) {
      return;
    }
    const direction = model.serpentine && subject.y % 2 === 1 ? -1 : 1;
    const most = Math.max(...kernel.taps.map((tap) => tap.weight));
    for (const tap of kernel.taps) {
      const tx = subject.x + tap.dx * direction;
      const ty = subject.y + tap.dy;
      if (tx < 0 || tx >= output.width || ty >= output.height) {
        continue;
      }
      const [ex, ey] = toScreen(this.#camera, this.#viewport, (tx + 0.5) * s, (ty + 0.5) * s);
      const width = 1 + (tap.weight / most) * 3.5;
      this.#arrow(g, colors, x + pixel / 2, y + pixel / 2, ex, ey, width);
      if (pixel >= 30) {
        const label = `${String(tap.weight)}/${String(kernel.divisor)}`;
        g.font = `600 11px ${this.#colors?.mono ?? "monospace"}`;
        const tw = g.measureText(label).width + 8;
        g.fillStyle = colors.card;
        g.fillRect(ex - tw / 2, ey + pixel * 0.16, tw, 15);
        g.fillStyle = colors.ink;
        g.textAlign = "center";
        g.fillText(label, ex, ey + pixel * 0.16 + 11);
        g.textAlign = "start";
      }
    }
  }

  #arrow(
    g: CanvasRenderingContext2D,
    colors: Colors,
    x0: number,
    y0: number,
    x1: number,
    y1: number,
    width: number,
  ): void {
    const length = Math.hypot(x1 - x0, y1 - y0);
    if (length < 1) {
      return;
    }
    const ux = (x1 - x0) / length;
    const uy = (y1 - y0) / length;
    const head = 3 + width * 1.6;
    const sx = x0 + ux * length * 0.24;
    const sy = y0 + uy * length * 0.24;
    const tx = x0 + ux * length * 0.78;
    const ty = y0 + uy * length * 0.78;
    g.strokeStyle = colors.accent;
    g.fillStyle = colors.accent;
    g.lineWidth = width;
    g.beginPath();
    g.moveTo(sx, sy);
    g.lineTo(tx - ux * head, ty - uy * head);
    g.stroke();
    g.beginPath();
    g.moveTo(tx, ty);
    g.lineTo(tx - ux * head - uy * head * 0.6, ty - uy * head + ux * head * 0.6);
    g.lineTo(tx - ux * head + uy * head * 0.6, ty - uy * head - ux * head * 0.6);
    g.closePath();
    g.fill();
  }

  /** A pattern of the accent color at Bayer `level` of 64, two screen pixels to a cell. */
  #glow(g: CanvasRenderingContext2D, color: string, level: number): CanvasPattern | string {
    const key = `${color}/${String(level)}`;
    const known = this.#glows.get(key);
    if (known !== undefined) {
      return known;
    }
    const tile = document.createElement("canvas");
    tile.width = 8;
    tile.height = 8;
    const tg = tile.getContext("2d");
    if (tg === null) {
      return color;
    }
    tg.drawImage(bayerTile(level), 0, 0);
    tg.globalCompositeOperation = "source-in";
    tg.fillStyle = color;
    tg.fillRect(0, 0, 8, 8);
    const pattern = g.createPattern(tile, "repeat");
    if (pattern === null) {
      return color;
    }
    pattern.setTransform(new DOMMatrix().scale(2));
    this.#glows.set(key, pattern);
    return pattern;
  }

  #drawBar(g: CanvasRenderingContext2D, colors: Colors, model: StageModel): void {
    if (model.before === null) {
      return;
    }
    const [width, height] = this.#size;
    const bar = Math.min(width, Math.max(0, this.#bar));
    const [x, top] = toScreen(this.#camera, this.#viewport, bar, 0);
    const [, bottom] = toScreen(this.#camera, this.#viewport, 0, height);
    const y0 = Math.max(0, top);
    const y1 = Math.min(this.#viewport.height, bottom);
    if (x < -40 || x > this.#viewport.width + 40 || y1 <= y0) {
      return;
    }
    const parked = bar <= 0.5 && this.#drag?.kind !== "bar" && this.#sweep === null;
    const h = y1 - y0;
    if (!parked) {
      // The glow is paper, the edge accent with a paper rim: it reads over any palette.
      g.fillStyle = this.#glow(g, colors.stage, 8);
      g.fillRect(x - 18, y0, 36, h);
      g.fillStyle = this.#glow(g, colors.stage, 20);
      g.fillRect(x - 9, y0, 18, h);
      g.fillStyle = this.#glow(g, colors.stage, 40);
      g.fillRect(x - 4, y0, 8, h);
      g.fillStyle = colors.stage;
      g.fillRect(Math.round(x) - 2, y0, 4, h);
      g.fillStyle = colors.accent;
      g.fillRect(Math.round(x) - 1, y0, 2, h);
    }
    const hx = Math.min(this.#viewport.width - 10, Math.max(10, x));
    const hy = Math.max(y0 + 8, Math.min(y1 - 32, y0 + 10));
    g.globalAlpha = parked ? 0.85 : 1;
    g.fillStyle = colors.stage;
    g.beginPath();
    g.roundRect(hx - 8, hy - 1, 16, 26, 4);
    g.fill();
    g.fillStyle = colors.accent;
    g.beginPath();
    g.roundRect(hx - 7, hy, 14, 24, 3);
    g.fill();
    g.fillStyle = colors.card;
    g.beginPath();
    g.moveTo(hx - 4, hy + 12);
    g.lineTo(hx - 1, hy + 8);
    g.lineTo(hx - 1, hy + 16);
    g.closePath();
    g.moveTo(hx + 4, hy + 12);
    g.lineTo(hx + 1, hy + 8);
    g.lineTo(hx + 1, hy + 16);
    g.closePath();
    g.fill();
    g.globalAlpha = 1;
    if (parked) {
      return;
    }
    g.font = `600 11px ${colors.font}`;
    g.lineWidth = 3;
    g.lineJoin = "round";
    g.strokeStyle = colors.card;
    g.fillStyle = colors.ink;
    if (x > 90) {
      g.textAlign = "right";
      g.strokeText(this.#labels.continuous, hx - 14, hy + 16);
      g.fillText(this.#labels.continuous, hx - 14, hy + 16);
    }
    if (x < this.#viewport.width - 110) {
      g.textAlign = "left";
      g.strokeText(this.#labels.discrete, hx + 14, hy + 16);
      g.fillText(this.#labels.discrete, hx + 14, hy + 16);
    }
    g.textAlign = "start";
  }

  /** The print head: where the serial scan of an error diffusion has got to. */
  #drawHead(g: CanvasRenderingContext2D, colors: Colors, running: Running, now: number): void {
    const to = running.to;
    const p = Math.min(1, Math.max(0, (now - running.start) / running.duration));
    const done = Math.floor(p * to.width * to.height);
    const row = Math.floor(done / to.width);
    const column = done % to.width;
    const x = running.mode === "serpentine" && row % 2 === 1 ? to.width - 1 - column : column;
    const s = to.scale;
    const [left, top] = toScreen(this.#camera, this.#viewport, Math.max(this.#bar, 0), row * s);
    const [right] = toScreen(this.#camera, this.#viewport, to.width * s, 0);
    const pixel = this.#camera.s * s;
    if (right <= left) {
      return;
    }
    // Two tones, paper and ink, so the head reads over any artwork, whatever its palette.
    const band = Math.max(pixel, 2);
    g.fillStyle = this.#glow(g, colors.stage, 24);
    g.fillRect(left, top - 12, right - left, 12);
    g.fillStyle = this.#glow(g, colors.stage, 6);
    g.fillRect(left, top + band, right - left, 8);
    g.fillStyle = colors.stage;
    g.fillRect(left, top - 1, right - left, 1);
    g.fillRect(left, top + band, right - left, 1);
    g.fillStyle = colors.ink;
    g.globalAlpha = 0.55;
    g.fillRect(left, top, right - left, band);
    g.globalAlpha = 1;
    const [hx, hy] = toScreen(this.#camera, this.#viewport, x * s, row * s);
    const size = Math.max(pixel, 6);
    if (x * s >= this.#bar) {
      const hx0 = hx - (size - pixel) / 2;
      const hy0 = hy - (size - pixel) / 2;
      g.fillStyle = colors.stage;
      g.fillRect(hx0 - 1, hy0 - 1, size + 2, size + 2);
      g.fillStyle = colors.accent;
      g.fillRect(hx0, hy0, size, size);
    }
  }
}

export { stopIds };
