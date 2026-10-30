import { Store, type EngineLink } from "@dither/client";
import type { NodeTiming, PortRef, Rational, ViewFailed, ViewSpec } from "@dither/protocol";
import type { Picture } from "@dither/render";
import { newId } from "../lib/id";
import { methodOf, revealOf, type Reveal } from "./algorithms";
import type { Library, Work } from "./library";
import { framesIn, sameTime, seconds, timeOf, wrap, type Clock } from "./motion/time";
import { defaultPreset, presetOf, recipeOf, type PresetId } from "./presets";
import {
  build,
  composition,
  defaultFps,
  sourceNode,
  type Built,
  type Recipe,
  type Registry,
  type Source,
} from "./recipe";
import { EngineSession, type ViewHandle } from "./session";
import { pictureCanvas, thumbnail } from "./surface";

export interface OpenWork {
  readonly work: Work;
  /** What is shown, which a gesture in progress may have moved past `base`. */
  readonly recipe: Recipe;
  /** The recipe as last committed. */
  readonly base: Recipe;
  readonly past: readonly Recipe[];
  readonly future: readonly Recipe[];
  readonly selected: string | null;
  readonly built: Built | null;
}

/** A print on the contact sheet: how the work looked before a change. */
export interface Print {
  readonly id: number;
  readonly recipe: Recipe;
  readonly image: HTMLCanvasElement;
}

/** A change whose result should appear the way its method computes. */
export interface RevealCue {
  readonly seq: number;
  readonly mode: Reveal;
}

export interface Change {
  /** Whether the result should be revealed rather than swapped in. */
  readonly reveal?: boolean;
  /** Keep the step selection as it is (the default), or select this step. */
  readonly select?: string | null;
}

/** What a work keeps while the app runs, so leaving it and coming back loses nothing. */
interface Kept {
  readonly past: readonly Recipe[];
  readonly future: readonly Recipe[];
  readonly prints: readonly Print[];
  readonly selected: string | null;
}

const maxHistory = 200;
const maxPrints = 15;
const still: Clock = { fps: defaultFps, frames: 1 };

/** How `built` plays: its composition's rate and frames, or one frame when it lasts no time. */
function clockOf(built: Built): Clock {
  const comp = built.project.compositions?.[composition];
  if (comp === undefined || seconds(comp.duration) <= 0) {
    return still;
  }
  return { fps: comp.fps, frames: framesIn(comp.duration, comp.fps) };
}

/** What a view of `target` shows at `time`; a work that does not move is seen at no time at all. */
function specOf(target: PortRef, time: Rational | null): ViewSpec {
  return time === null ? { comp: composition, target } : { comp: composition, target, time };
}

function baseName(name: string): string {
  const dot = name.lastIndexOf(".");
  return (dot > 0 ? name.slice(0, dot) : name).slice(0, 80) || name;
}

/** The step whose method the reveal follows: the last that quantizes, else the last. */
function revealFor(recipe: Recipe, built: Built | null, registry: Registry): Reveal {
  const id = built?.quantizer ?? recipe.steps.at(-1)?.id;
  const step = recipe.steps.find((candidate) => candidate.id === id);
  if (step === undefined) {
    return "dissolve";
  }
  const schema = registry.get(step.kind);
  const fallback = schema?.params.find((p) => p.id === "algorithm" || p.id === "kernel" || p.id === "pattern")?.default;
  const method = methodOf(step.kind, step.params, fallback);
  const serpentine = step.params["serpentine"] ?? schema?.params.find((p) => p.id === "serpentine")?.default ?? true;
  return method === null ? "dissolve" : revealOf(method, serpentine === true);
}

/**
 * The workbench's state: the works in the library, the one open, and what the engine shows of it.
 * The recipe is the document's authority; the engine only renders it.
 */
export class Studio {
  readonly session: EngineSession;
  readonly works = new Store<readonly Work[] | null>(null);
  readonly open = new Store<OpenWork | null>(null);
  readonly output = new Store<Picture | null>(null);
  readonly before = new Store<Picture | null>(null);
  readonly steps = new Store<ReadonlyMap<string, Picture>>(new Map());
  readonly failures = new Store<ReadonlyMap<string, string>>(new Map());
  readonly prints = new Store<readonly Print[]>([]);
  readonly reveal = new Store<RevealCue | null>(null);
  /** True from a change until its first frame. */
  readonly pending = new Store(false);
  readonly timings = new Store<readonly NodeTiming[]>([]);
  /** How the open work plays; one frame when it does not move. */
  readonly clock = new Store<Clock>(still);
  /** The frame shown, from nought. */
  readonly playhead = new Store(0);
  readonly playing = new Store(false);
  readonly #library: Promise<Library>;
  #outputView: ViewHandle | null = null;
  #beforeView: ViewHandle | null = null;
  readonly #stepViews = new Map<string, ViewHandle>();
  #watchingSteps = false;
  #revealSeq = 0;
  #revealWaiting: RevealCue | null = null;
  #printNext = 0;
  #saveTimer: ReturnType<typeof setTimeout> | undefined;
  #thumbTimer: ReturnType<typeof setTimeout> | undefined;
  #started = false;
  /** Counts opens and closes, so an open that finishes after the window moved on is dropped. */
  #openSeq = 0;
  readonly #kept = new Map<string, Kept>();
  #playTimer: ReturnType<typeof setTimeout> | undefined;
  /** When the frame on screen came up, for holding it its share of a second. */
  #frameShown = 0;
  /** The time the pipeline's views show, which waits while the work plays. */
  #stepTime: Rational | null = null;

  constructor(connect: (() => Promise<EngineLink>) | null, library: Promise<Library>) {
    this.session = new EngineSession(connect);
    this.#library = library;
  }

  /** Connects to the engine and reads the library. Nothing happens before this. */
  start(): void {
    if (this.#started) {
      return;
    }
    this.#started = true;
    this.session.start();
    this.session.catalog.subscribe(() => {
      this.#sync();
    });
    void this.#refresh();
  }

  stop(): void {
    this.session.stop();
  }

  /** Saves the open work now rather than after the pause, as the window goes. */
  flush(): void {
    this.#saveNow();
  }

  get registry(): Registry | null {
    return this.session.catalog.get()?.nodes ?? null;
  }

  async #refresh(): Promise<void> {
    const library = await this.#library;
    this.works.set(await library.list());
  }

  /** Brings in an image as a new work and answers its id. */
  async create(file: Blob, name: string, preset: PresetId = defaultPreset): Promise<string> {
    const library = await this.#library;
    const bytes = await file.arrayBuffer();
    const asset = `img-${newId()}`;
    const put = await this.session.putAsset(asset, "image", name, bytes);
    if (put.image === null) {
      this.session.releaseAsset(asset);
      throw new Error("not an image");
    }
    await library.putAsset({ id: asset, name, type: file.type, bytes });
    const motion = put.image.motion;
    const source: Source = {
      asset,
      name,
      width: put.image.width,
      height: put.image.height,
      hash: put.hash,
      ...(motion === undefined ? {} : { motion: { fps: motion.fps, duration: motion.duration } }),
    };
    const registry = this.registry ?? new Map();
    const now = Date.now();
    const work: Work = {
      id: newId(),
      name: baseName(name),
      created: now,
      updated: now,
      recipe: recipeOf(source, presetOf(preset), registry),
      thumb: null,
    };
    await library.put(work);
    await this.#refresh();
    return work.id;
  }

  async openWork(id: string): Promise<boolean> {
    if (this.open.get()?.work.id === id) {
      return true;
    }
    this.closeWork();
    const seq = ++this.#openSeq;
    const library = await this.#library;
    const work = await library.get(id);
    const asset = work === null ? null : await library.asset(work.recipe.source.asset);
    if (seq !== this.#openSeq) {
      return false;
    }
    if (work === null || asset === null) {
      return false;
    }
    if (!this.session.hasAsset(asset.id)) {
      // The document goes to the engine once its image is there (see #sync).
      void this.session
        .putAsset(asset.id, "image", asset.name, asset.bytes)
        .then(() => {
          this.#sync();
        })
        .catch(() => undefined);
    }
    const kept = this.#kept.get(id);
    this.open.set({
      work,
      recipe: work.recipe,
      base: work.recipe,
      past: kept?.past ?? [],
      future: kept?.future ?? [],
      selected: kept === undefined ? (work.recipe.steps.at(-1)?.id ?? null) : kept.selected,
      built: null,
    });
    this.prints.set(kept?.prints ?? []);
    this.#sync();
    return true;
  }

  closeWork(): void {
    this.#openSeq++;
    if (this.open.get() === null) {
      return;
    }
    this.#saveNow();
    const open = this.open.get();
    if (open !== null) {
      this.#kept.set(open.work.id, {
        past: open.past,
        future: open.future,
        prints: this.prints.get(),
        selected: open.selected,
      });
    }
    this.#outputView?.close();
    this.#beforeView?.close();
    this.#outputView = null;
    this.#beforeView = null;
    for (const view of this.#stepViews.values()) {
      view.close();
    }
    this.#stepViews.clear();
    this.pause();
    this.playhead.set(0);
    this.clock.set(still);
    this.open.set(null);
    this.output.set(null);
    this.before.set(null);
    this.steps.set(new Map());
    this.failures.set(new Map());
    this.prints.set([]);
    this.session.setProject(null);
  }

  async removeWork(id: string): Promise<void> {
    const library = await this.#library;
    const work = await library.get(id);
    if (this.open.get()?.work.id === id) {
      this.closeWork();
    }
    await library.remove(id);
    this.#kept.delete(id);
    if (work !== null) {
      const others = await library.list();
      if (!others.some((other) => other.recipe.source.asset === work.recipe.source.asset)) {
        await library.removeAsset(work.recipe.source.asset);
        this.session.releaseAsset(work.recipe.source.asset);
      }
    }
    await this.#refresh();
  }

  rename(name: string): void {
    const open = this.open.get();
    const trimmed = name.trim().slice(0, 80);
    if (open === null || trimmed === "" || trimmed === open.work.name) {
      return;
    }
    this.open.set({ ...open, work: { ...open.work, name: trimmed } });
    this.#save();
  }

  /** Renames any work in the library, the open one included. */
  async renameWork(id: string, name: string): Promise<void> {
    if (this.open.get()?.work.id === id) {
      this.rename(name);
      return;
    }
    const trimmed = name.trim().slice(0, 80);
    const library = await this.#library;
    const work = await library.get(id);
    if (work !== null && trimmed !== "" && trimmed !== work.name) {
      await library.put({ ...work, name: trimmed });
      await this.#refresh();
    }
  }

  select(step: string | null): void {
    const open = this.open.get();
    if (open !== null && open.selected !== step) {
      this.open.set({ ...open, selected: step });
    }
  }

  /** Shows `recipe` without remembering it: a gesture in progress. */
  preview(recipe: Recipe): void {
    const open = this.open.get();
    if (open !== null && open.recipe !== recipe) {
      this.open.set({ ...open, recipe });
      this.#sync();
    }
  }

  /** Makes `recipe` the work's, as one step of undo. */
  commit(recipe: Recipe, change: Change = {}): void {
    const open = this.open.get();
    if (open === null) {
      return;
    }
    if (JSON.stringify(recipe) === JSON.stringify(open.base)) {
      this.preview(recipe);
      return;
    }
    this.#print(open.base);
    const selected = change.select === undefined ? open.selected : change.select;
    this.open.set({
      ...open,
      recipe,
      base: recipe,
      past: [...open.past, open.base].slice(-maxHistory),
      future: [],
      selected: recipe.steps.some((step) => step.id === selected) ? selected : (recipe.steps.at(-1)?.id ?? null),
    });
    if (change.reveal === true) {
      this.#armReveal(recipe);
    }
    this.#sync();
    this.#save();
  }

  undo(): void {
    const open = this.open.get();
    const previous = open?.past.at(-1);
    if (open == null || previous === undefined) {
      return;
    }
    this.open.set({
      ...open,
      recipe: previous,
      base: previous,
      past: open.past.slice(0, -1),
      future: [open.base, ...open.future],
      selected: previous.steps.some((step) => step.id === open.selected)
        ? open.selected
        : (previous.steps.at(-1)?.id ?? null),
    });
    this.#armReveal(previous);
    this.#sync();
    this.#save();
  }

  redo(): void {
    const open = this.open.get();
    const next = open?.future[0];
    if (open == null || next === undefined) {
      return;
    }
    this.open.set({
      ...open,
      recipe: next,
      base: next,
      past: [...open.past, open.base],
      future: open.future.slice(1),
      selected: next.steps.some((step) => step.id === open.selected) ? open.selected : (next.steps.at(-1)?.id ?? null),
    });
    this.#armReveal(next);
    this.#sync();
    this.#save();
  }

  /** Goes back to how a print on the contact sheet looked, as a change of its own. */
  restore(print: Print): void {
    this.commit(print.recipe, { reveal: true });
  }

  /** Replaces the steps with a preset's. */
  applyPreset(id: PresetId): void {
    const open = this.open.get();
    const registry = this.registry;
    if (open === null || registry === null) {
      return;
    }
    const recipe = recipeOf(open.recipe.source, presetOf(id), registry);
    this.commit(recipe, { reveal: true, select: recipe.steps.at(-1)?.id ?? null });
  }

  /** Plays the work from where the playhead is, looping, as fast as its rate or the engine allows. */
  play(): void {
    if (this.clock.get().frames <= 1 || this.playing.get()) {
      return;
    }
    this.playing.set(true);
    this.#frameShown = performance.now();
    const shown = this.output.get();
    if (shown !== null && !shown.header.partial && sameTime(shown.header.time, this.#time() ?? undefined)) {
      this.#advance();
    }
  }

  pause(): void {
    clearTimeout(this.#playTimer);
    if (this.playing.get()) {
      this.playing.set(false);
      this.#syncViews();
    }
  }

  toggle(): void {
    if (this.playing.get()) {
      this.pause();
    } else {
      this.play();
    }
  }

  /** Shows frame `frame`, wrapped into the loop. */
  seek(frame: number): void {
    const next = wrap(frame, this.clock.get().frames);
    if (next !== this.playhead.get()) {
      clearTimeout(this.#playTimer);
      this.playhead.set(next);
      this.#syncViews();
    }
  }

  /** The time of the frame shown, or null for a work that does not move. */
  #time(): Rational | null {
    const clock = this.clock.get();
    return clock.frames <= 1 ? null : timeOf(this.playhead.get(), clock.fps);
  }

  /** Moves on a frame once the one on screen has had its share of a second. */
  #advance(): void {
    clearTimeout(this.#playTimer);
    const { fps, frames } = this.clock.get();
    const due = this.#frameShown + 1000 / seconds(fps);
    this.#playTimer = setTimeout(
      () => {
        if (!this.playing.get()) {
          return;
        }
        this.#frameShown = performance.now();
        this.playhead.set(wrap(this.playhead.get() + 1, frames));
        this.#syncViews();
      },
      Math.max(0, due - performance.now()),
    );
  }

  /** The views of the open work's result at every frame, for export. Stops when `signal` aborts. */
  async renderFrames(
    each: (picture: Picture, frame: number) => Promise<void> | void,
    signal?: AbortSignal,
  ): Promise<void> {
    const built = this.open.get()?.built ?? null;
    const clock = this.clock.get();
    if (built === null) {
      throw new Error("no work is open");
    }
    let wanted: Rational | null = null;
    let settle: ((picture: Picture) => void) | null = null;
    let fail: ((error: Error) => void) | null = null;
    const spec = (frame: number): ViewSpec => {
      wanted = clock.frames <= 1 ? null : timeOf(frame, clock.fps);
      return { ...specOf(built.output, wanted), quality: "final" };
    };
    const arrived = (): Promise<Picture> =>
      new Promise((resolve, reject) => {
        settle = resolve;
        fail = reject;
      });
    let next = arrived();
    const view = this.session.openView(spec(0), {
      picture: (picture) => {
        if (!picture.header.partial && sameTime(picture.header.time, wanted ?? undefined)) {
          settle?.(picture);
        }
      },
      failed: (failure) => {
        fail?.(new Error(failure.message));
      },
    });
    try {
      for (let frame = 0; frame < clock.frames; frame++) {
        if (signal?.aborted === true) {
          throw new DOMException("stopped", "AbortError");
        }
        const picture = await next;
        next = arrived();
        if (frame + 1 < clock.frames) {
          view.update(spec(frame + 1));
        }
        await each(picture, frame);
      }
    } finally {
      view.close();
    }
  }

  /** Whether the stage wants a picture of every step, for the pipeline. */
  watchSteps(on: boolean): void {
    if (this.#watchingSteps === on) {
      return;
    }
    this.#watchingSteps = on;
    this.#syncViews();
  }

  #armReveal(recipe: Recipe): void {
    const registry = this.registry;
    if (registry === null) {
      return;
    }
    const built = build(recipe, registry);
    this.#revealWaiting = { seq: ++this.#revealSeq, mode: revealFor(recipe, built, registry) };
  }

  #print(recipe: Recipe): void {
    const picture = this.output.get();
    if (picture === null || typeof document === "undefined") {
      return;
    }
    const image = thumbnail(pictureCanvas(picture), 320, picture.scale);
    if (image === null) {
      return;
    }
    this.prints.set([{ id: ++this.#printNext, recipe, image }, ...this.prints.get()].slice(0, maxPrints));
  }

  #sync(): void {
    const open = this.open.get();
    const registry = this.registry;
    if (open === null || registry === null || !this.session.hasAsset(open.recipe.source.asset)) {
      return;
    }
    const built = build(open.recipe, registry);
    if (open.built === null || JSON.stringify(open.built.project) !== JSON.stringify(built.project)) {
      const clock = clockOf(built);
      const was = this.clock.get();
      if (clock.frames !== was.frames || !sameTime(clock.fps, was.fps)) {
        this.clock.set(clock);
        this.playhead.set(Math.min(this.playhead.get(), clock.frames - 1));
        if (clock.frames <= 1) {
          this.pause();
        }
      }
      this.open.set({ ...open, built });
      this.session.setProject(built.project);
      this.pending.set(true);
      const failures = new Map<string, string>();
      for (const id of built.broken) {
        failures.set(id, "broken");
      }
      this.failures.set(failures);
    }
    this.#syncViews();
  }

  #syncViews(): void {
    const built = this.open.get()?.built ?? null;
    if (built === null) {
      return;
    }
    const time = this.#time();
    if (!this.playing.get()) {
      this.#stepTime = time;
    }
    const output = specOf(built.output, time);
    if (this.#outputView === null) {
      this.#outputView = this.session.openView(output, {
        picture: (picture) => {
          this.#received(picture);
        },
        failed: (failure) => {
          this.#failed(failure);
        },
      });
    } else {
      this.#outputView.update(output);
    }
    const before = specOf(built.before, time);
    if (this.#beforeView === null) {
      this.#beforeView = this.session.openView(before, {
        picture: (picture) => {
          this.before.set(picture);
        },
      });
    } else {
      this.#beforeView.update(before);
    }
    // The pipeline shows the image as it comes in, then every step but the last, which is the work.
    const wanted = new Map(
      this.#watchingSteps
        ? [
            [sourceNode, { node: sourceNode, port: "image" }] as const,
            ...built.targets.slice(0, -1).map((target) => [target.step, target.view] as const),
          ]
        : [],
    );
    for (const [step, view] of this.#stepViews) {
      if (!wanted.has(step)) {
        view.close();
        this.#stepViews.delete(step);
        const pictures = new Map(this.steps.get());
        pictures.delete(step);
        this.steps.set(pictures);
      }
    }
    for (const [step, target] of wanted) {
      const spec = specOf(target, this.#stepTime);
      const known = this.#stepViews.get(step);
      if (known === undefined) {
        this.#stepViews.set(
          step,
          this.session.openView(spec, {
            picture: (picture) => {
              this.steps.set(new Map(this.steps.get()).set(step, picture));
            },
          }),
        );
      } else {
        known.update(spec);
      }
    }
  }

  #received(picture: Picture): void {
    const waiting = this.#revealWaiting;
    if (waiting !== null) {
      this.#revealWaiting = null;
      this.reveal.set(waiting);
    }
    this.output.set(picture);
    this.timings.set(picture.header.timings);
    if (!picture.header.partial) {
      this.pending.set(false);
      if (this.playing.get() && sameTime(picture.header.time, this.#time() ?? undefined)) {
        this.#advance();
      }
      const broken = this.open.get()?.built?.broken ?? [];
      if (this.failures.get().size > broken.length) {
        this.failures.set(new Map(broken.map((id) => [id, "broken"])));
      }
      clearTimeout(this.#thumbTimer);
      this.#thumbTimer = setTimeout(() => {
        void this.#saveThumb(picture);
      }, 900);
    }
  }

  #failed(failure: ViewFailed): void {
    this.pending.set(false);
    this.pause();
    const node = failure.node ?? "";
    const step = node.replace(/^[cd]-/, "");
    this.failures.set(new Map(this.failures.get()).set(step === "" ? "*" : step, failure.message));
  }

  #save(): void {
    clearTimeout(this.#saveTimer);
    this.#saveTimer = setTimeout(() => {
      this.#saveNow();
    }, 400);
  }

  #saveNow(): void {
    clearTimeout(this.#saveTimer);
    const open = this.open.get();
    if (open === null) {
      return;
    }
    const work: Work = { ...open.work, recipe: open.base, updated: Date.now() };
    this.open.set({ ...open, work });
    void this.#library.then(async (library) => {
      const stored = await library.get(work.id);
      await library.put({ ...work, thumb: stored?.thumb ?? work.thumb });
      await this.#refresh();
    });
  }

  async #saveThumb(picture: Picture): Promise<void> {
    const open = this.open.get();
    if (open === null || typeof document === "undefined") {
      return;
    }
    const canvas = thumbnail(pictureCanvas(picture), 480, picture.scale);
    const blob = await new Promise<Blob | null>((resolve) => {
      if (canvas === null) {
        resolve(null);
      } else {
        canvas.toBlob(resolve, "image/png");
      }
    });
    if (blob === null) {
      return;
    }
    const library = await this.#library;
    const stored = await library.get(open.work.id);
    if (stored !== null) {
      await library.put({ ...stored, thumb: blob });
      await this.#refresh();
    }
  }
}
