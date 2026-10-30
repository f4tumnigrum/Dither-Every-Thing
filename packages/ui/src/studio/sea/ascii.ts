import { joints, type Shark, type SharkKind, type World } from "./world";

/**
 * Draws the sea as a grid of characters, as ascii-sharks does (see LICENSE here):
 *   1. a grid of cells in the water's color, its lines barely there;
 *   2. a wake that spreads where things swim, lighting cells with dots;
 *   3. each fish a dash in a cell of its own, glinting on hard turns;
 *   4. the sharks, cell by cell, with edges sampled finely: grey blocks shaded by the light, dense
 *      characters on them, and now and then a cell shimmering in an accent color;
 *   5. lettering, set in the same cells the same way, which the sharks pass over.
 * In the dark it is the original's black water; on a light theme, ink on the theme's paper.
 */

type Rgb = readonly [number, number, number];

const levels = 6;
const fishAlphas = [0.28, 0.42, 0.58, 0.74, 0.9];
const accents = ["#e0892c", "#e03a32", "#b44ae0", "#33c8cc", "#3cb54a", "#3150e8", "#d9c14a"];

// Sparse characters on bright skin and dense ones in shadow, so the texture follows the shading.
const skinRamp = ":;t%SX8#@";
const finGlyphs = "%;tS:";
const ridgeGlyphs = "@8%";
const edgeHeavy = ":;";
const edgeLight = ".',`";
const markGlyphs = "#%@";

const flagBody = 1;
const flagEdge = 2;
const flagFin = 3;
const flagRidge = 4;
const flagEye = 5;
/** Dark markings: a tiger's bars, a zebra shark's spots. */
const flagMark = 6;

/** Where a cell is sampled, besides its centre, for its edge to be smooth. */
const subsamples = [0.25, 0.3, 0.75, 0.3, 0.25, 0.72, 0.75, 0.72];

function clamp(value: number, low: number, high: number): number {
  return value < low ? low : value > high ? high : value;
}

function smoothstep(e0: number, e1: number, x: number): number {
  const t = clamp((x - e0) / (e1 - e0), 0, 1);
  return t * t * (3 - 2 * t);
}

/** A cheap integer hash to [0, 1): the same cell always gets the same character. */
function hash3(x: number, y: number, z: number): number {
  let h = Math.imul(x | 0, 374761393) ^ Math.imul(y | 0, 668265263) ^ Math.imul(z | 0, 1442695041);
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  h ^= h >>> 16;
  return (h >>> 0) / 4294967296;
}

/** The colors the sea is drawn in. */
export interface Palette {
  /** The water, behind everything. */
  readonly ground: Rgb;
  readonly grid: string;
  readonly wake: Rgb;
  readonly fish: Rgb;
  /** A grey of the sharks, as it would be in the dark, as it is drawn here. */
  readonly level: (level: number) => number;
  /** An edge character's grey, as the shark covers more of its cell. */
  readonly edge: (coverage: number) => number;
  /** The character carved into a block of skin. */
  readonly carved: (shade: number) => string;
  /** A marking's character. */
  readonly mark: number;
}

/** The original's black water, or ink on `ground` when it is light. */
export function paletteOf(ground: Rgb): Palette {
  const light = (0.2126 * ground[0] + 0.7152 * ground[1] + 0.0722 * ground[2]) / 255 > 0.45;
  if (!light) {
    return {
      ground,
      grid: "rgba(255,255,255,0.055)",
      wake: [110, 230, 255],
      fish: [230, 238, 255],
      level: (level) => level,
      edge: (coverage) => 70 + coverage * 80,
      carved: (shade) => (shade > 0.55 ? "#0e0f13" : "#1b1d24"),
      mark: 70,
    };
  }
  return {
    ground,
    grid: "rgba(0,0,0,0.06)",
    wake: [0, 132, 170],
    fish: [22, 28, 40],
    // The same light on the backs, held well below the paper so that a lit fin still shows.
    level: (level) => 40 + level * 0.72,
    edge: (coverage) => 150 - coverage * 70,
    carved: (shade) => (shade > 0.55 ? "#0e0f13" : "#ececef"),
    mark: 150,
  };
}

/** Words to set in the sea, each where the page has laid it out, in CSS pixels over the canvas. */
export interface Lettering {
  /** A CSS font, as for a canvas. */
  readonly font: string;
  readonly letterSpacing: string;
  /** Each word's text, its left and the top of its line box. */
  readonly words: readonly { readonly text: string; readonly x: number; readonly top: number }[];
}

function rgb(r: number, g: number, b: number): string {
  return `rgb(${String(Math.round(clamp(r, 0, 255)))},${String(Math.round(clamp(g, 0, 255)))},${String(Math.round(clamp(b, 0, 255)))})`;
}

/** The classic shark's half width from above at `s`, snout nought to tail one, as a fraction of its length. */
function classicHalfWidth(s: number): number {
  if (s < 0.13) {
    return 0.09 * Math.pow(Math.sin(((s / 0.13) * Math.PI) / 2), 0.95);
  }
  if (s < 0.3) {
    return 0.09 + 0.016 * smoothstep(0.13, 0.3, s);
  }
  if (s < 0.84) {
    return 0.019 + 0.087 * Math.pow(1 - (s - 0.3) / 0.54, 1.25);
  }
  const k = (s - 0.84) / 0.16;
  return 0.019 * (1 - k) + 0.012 * Math.sin(k * Math.PI);
}

/** A shark's outline and fins, as fractions of its length. */
interface Shape {
  readonly halfWidth: (s: number) => number;
  /** The pectoral fins: front root, back root, where the tip is along the body, and its reach. */
  readonly pectoral: readonly [number, number, number, number];
  /** Pectorals with a sickle's hollow trailing edge. */
  readonly falcate: boolean;
  readonly pelvic: readonly [number, number, number, number];
  /** The forked tail's reach, or nought for a ribbon of a tail. */
  readonly caudal: number;
  readonly dorsal: readonly [number, number];
  readonly secondDorsal: readonly [number, number];
  /** A hammerhead's wing: half its span, how far its tips sweep back, its depth, and the notch in front. */
  readonly head?: { readonly span: number; readonly sweep: number; readonly depth: number; readonly notch: number };
  /** Null when the eyes are elsewhere: a hammerhead's are at the tips of its wing. */
  readonly eye: readonly [number, number] | null;
  readonly gills: readonly [number, number];
  /** What the skin's grey is multiplied by, red, green and blue. */
  readonly tint: Rgb;
}

const shapes: Readonly<Record<SharkKind, Shape>> = {
  classic: {
    halfWidth: classicHalfWidth,
    pectoral: [0.15, 0.43, 0.55, 0.26],
    falcate: true,
    pelvic: [0.57, 0.65, 0.69, 0.085],
    caudal: 0.085,
    dorsal: [0.33, 0.47],
    secondDorsal: [0.71, 0.76],
    eye: [0.1, 0.14],
    gills: [0.19, 0.29],
    tint: [0.92, 0.97, 1.05],
  },
  // A slim neck under a wide, swept-back wing, a tall first dorsal, a long upper tail. Bronze-olive.
  hammerhead: {
    halfWidth: (s) => {
      if (s < 0.06) {
        return 0.045;
      }
      if (s < 0.3) {
        return 0.045 + 0.061 * smoothstep(0.06, 0.3, s);
      }
      return classicHalfWidth(s) * 0.92;
    },
    head: { span: 0.17, sweep: 0.035, depth: 0.09, notch: 0 },
    pectoral: [0.17, 0.4, 0.5, 0.22],
    falcate: true,
    pelvic: [0.56, 0.63, 0.67, 0.075],
    caudal: 0.11,
    dorsal: [0.28, 0.44],
    secondDorsal: [0.7, 0.74],
    eye: null,
    gills: [0.16, 0.26],
    tint: [0.96, 0.98, 0.9],
  },
  // A blunt, square snout on a heavy body, barred across the back. Warm grey-brown.
  tiger: {
    halfWidth: (s) => {
      if (s < 0.13) {
        return 0.1 * Math.pow(Math.sin(((s / 0.13) * Math.PI) / 2), 0.45);
      }
      if (s < 0.3) {
        return 0.1 + 0.014 * smoothstep(0.13, 0.3, s);
      }
      if (s < 0.84) {
        return 0.019 + 0.095 * Math.pow(1 - (s - 0.3) / 0.54, 1.2);
      }
      const k = (s - 0.84) / 0.16;
      return 0.019 * (1 - k) + 0.012 * Math.sin(k * Math.PI);
    },
    pectoral: [0.15, 0.42, 0.53, 0.25],
    falcate: true,
    pelvic: [0.57, 0.65, 0.69, 0.085],
    caudal: 0.095,
    dorsal: [0.33, 0.46],
    secondDorsal: [0.71, 0.75],
    eye: [0.08, 0.12],
    gills: [0.19, 0.28],
    tint: [1.02, 0.95, 0.84],
  },
  // A short round head, the body done by half its length, then a long ribbon of a tail. Spotted sand.
  zebra: {
    halfWidth: (s) => {
      if (s < 0.1) {
        return 0.075 * Math.pow(Math.sin(((s / 0.1) * Math.PI) / 2), 0.7);
      }
      if (s < 0.28) {
        return 0.075 + 0.025 * smoothstep(0.1, 0.28, s);
      }
      if (s < 0.55) {
        return 0.022 + 0.078 * Math.pow(1 - (s - 0.28) / 0.27, 1.1);
      }
      const k = (s - 0.55) / 0.45;
      return 0.022 * (1 - k * k) + 0.012 * Math.sin(k * Math.PI);
    },
    pectoral: [0.12, 0.3, 0.36, 0.19],
    falcate: false,
    pelvic: [0.42, 0.48, 0.51, 0.065],
    caudal: 0,
    dorsal: [0.36, 0.44],
    secondDorsal: [0.49, 0.53],
    eye: [0.06, 0.09],
    gills: [0.13, 0.2],
    tint: [1.08, 0.97, 0.74],
  },
  // A broader, nearly straight wing notched in the middle, a towering first dorsal, cooler slate.
  greathammer: {
    halfWidth: (s) => {
      if (s < 0.05) {
        return 0.04;
      }
      if (s < 0.3) {
        return 0.04 + 0.07 * smoothstep(0.05, 0.3, s);
      }
      return classicHalfWidth(s) * 0.95;
    },
    head: { span: 0.21, sweep: 0.006, depth: 0.085, notch: 0.014 },
    pectoral: [0.16, 0.38, 0.49, 0.24],
    falcate: true,
    pelvic: [0.55, 0.62, 0.67, 0.085],
    caudal: 0.13,
    dorsal: [0.24, 0.45],
    secondDorsal: [0.68, 0.74],
    eye: null,
    gills: [0.15, 0.25],
    tint: [0.86, 0.93, 1.02],
  },
  // A long conical snout, a torpedo narrowing hard to the tail, a tall crescent tail. Metallic indigo.
  mako: {
    halfWidth: (s) => {
      if (s < 0.17) {
        return 0.088 * Math.pow(Math.sin(((s / 0.17) * Math.PI) / 2), 1.5);
      }
      if (s < 0.32) {
        return 0.088 + 0.012 * smoothstep(0.17, 0.32, s);
      }
      if (s < 0.86) {
        return 0.014 + 0.086 * Math.pow(1 - (s - 0.32) / 0.54, 1.45);
      }
      const k = (s - 0.86) / 0.14;
      return 0.014 * (1 - k) + 0.01 * Math.sin(k * Math.PI);
    },
    pectoral: [0.18, 0.4, 0.5, 0.21],
    falcate: true,
    pelvic: [0.58, 0.64, 0.68, 0.06],
    caudal: 0.13,
    dorsal: [0.34, 0.45],
    secondDorsal: [0.76, 0.79],
    eye: [0.11, 0.15],
    gills: [0.2, 0.3],
    tint: [0.78, 0.9, 1.2],
  },
  // A compact front half, then the upper tail lobe as a whip as long as the shark. Bronze-violet.
  thresher: {
    halfWidth: (s) => {
      if (s < 0.08) {
        return 0.07 * Math.pow(Math.sin(((s / 0.08) * Math.PI) / 2), 0.75);
      }
      if (s < 0.2) {
        return 0.07 + 0.02 * smoothstep(0.08, 0.2, s);
      }
      if (s < 0.48) {
        return 0.012 + 0.078 * Math.pow(1 - (s - 0.2) / 0.28, 1.3);
      }
      const k = (s - 0.48) / 0.52;
      return 0.012 * (1 - k) + 0.006 * Math.sin(k * Math.PI * 0.9) + 0.002;
    },
    pectoral: [0.12, 0.27, 0.36, 0.2],
    falcate: true,
    pelvic: [0.37, 0.41, 0.44, 0.045],
    caudal: 0,
    dorsal: [0.24, 0.32],
    secondDorsal: [0.45, 0.47],
    eye: [0.05, 0.1],
    gills: [0.11, 0.18],
    tint: [1.0, 0.9, 1.08],
  },
  // A blunt broad head, a heavy flat body with both dorsals far back, paddle fins. Tawny brown.
  nurse: {
    halfWidth: (s) => {
      if (s < 0.08) {
        return 0.085 * Math.pow(Math.sin(((s / 0.08) * Math.PI) / 2), 0.4);
      }
      if (s < 0.3) {
        return 0.085 + 0.02 * smoothstep(0.08, 0.3, s);
      }
      if (s < 0.72) {
        return 0.022 + 0.083 * Math.pow(1 - (s - 0.3) / 0.42, 1.1);
      }
      const k = (s - 0.72) / 0.28;
      return 0.022 * (1 - k * k) + 0.014 * Math.sin(k * Math.PI);
    },
    pectoral: [0.16, 0.34, 0.4, 0.17],
    falcate: false,
    pelvic: [0.45, 0.52, 0.55, 0.075],
    caudal: 0,
    dorsal: [0.5, 0.58],
    secondDorsal: [0.63, 0.69],
    eye: [0.05, 0.075],
    gills: [0.14, 0.22],
    tint: [1.1, 0.96, 0.76],
  },
};

const kinds = Object.keys(shapes) as SharkKind[];

function inTriangle(px: number, py: number, ax: number, ay: number, bx: number, by: number, cx: number, cy: number) {
  const d1 = (px - bx) * (ay - by) - (ax - bx) * (py - by);
  const d2 = (px - cx) * (by - cy) - (bx - cx) * (py - cy);
  const d3 = (px - ax) * (cy - ay) - (cx - ax) * (py - ay);
  return !((d1 < 0 || d2 < 0 || d3 < 0) && (d1 > 0 || d2 > 0 || d3 > 0));
}

export class AsciiRenderer {
  readonly #canvas: HTMLCanvasElement;
  readonly #g: CanvasRenderingContext2D;
  /** The water and its grid, drawn once for each size and palette. */
  readonly #ground = document.createElement("canvas");
  #palette: Palette = paletteOf([0, 0, 0]);
  #dpr = 1;
  #cw = 12;
  #ch = 18;
  #columns = 0;
  #rows = 0;
  #font = "ui-monospace, Menlo, monospace";

  #energy = new Float32Array(0);
  #spare = new Float32Array(0);
  #heat = new Float32Array(0);
  /** The cells lit by the wake this frame, by how brightly. */
  readonly #wakeCells: number[][] = Array.from({ length: levels }, () => []);
  #wakeStyles: readonly string[] = [];

  #flag = new Uint8Array(0);
  #shade = new Float32Array(0);
  #key = new Uint32Array(0);
  #depth = new Float32Array(0);
  #kind = new Uint8Array(0);
  readonly #spine = new Float32Array(joints * 2);
  readonly #arc = new Float32Array(joints);
  #arcTotal = 1;
  #shape: Shape = shapes.classic;
  #sharkId = 0;
  #finLeft = 0;
  #finRight = 0;
  // What the last sample found, kept here rather than made anew for every sample.
  #hitFlag = 0;
  #hitShade = 0;
  #hitS = 0;
  #hitV = 0;
  #hitDistance = 0;

  /** What is lettered in the sea, and the cells it sets, with how each is set; made once for each size. */
  #lettering: Lettering | null = null;
  #letterCells = new Int32Array(0);
  #letterFlags = new Uint8Array(0);
  #letterShades = new Float32Array(0);
  #letterKeys = new Uint32Array(0);

  /** The cells holding a fish this frame, stamped with the frame; dots and sharks keep out of them. */
  #fishStamp = new Uint32Array(0);
  #frame = 0;
  readonly #fishCells: number[][] = fishAlphas.map(() => []);
  #fishStyles: readonly string[] = [];

  constructor(canvas: HTMLCanvasElement) {
    const g = canvas.getContext("2d", { alpha: false });
    if (g === null) {
      throw new Error("no 2D canvas");
    }
    this.#canvas = canvas;
    this.#g = g;
    this.setPalette(this.#palette);
  }

  get cellWidth(): number {
    return this.#cw;
  }

  get cellHeight(): number {
    return this.#ch;
  }

  setFont(family: string): void {
    if (family !== "") {
      this.#font = family;
    }
  }

  setPalette(palette: Palette): void {
    this.#palette = palette;
    const [wr, wg, wb] = palette.wake;
    const [fr, fg, fb] = palette.fish;
    this.#wakeStyles = Array.from(
      { length: levels },
      (_, l) => `rgba(${String(wr)},${String(wg)},${String(wb)},${((l + 1) / levels).toFixed(3)})`,
    );
    this.#fishStyles = fishAlphas.map((a) => `rgba(${String(fr)},${String(fg)},${String(fb)},${String(a)})`);
    if (this.#columns > 0) {
      this.#paintGround();
    }
  }

  resize(width: number, height: number, dpr: number): void {
    const columns = this.#columns;
    const rows = this.#rows;
    this.#dpr = dpr;
    this.#cw = clamp(Math.round(width / 124), 8, 13);
    this.#ch = Math.round(this.#cw * 1.45);
    this.#columns = Math.ceil(width / this.#cw);
    this.#rows = Math.ceil(height / this.#ch);
    this.#canvas.width = Math.round(width * dpr);
    this.#canvas.height = Math.round(height * dpr);
    this.#ground.width = this.#canvas.width;
    this.#ground.height = this.#canvas.height;
    const n = this.#columns * this.#rows;
    if (this.#columns !== columns || this.#rows !== rows) {
      this.#energy = new Float32Array(n);
      this.#spare = new Float32Array(n);
      this.#heat = new Float32Array(n);
      this.#flag = new Uint8Array(n);
      this.#shade = new Float32Array(n);
      this.#key = new Uint32Array(n);
      this.#depth = new Float32Array(n);
      this.#kind = new Uint8Array(n);
      this.#fishStamp = new Uint32Array(n);
    }
    this.#paintGround();
    this.#setLetters();
  }

  /** Sets `lettering` in the cells, or takes it away. */
  setLettering(lettering: Lettering | null): void {
    this.#lettering = lettering;
    this.#setLetters();
  }

  /**
   * Draws the words once, off screen, and samples every cell over them as a shark's are: cells the
   * letters cover become skin, cells they only touch their edge. Skin is lit as if each stroke were
   * round and the light above it, so the top of a stroke is bright and its underside in shadow.
   */
  #setLetters(): void {
    const lettering = this.#lettering;
    const columns = this.#columns;
    const rows = this.#rows;
    const cw = this.#cw;
    const ch = this.#ch;
    this.#letterCells = new Int32Array(0);
    if (lettering === null || columns === 0 || lettering.words.length === 0) {
      return;
    }
    const width = columns * cw;
    const height = rows * ch;
    const mask = document.createElement("canvas");
    mask.width = width;
    mask.height = height;
    const g = mask.getContext("2d", { willReadFrequently: true });
    if (g === null) {
      return;
    }
    g.font = lettering.font;
    g.letterSpacing = lettering.letterSpacing;
    g.textBaseline = "alphabetic";
    g.fillStyle = "#000";
    let left = width;
    let top = height;
    let right = 0;
    let bottom = 0;
    for (const word of lettering.words) {
      const metrics = g.measureText(word.text);
      const baseline = word.top + metrics.fontBoundingBoxAscent;
      g.fillText(word.text, word.x, baseline);
      left = Math.min(left, word.x - metrics.actualBoundingBoxLeft);
      right = Math.max(right, word.x + metrics.actualBoundingBoxRight);
      top = Math.min(top, baseline - metrics.actualBoundingBoxAscent);
      bottom = Math.max(bottom, baseline + metrics.actualBoundingBoxDescent);
    }
    const c0 = clamp(Math.floor(left / cw) - 1, 0, columns - 1);
    const c1 = clamp(Math.ceil(right / cw) + 1, 0, columns - 1);
    const r0 = clamp(Math.floor(top / ch) - 1, 0, rows - 1);
    const r1 = clamp(Math.ceil(bottom / ch) + 1, 0, rows - 1);
    if (c0 > c1 || r0 > r1) {
      return;
    }
    const x0 = c0 * cw;
    const y0 = r0 * ch;
    const span = (c1 - c0 + 1) * cw;
    const pixels = g.getImageData(x0, y0, span, (r1 - r0 + 1) * ch).data;
    const inked = (x: number, y: number): boolean =>
      (pixels[(Math.floor(y - y0) * span + Math.floor(x - x0)) * 4 + 3] ?? 0) > 127;

    // Which cells are skin, which are edge, and how much of each edge is covered.
    const across = c1 - c0 + 1;
    const flags = new Uint8Array(across * (r1 - r0 + 1));
    const coverage = new Float32Array(flags.length);
    for (let r = r0; r <= r1; r++) {
      for (let c = c0; c <= c1; c++) {
        const x = c * cw;
        const y = r * ch;
        const centre = inked(x + cw / 2, y + ch / 2);
        let hits = centre ? 1 : 0;
        for (let k = 0; k < subsamples.length; k += 2) {
          if (inked(x + (subsamples[k] ?? 0.5) * cw, y + (subsamples[k + 1] ?? 0.5) * ch)) {
            hits++;
          }
        }
        const j = (r - r0) * across + (c - c0);
        coverage[j] = hits / 5;
        flags[j] = hits === 0 ? 0 : centre && hits >= 3 ? flagBody : flagEdge;
      }
    }
    const skin = (c: number, r: number): boolean =>
      c >= c0 && c <= c1 && r >= r0 && r <= r1 && flags[(r - r0) * across + (c - c0)] === flagBody;
    /** How many cells of skin run from `c`, `r` in the direction `dc`, `dr`, itself not counted. */
    const run = (c: number, r: number, dc: number, dr: number): number => {
      let n = 0;
      while (skin(c + dc * (n + 1), r + dr * (n + 1))) {
        n++;
      }
      return n;
    };

    const cells: number[] = [];
    const cellFlags: number[] = [];
    const shades: number[] = [];
    const keys: number[] = [];
    for (let r = r0; r <= r1; r++) {
      for (let c = c0; c <= c1; c++) {
        const j = (r - r0) * across + (c - c0);
        const flag = flags[j] ?? 0;
        if (flag === 0) {
          continue;
        }
        let shade = coverage[j] ?? 0;
        if (flag === flagBody) {
          // Across the stroke the narrow way: bright where the light comes from, dark on the far side.
          const up = run(c, r, 0, -1);
          const down = run(c, r, 0, 1);
          const before = run(c, r, -1, 0);
          const after = run(c, r, 1, 0);
          const tall = up + down;
          const wide = before + after;
          const along = tall <= wide ? (tall === 0 ? 0.5 : up / tall) : wide === 0 ? 0.5 : before / wide;
          shade = clamp(0.92 - 0.62 * along + (hash3(c, r, 211) - 0.5) * 0.12, 0.08, 1);
        }
        cells.push(r * columns + c);
        cellFlags.push(flag);
        shades.push(shade);
        keys.push((hash3(c, r, 977) * 4294967295) >>> 0);
      }
    }
    this.#letterCells = Int32Array.from(cells);
    this.#letterFlags = Uint8Array.from(cellFlags);
    this.#letterShades = Float32Array.from(shades);
    this.#letterKeys = Uint32Array.from(keys);
  }

  /** The water, and a grid of faint lines on device pixels. */
  #paintGround(): void {
    const g = this.#ground.getContext("2d");
    if (g === null) {
      return;
    }
    const dpr = this.#dpr;
    const width = this.#ground.width;
    const height = this.#ground.height;
    const [r, gr, b] = this.#palette.ground;
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.fillStyle = rgb(r, gr, b);
    g.fillRect(0, 0, width, height);
    g.strokeStyle = this.#palette.grid;
    g.lineWidth = 1;
    g.beginPath();
    for (let c = 0; c <= this.#columns; c++) {
      const x = Math.round(c * this.#cw * dpr) + 0.5;
      g.moveTo(x, 0);
      g.lineTo(x, height);
    }
    for (let row = 0; row <= this.#rows; row++) {
      const y = Math.round(row * this.#ch * dpr) + 0.5;
      g.moveTo(0, y);
      g.lineTo(width, y);
    }
    g.stroke();
  }

  render(world: World, dt: number): void {
    const g = this.#g;
    if (this.#columns === 0) {
      return;
    }
    const t = world.time;
    this.#consume(world);
    this.#rasterizeSharks(world.sharks, t);
    this.#deposit(world);
    this.#diffuse(dt);

    g.setTransform(1, 0, 0, 1, 0, 0);
    g.drawImage(this.#ground, 0, 0);
    g.setTransform(this.#dpr, 0, 0, this.#dpr, 0, 0);
    this.#markFish(world);
    this.#drawWake();
    g.font = `600 ${String(Math.round(this.#ch * 0.74))}px ${this.#font}`;
    g.textAlign = "center";
    g.textBaseline = "middle";
    this.#drawHeat();
    this.#drawFish();
    this.#drawSharks(t);
  }

  // The world, into the fields.

  #cellIndex(x: number, y: number): number {
    const c = Math.floor(x / this.#cw);
    const r = Math.floor(y / this.#ch);
    if (c < 0 || r < 0 || c >= this.#columns || r >= this.#rows) {
      return -1;
    }
    return r * this.#columns + c;
  }

  #stamp(field: Float32Array, x: number, y: number, radius: number, amount: number): void {
    const c0 = Math.floor(x / this.#cw);
    const r0 = Math.floor(y / this.#ch);
    for (let r = r0 - radius; r <= r0 + radius; r++) {
      for (let c = c0 - radius; c <= c0 + radius; c++) {
        const d = Math.hypot(c - c0, (r - r0) * 1.4);
        if (c < 0 || r < 0 || c >= this.#columns || r >= this.#rows || d > radius + 0.5) {
          continue;
        }
        const i = r * this.#columns + c;
        field[i] = Math.min(1.6, (field[i] ?? 0) + amount * (1 - d / (radius + 1)));
      }
    }
  }

  #consume(world: World): void {
    for (const ripple of world.ripples) {
      if (ripple.kind === "eat") {
        this.#stamp(this.#heat, ripple.x, ripple.y, 2, 1);
        this.#stamp(this.#energy, ripple.x, ripple.y, 3, 0.9);
      } else {
        this.#stamp(this.#energy, ripple.x, ripple.y, 6, 1.4);
      }
    }
    world.ripples.length = 0;
  }

  #deposit(world: World): void {
    const energy = this.#energy;
    for (const fish of world.fish) {
      const i = fish.alive ? this.#cellIndex(fish.x, fish.y) : -1;
      if (i >= 0) {
        energy[i] = Math.min(1.6, (energy[i] ?? 0) + 0.012 + fish.alarm * 0.03);
      }
    }
    for (const shark of world.sharks) {
      // The tail sweeps the most water.
      for (let k = joints - 6; k < joints; k++) {
        const i = this.#cellIndex(shark.spine[k * 2] ?? 0, shark.spine[k * 2 + 1] ?? 0);
        if (i >= 0) {
          energy[i] = Math.min(1.6, (energy[i] ?? 0) + 0.05 + shark.speed * 0.0012);
        }
      }
    }
    if (world.pointer !== null) {
      this.#stamp(energy, world.pointer.x, world.pointer.y, 1, 0.08);
    }
  }

  /** Blurs and fades the wake, so that it spreads out like ripples and is gone. */
  #diffuse(dt: number): void {
    const columns = this.#columns;
    const rows = this.#rows;
    const energy = this.#energy;
    const out = this.#spare;
    const fade = Math.exp(-dt * 1.5);
    for (let r = 0; r < rows; r++) {
      for (let c = 0; c < columns; c++) {
        const i = r * columns + c;
        const here = energy[i] ?? 0;
        const left = c > 0 ? (energy[i - 1] ?? 0) : here;
        const right = c < columns - 1 ? (energy[i + 1] ?? 0) : here;
        const up = r > 0 ? (energy[i - columns] ?? 0) : here;
        const down = r < rows - 1 ? (energy[i + columns] ?? 0) : here;
        out[i] = (here * 4 + left + right + up + down) * 0.125 * fade;
      }
    }
    this.#energy = out;
    this.#spare = energy;
    const cooling = Math.exp(-dt * 2.2);
    for (let i = 0; i < this.#heat.length; i++) {
      this.#heat[i] = (this.#heat[i] ?? 0) * cooling;
    }
  }

  // The sharks.

  /**
   * Measures one point against the shark being drawn, whose spine is built: `s` along it, snout nought
   * to tail one, and `v` across. Leaves what it found in the hit fields, and says whether it is on it.
   */
  #sample(px: number, py: number, length: number): boolean {
    const spine = this.#spine;
    const arc = this.#arc;
    let best = Infinity;
    let bestS = 0;
    let bestSign = 1;
    let bestNx = 0;
    let bestNy = 0;
    for (let k = 0; k < joints - 1; k++) {
      const ax = spine[k * 2] ?? 0;
      const ay = spine[k * 2 + 1] ?? 0;
      const sx = (spine[(k + 1) * 2] ?? 0) - ax;
      const sy = (spine[(k + 1) * 2 + 1] ?? 0) - ay;
      const len2 = sx * sx + sy * sy || 1;
      const u = clamp(((px - ax) * sx + (py - ay) * sy) / len2, 0, 1);
      const qx = ax + sx * u;
      const qy = ay + sy * u;
      const d2 = (px - qx) ** 2 + (py - qy) ** 2;
      if (d2 < best) {
        best = d2;
        const len = Math.sqrt(len2);
        bestS = ((arc[k] ?? 0) + u * len) / this.#arcTotal;
        bestSign = sx * (py - ay) - sy * (px - ax) >= 0 ? 1 : -1;
        bestNx = (-sy / len) * bestSign;
        bestNy = (sx / len) * bestSign;
      }
    }

    const a = Math.sqrt(best);
    const s = bestS;
    const u = s * length;
    const shape = this.#shape;
    const w = shape.halfWidth(s) * length;
    this.#hitDistance = a;
    this.#hitS = s;
    this.#hitV = a * bestSign;

    const head = shape.head;
    if (head !== undefined && u < length * (head.sweep + head.depth + head.notch)) {
      // A wide wing across the snout, its tips swept back to the eyes, a shallow notch in front.
      const r = a / (length * head.span);
      const front = length * head.sweep * r * r + length * head.notch * Math.max(0, 1 - r / 0.14);
      // Nearly full depth out to the tips, so the wing reads as a bar and not a line.
      const depth = length * head.depth * (1 - 0.2 * r ** 4);
      if (r <= 1 && u >= front && u <= front + depth) {
        this.#hitFlag = r > 0.84 ? flagEye : flagBody;
        this.#hitShade = r > 0.84 ? 0 : 0.62 - 0.2 * r + (u < front + length * 0.012 ? 0.1 : 0);
        return true;
      }
    }

    if (a <= w) {
      const across = a / (w || 1);
      // A rounded back lit from the top left: the flanks fall off into shadow.
      const facing = (bestNx * -0.6 + bestNy * -0.8) * across;
      let shade = 0.58 - across * across * 0.42 + facing * 0.26;
      let flag = flagBody;
      if (s > shape.dorsal[0] && s < shape.dorsal[1] && across < 0.3) {
        // The first dorsal fin, catching the light.
        flag = flagRidge;
        shade = 1;
      } else if (s > shape.secondDorsal[0] && s < shape.secondDorsal[1] && across < 0.4) {
        shade = Math.max(shade, 0.82);
      } else if (shape.eye !== null && s > shape.eye[0] && s < shape.eye[1] && across > 0.6) {
        flag = flagEye;
        shade = 0;
      } else if (s > shape.gills[0] && s < shape.gills[1] && across > 0.58) {
        // Five gill slits.
        if (Math.floor(((s - shape.gills[0]) / (shape.gills[1] - shape.gills[0])) * 5) % 2 === 0) {
          shade *= 0.45;
        }
      } else if (s < 0.05) {
        // A pale snout tip.
        shade = Math.max(shade, 0.7);
      } else if (shape === shapes.zebra && s > 0.08 && s < 0.55 && (across < 0.1 || Math.abs(across - 0.6) < 0.08)) {
        // Pale ridges down a zebra shark's back.
        shade = Math.max(shade, 0.8);
      } else if (this.#marked(s, a * bestSign, length, across)) {
        flag = flagMark;
      }
      this.#hitFlag = flag;
      this.#hitShade = shade;
      return true;
    }

    const tip = bestSign > 0 ? this.#finRight : this.#finLeft;
    const [p0, p1, p2] = shape.pectoral;
    if (
      inTriangle(u, a, length * p0, 0, length * p1, 0, length * p2, tip) &&
      // A sickle fin's trailing edge is hollow.
      !(
        shape.falcate &&
        inTriangle(u, a, length * p1, 0, length * (p1 + (p2 - p1) * 0.33), tip * 0.55, length * p2, tip)
      )
    ) {
      this.#hitFlag = this.#marked(s, a * bestSign, length, 0) ? flagMark : flagFin;
      this.#hitShade = 0.38 + 0.22 * (1 - clamp(a / tip, 0, 1));
      return true;
    }
    const [v0, v1, v2, vr] = shape.pelvic;
    if (
      inTriangle(u, a, length * v0, 0, length * v1, 0, length * v2, length * vr) ||
      // The forked tail.
      (shape.caudal > 0 && inTriangle(u, a, length * 0.86, 0, length * 0.95, 0, length, length * shape.caudal))
    ) {
      this.#hitFlag = flagFin;
      this.#hitShade = 0.36;
      return true;
    }
    return false;
  }

  /** Whether a point on the body, `s` along and `v` across, falls on a dark marking. */
  #marked(s: number, v: number, length: number, across: number): boolean {
    if (this.#shape === shapes.tiger) {
      // Wavy bars over the back half, fading out towards the head.
      if (s < 0.2 || s > 0.9 || across > 0.85) {
        return false;
      }
      const wobble = 0.35 * Math.sin((v / length) * 25 + s * 5);
      const bar = Math.sin(s * Math.PI * 2 * 9 + wobble);
      return bar > 0.65 - 0.5 * smoothstep(0.2, 0.42, s) + 0.4 * smoothstep(0.8, 0.9, s);
    }
    if (this.#shape === shapes.zebra) {
      // Leopard spots on a jittered grid, so they ride along with the skin.
      if (s < 0.07) {
        return false;
      }
      const gu = (s * length) / (length * 0.06);
      const gv = v / (length * 0.045);
      const cu = Math.floor(gu);
      const cv = Math.floor(gv);
      const jx = hash3(cu, cv, this.#sharkId) * 0.5 + 0.25;
      const jy = hash3(cu, cv, this.#sharkId + 11) * 0.5 + 0.25;
      return (gu - cu - jx) ** 2 + (gv - cv - jy) ** 2 < 0.08;
    }
    return false;
  }

  /**
   * Builds a smooth spine from the shark's, with the wave of its tail beat in it, then samples every
   * cell around it against its shape: cells it covers become skin, cells it only touches its edge.
   */
  #rasterizeSharks(sharks: readonly Shark[], t: number): void {
    const flags = this.#flag;
    const shades = this.#shade;
    const keys = this.#key;
    const depths = this.#depth;
    const kindOf = this.#kind;
    const spine = this.#spine;
    const arc = this.#arc;
    const cw = this.#cw;
    const ch = this.#ch;
    const columns = this.#columns;
    const rows = this.#rows;
    flags.fill(0);

    // The lettering first, so that a shark passing over it covers it.
    const letters = this.#letterCells;
    for (let k = 0; k < letters.length; k++) {
      const i = letters[k] ?? 0;
      const flag = this.#letterFlags[k] ?? 0;
      const shade = this.#letterShades[k] ?? 0;
      flags[i] = flag;
      shades[i] = flag === flagBody ? clamp(shade + (hash3(i, 3, Math.floor(t * 6)) - 0.5) * 0.06, 0, 1) : shade;
      keys[i] = this.#letterKeys[k] ?? 0;
      depths[i] = 1;
      kindOf[i] = 0;
    }

    for (const shark of sharks) {
      const length = shark.length;
      const nodes = shark.spine;
      const swim = clamp(shark.speed / 60, 0.4, 1.4);
      this.#shape = shapes[shark.kind];
      this.#sharkId = shark.id;
      const kind = kinds.indexOf(shark.kind);

      // A travelling wave down the body, growing towards the tail.
      for (let k = 0; k < joints; k++) {
        const s = k / (joints - 1);
        const a = Math.max(0, k - 1);
        const b = Math.min(joints - 1, k + 1);
        let tx = (nodes[a * 2] ?? 0) - (nodes[b * 2] ?? 0);
        let ty = (nodes[a * 2 + 1] ?? 0) - (nodes[b * 2 + 1] ?? 0);
        const tl = Math.hypot(tx, ty) || 1;
        tx /= tl;
        ty /= tl;
        const amplitude = length * 0.05 * (0.1 + 0.9 * Math.pow(s, 1.8)) * swim;
        const offset = amplitude * Math.sin(shark.phase - s * 5.2);
        spine[k * 2] = (nodes[k * 2] ?? 0) - ty * offset;
        spine[k * 2 + 1] = (nodes[k * 2 + 1] ?? 0) + tx * offset;
      }
      arc[0] = 0;
      for (let k = 1; k < joints; k++) {
        arc[k] =
          (arc[k - 1] ?? 0) +
          Math.hypot(
            (spine[k * 2] ?? 0) - (spine[(k - 1) * 2] ?? 0),
            (spine[k * 2 + 1] ?? 0) - (spine[(k - 1) * 2 + 1] ?? 0),
          );
      }
      this.#arcTotal = arc[joints - 1] || 1;

      // Banked into a turn, the inside fin draws in and the outside one spreads.
      const bank = clamp(shark.turn * 0.45, -0.35, 0.35);
      const flex = 1 + 0.06 * Math.sin(shark.phase * 0.5);
      const reachFin = this.#shape.pectoral[3];
      this.#finRight = length * reachFin * flex * (1 - bank);
      this.#finLeft = length * reachFin * flex * (1 + bank);

      let minX = Infinity;
      let minY = Infinity;
      let maxX = -Infinity;
      let maxY = -Infinity;
      for (let k = 0; k < joints; k++) {
        minX = Math.min(minX, spine[k * 2] ?? 0);
        maxX = Math.max(maxX, spine[k * 2] ?? 0);
        minY = Math.min(minY, spine[k * 2 + 1] ?? 0);
        maxY = Math.max(maxY, spine[k * 2 + 1] ?? 0);
      }
      const reach = length * 0.36;
      const c0 = Math.max(0, Math.floor((minX - reach) / cw));
      const c1 = Math.min(columns - 1, Math.floor((maxX + reach) / cw));
      const r0 = Math.max(0, Math.floor((minY - reach) / ch));
      const r1 = Math.min(rows - 1, Math.floor((maxY + reach) / ch));
      if (c0 > c1 || r0 > r1) {
        continue;
      }
      const skipBeyond = reach + Math.hypot(cw, ch);

      for (let r = r0; r <= r1; r++) {
        for (let c = c0; c <= c1; c++) {
          const x = c * cw;
          const y = r * ch;
          const centre = this.#sample(x + cw / 2, y + ch / 2, length);
          if (!centre && this.#hitDistance > skipBeyond) {
            continue;
          }
          const flag = this.#hitFlag;
          const shade = this.#hitShade;
          const s = this.#hitS;
          const v = this.#hitV;
          let hits = centre ? 1 : 0;
          for (let k = 0; k < subsamples.length; k += 2) {
            if (this.#sample(x + (subsamples[k] ?? 0.5) * cw, y + (subsamples[k + 1] ?? 0.5) * ch, length)) {
              hits++;
            }
          }
          if (hits === 0) {
            continue;
          }
          const coverage = hits / 5;
          const i = r * columns + c;
          // Keyed to the body, so that each character rides along with the skin.
          keys[i] = (hash3(Math.round(s * 52), Math.round(v / (cw * 0.9)), shark.id) * 4294967295) >>> 0;
          depths[i] = shark.depth;
          kindOf[i] = kind;
          if (centre && coverage >= 0.6) {
            flags[i] = flag;
            const flicker = (hash3(c, r, Math.floor(t * 6)) - 0.5) * 0.06;
            shades[i] = clamp(shade + flicker, 0, 1);
          } else {
            flags[i] = flagEdge;
            shades[i] = coverage;
          }
        }
      }
    }
  }

  #drawSharks(t: number): void {
    const g = this.#g;
    const cw = this.#cw;
    const ch = this.#ch;
    const columns = this.#columns;
    const n = columns * this.#rows;
    const palette = this.#palette;
    const [g0, g1, g2] = palette.ground;
    for (let i = 0; i < n; i++) {
      const flag = this.#flag[i] ?? 0;
      if (flag === 0) {
        continue;
      }
      const x = (i % columns) * cw;
      const y = Math.floor(i / columns) * ch;
      const key = this.#key[i] ?? 0;
      const shade = this.#shade[i] ?? 0;
      // Deeper sharks sink into the water: dimmer in the dark, paler on paper.
      const dim = 0.7 + 0.3 * (this.#depth[i] ?? 1);
      const [tr, tg, tb] = shapes[kinds[this.#kind[i] ?? 0] ?? "classic"].tint;
      // Colors roll again on a staggered clock, so that the hide shimmers.
      const tick = Math.floor(t * 2.4 + (key % 997) / 97);
      const roll = hash3(key, tick, 7);
      const accent = accents[key % accents.length] ?? "#ffffff";

      if (flag === flagEdge) {
        // A soft silhouette: no block, only a light character.
        const set = shade >= 0.5 ? edgeHeavy : edgeLight;
        const grey = palette.edge(shade);
        g.fillStyle =
          roll < 0.07
            ? accent
            : rgb(g0 + (grey * tr - g0) * dim, g1 + (grey * tg - g1) * dim, g2 + (grey * tb + 6 - g2) * dim);
        g.fillText(set[(key >>> 8) % set.length] ?? ".", x + cw / 2, y + ch / 2 + 1);
        continue;
      }

      let level: number;
      let glyph: string;
      if (flag === flagRidge) {
        level = 226;
        glyph = ridgeGlyphs[(key >>> 8) % ridgeGlyphs.length] ?? "@";
      } else if (flag === flagEye) {
        level = 12;
        glyph = "o";
      } else if (flag === flagMark) {
        level = 24 + shade * 22;
        glyph = markGlyphs[(key >>> 8) % markGlyphs.length] ?? "#";
      } else if (flag === flagFin) {
        level = 40 + shade * 120;
        glyph = finGlyphs[(key >>> 8) % finGlyphs.length] ?? "%";
      } else {
        level = 46 + shade * 160;
        const jitter = ((key >>> 4) % 3) - 1;
        glyph = skinRamp[clamp(Math.floor((1 - shade) * 8.99) + jitter, 0, skinRamp.length - 1)] ?? "S";
      }
      // The species' tint on the grey; the classic's is a cool blue-grey, a back seen through deep water.
      const tone = palette.level(level);
      g.fillStyle = rgb(g0 + (tone * tr - g0) * dim, g1 + (tone * tg - g1) * dim, g2 + (tone * tb + 4 - g2) * dim);
      g.fillRect(x + 1, y + 1, cw - 1, ch - 1);

      let color: string;
      if (flag === flagEye) {
        color = "#9aa0ad";
      } else if (flag === flagMark) {
        color = rgb(palette.mark * tr, palette.mark * tg, palette.mark * tb);
      } else if (roll < 0.09) {
        color = accent;
      } else if (roll < 0.13) {
        color = "#ffffff";
      } else {
        color = palette.carved(shade);
      }
      g.fillStyle = color;
      g.fillText(glyph, x + cw / 2, y + ch / 2 + 1);
    }
  }

  // The fish, the wake and the heat.

  /**
   * Puts each fish in a cell and sorts it by brightness: deep fish dim, near ones brighter, turning or
   * frightened ones glinting. Nearer fish take a cell first when two land in it.
   */
  #markFish(world: World): void {
    const stamp = this.#fishStamp;
    const frame = ++this.#frame;
    for (const cells of this.#fishCells) {
      cells.length = 0;
    }
    for (let pass = 0; pass < 2; pass++) {
      for (const fish of world.fish) {
        if (!fish.alive || (fish.depth > 0.78 ? 0 : 1) !== pass) {
          continue;
        }
        const i = this.#cellIndex(fish.x, fish.y);
        if (i < 0 || stamp[i] === frame || (this.#flag[i] ?? 0) !== 0) {
          continue;
        }
        stamp[i] = frame;
        const glint = clamp(Math.abs(fish.turn) / 3.5, 0, 1);
        const v = 0.3 + (0.4 * (fish.depth - 0.55)) / 0.45 + 0.3 * Math.max(glint, fish.alarm);
        this.#fishCells[clamp(Math.floor(v * fishAlphas.length), 0, fishAlphas.length - 1)]?.push(i);
      }
    }
  }

  #drawFish(): void {
    const g = this.#g;
    const cw = this.#cw;
    const ch = this.#ch;
    const columns = this.#columns;
    this.#fishCells.forEach((cells, b) => {
      if (cells.length === 0) {
        return;
      }
      g.fillStyle = this.#fishStyles[b] ?? "#fff";
      for (const i of cells) {
        g.fillText("-", (i % columns) * cw + cw / 2, Math.floor(i / columns) * ch + ch / 2 + 1);
      }
    });
  }

  /** Where a fish has been taken, a brief red-hot mark. */
  #drawHeat(): void {
    const g = this.#g;
    const columns = this.#columns;
    for (let i = 0; i < this.#heat.length; i++) {
      const h = this.#heat[i] ?? 0;
      if (h < 0.08) {
        continue;
      }
      g.fillStyle = h > 0.5 ? `rgba(255,120,60,${h.toFixed(2)})` : `rgba(220,40,40,${(h * 1.6).toFixed(2)})`;
      g.fillText(
        h > 0.6 ? "*" : "·",
        (i % columns) * this.#cw + this.#cw / 2,
        Math.floor(i / columns) * this.#ch + this.#ch / 2 + 1,
      );
    }
  }

  /** A dot, low and to the right in its cell, wherever the wake is strong. */
  #drawWake(): void {
    const g = this.#g;
    const cw = this.#cw;
    const ch = this.#ch;
    const columns = this.#columns;
    const energy = this.#energy;
    for (const cells of this.#wakeCells) {
      cells.length = 0;
    }
    for (let i = 0; i < energy.length; i++) {
      const e = energy[i] ?? 0;
      if (e <= 0.45 || (this.#flag[i] ?? 0) !== 0 || this.#fishStamp[i] === this.#frame) {
        continue;
      }
      this.#wakeCells[clamp(Math.floor((e - 0.45) * 5), 0, levels - 1)]?.push(i);
    }
    const size = Math.max(2, Math.round(cw * 0.19)) + 1;
    this.#wakeCells.forEach((cells, l) => {
      if (cells.length === 0) {
        return;
      }
      g.fillStyle = this.#wakeStyles[l] ?? "#fff";
      for (const i of cells) {
        const x = Math.round((i % columns) * cw + cw * 0.66 - size / 2);
        const y = Math.round(Math.floor(i / columns) * ch + ch * 0.64 - size / 2);
        g.fillRect(x, y, size, size);
      }
    });
  }
}
