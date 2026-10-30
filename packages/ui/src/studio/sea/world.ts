/**
 * The sea of the start: schools of small fish and the sharks that hunt them, after ascii-sharks by
 * drewdi (https://github.com/stackedlol/ascii-sharks, MIT License; the notice is in LICENSE here).
 *
 * Fish are boids. They keep their distance, their pace and their school, see everywhere but straight
 * behind, and pass alarm on to the fish around them, so that a school bolts as one when only its edge
 * has seen the shark, breaking to either side of its path. Sharks wander and patrol, chase stragglers
 * when they are hungry, and their bodies follow their heads along a spine that bends but never folds.
 * Everything is measured in CSS pixels and seconds.
 */

const tau = Math.PI * 2;

/** The joints along a shark's spine, snout first. */
export const joints = 20;

export type SharkKind = "classic" | "hammerhead" | "zebra" | "tiger" | "greathammer" | "mako" | "thresher" | "nurse";

/** A shark to put in the water, `size` relative to the biggest. */
export interface SharkSpec {
  readonly kind: SharkKind;
  readonly size: number;
}

/** Four of the same shark at different depths. */
const roster: readonly SharkSpec[] = [
  { kind: "classic", size: 1 },
  { kind: "classic", size: 0.7 },
  { kind: "classic", size: 0.84 },
  { kind: "classic", size: 0.77 },
];

/** A kind of small fish, and how its schools hold together. */
interface Kind {
  readonly cruise: number;
  readonly fastest: number;
  readonly slowest: number;
  /** How often a new school is of this kind, relative to the others. */
  readonly odds: number;
  readonly school: readonly [number, number];
  /** Personal space across and along the water, in cells of the grid, so that every fish gets a cell. */
  readonly room: readonly [number, number];
  readonly align: number;
  readonly cohere: number;
  readonly jitter: number;
  /** A pull around the school's own centre; above nought, the school turns into a bait ball. */
  readonly mill: number;
  /** How much rising and sinking is damped: fish mostly swim level. */
  readonly level: number;
}

const kinds: readonly Kind[] = [
  // Sardines mill into balls; anchovies stream in ribbons; gobies swarm loosely.
  {
    cruise: 36,
    fastest: 64,
    slowest: 18,
    odds: 3,
    school: [18, 28],
    room: [1.8, 1.1],
    align: 1.6,
    cohere: 1.6,
    jitter: 40,
    mill: 70,
    level: 0.5,
  },
  {
    cruise: 46,
    fastest: 78,
    slowest: 22,
    odds: 3,
    school: [20, 32],
    room: [1.5, 1],
    align: 3.2,
    cohere: 0.45,
    jitter: 30,
    mill: 0,
    level: 1.4,
  },
  {
    cruise: 40,
    fastest: 70,
    slowest: 20,
    odds: 3,
    school: [12, 20],
    room: [2, 1.1],
    align: 2.4,
    cohere: 1.1,
    jitter: 35,
    mill: 0,
    level: 1.6,
  },
  {
    cruise: 32,
    fastest: 60,
    slowest: 16,
    odds: 2,
    school: [5, 9],
    room: [2.6, 1.3],
    align: 2,
    cohere: 0.9,
    jitter: 25,
    mill: 0,
    level: 2,
  },
  {
    cruise: 26,
    fastest: 56,
    slowest: 10,
    odds: 1,
    school: [8, 12],
    room: [1.4, 1.1],
    align: 0.35,
    cohere: 1.4,
    jitter: 110,
    mill: 0,
    level: 0.3,
  },
];

const totalOdds = kinds.reduce((total, kind) => total + kind.odds, 0);

export interface Fish {
  x: number;
  y: number;
  vx: number;
  vy: number;
  kind: number;
  /** Nought when calm, one when bolting; it passes to the fish around. */
  alarm: number;
  alive: boolean;
  /** When an eaten fish swims back in, as part of a new school. */
  returns: number;
  /** How fast it is turning, smoothed, in radians a second: hard turns glint. */
  turn: number;
  /** 0.55 deep to 1 near the surface. */
  depth: number;
  /** Which way its school mills. */
  mill: 1 | -1;
}

export interface Shark {
  readonly id: number;
  readonly kind: SharkKind;
  readonly length: number;
  /** The spine, snout first, as x0, y0, x1, y1, … */
  readonly spine: Float32Array;
  heading: number;
  speed: number;
  /** The tail beat, which sends a wave down the body. */
  phase: number;
  /** How fast it is turning, smoothed: it banks its fins into turns. */
  turn: number;
  hunger: number;
  wander: number;
  readonly orbit: 1 | -1;
  readonly radius: number;
  target: Fish | null;
  retarget: number;
  /** Nought deep and dim to one near the surface. */
  readonly depth: number;
}

/** Something that stirs the water: a fish taken, or a splash. */
export interface Ripple {
  readonly kind: "eat" | "splash";
  readonly x: number;
  readonly y: number;
}

const separation = 420;
const alignment = 1.4;
const cohesion = 1;
const flight = 1100;
/** Cosine of the edge of what a fish sees: about 127° to either side of where it heads. */
const sight = -0.6;

function clamp(value: number, low: number, high: number): number {
  return value < low ? low : value > high ? high : value;
}

function rand(low: number, high: number): number {
  return low + Math.random() * (high - low);
}

function randInt(low: number, high: number): number {
  return Math.floor(rand(low, high + 1));
}

/** The shortest signed angle from `a` to `b`. */
function angleBetween(a: number, b: number): number {
  let d = (b - a) % tau;
  if (d > Math.PI) {
    d -= tau;
  }
  if (d < -Math.PI) {
    d += tau;
  }
  return d;
}

function pickKind(): number {
  let r = Math.random() * totalOdds;
  for (let i = 0; i < kinds.length; i++) {
    r -= kinds[i]?.odds ?? 0;
    if (r <= 0) {
      return i;
    }
  }
  return 0;
}

/**
 * A current without sources or sinks, the curl of a slowly drifting stream function, so that it
 * moves the schools about without heaping them up in one corner.
 */
function current(x: number, y: number, t: number, out: { x: number; y: number }): void {
  const k1 = 1 / 260;
  const k2 = 1 / 310;
  const k3 = 1 / 190;
  const a = x * k1 + t * 0.07;
  const b = y * k2 - t * 0.05;
  const c = (x + y) * k3 + t * 0.11;
  out.x = (-k2 * Math.sin(a) * Math.sin(b) + 0.5 * k3 * Math.cos(c)) * 3400;
  out.y = (-k1 * Math.cos(a) * Math.cos(b) - 0.5 * k3 * Math.cos(c)) * 3400;
}

export class World {
  width = 0;
  height = 0;
  time = 0;
  readonly fish: Fish[] = [];
  readonly sharks: Shark[] = [];
  /** What stirred the water since it was last looked at. */
  readonly ripples: Ripple[] = [];
  /** The pointer over the sea, or null. */
  pointer: { readonly x: number; readonly y: number } | null = null;
  /** Where sharks keep away from, the name and what is under it: a centre and radii, in fractions. */
  readonly clear = { x: 0.5, y: 0.47, rx: 0.33, ry: 0.2 } as const;
  readonly #roster: readonly SharkSpec[];
  /** How far a fish sees its neighbours; the buckets it looks them up in are as wide. */
  #reach = 60;
  /** Each kind's personal space in px, across and along. */
  #roomX: readonly number[] = [];
  #roomY: readonly number[] = [];
  /** How close another kind may come before it is kept off. */
  #foreign = 40;
  #columns = 0;
  #rows = 0;
  #head = new Int32Array(0);
  #count = new Uint16Array(0);
  #next = new Int32Array(0);
  #spawned = 0;
  readonly #flow = { x: 0, y: 0 };

  constructor(sharks: readonly SharkSpec[] = roster) {
    this.#roster = sharks;
  }

  /** Sizes the sea, its grid `cellWidth` × `cellHeight`: fish keep their room in cells of it. */
  resize(width: number, height: number, cellWidth: number, cellHeight: number): void {
    this.#roomX = kinds.map((kind) => kind.room[0] * cellWidth);
    this.#roomY = kinds.map((kind) => kind.room[1] * cellHeight);
    this.#reach = Math.max(cellHeight * 3, cellWidth * 5.5);
    this.#foreign = cellWidth * 3;
    const first = this.width === 0;
    this.width = width;
    this.height = height;
    if (first) {
      this.#seed();
      return;
    }
    for (const fish of this.fish) {
      fish.x = clamp(fish.x, 0, width);
      fish.y = clamp(fish.y, 0, height);
    }
  }

  /** Scatters the fish around `x`, `y`, as a stone thrown in would. */
  splash(x: number, y: number): void {
    this.ripples.push({ kind: "splash", x, y });
    const r = 240;
    for (const fish of this.fish) {
      const dx = fish.x - x;
      const dy = fish.y - y;
      const d = Math.hypot(dx, dy);
      if (!fish.alive || d > r || d < 1e-3) {
        continue;
      }
      const push = (1 - d / r) * 260;
      fish.vx += (dx / d) * push;
      fish.vy += (dy / d) * push;
      fish.alarm = 1;
    }
  }

  step(dt: number): void {
    this.time += dt;
    this.#bucket();
    this.#swim(dt);
    this.#hunt(dt);
    this.#respawn();
  }

  #seed(): void {
    const { width, height } = this;
    const side = Math.min(width, height);
    const longest = clamp(side * 0.44, 170, 430);
    this.sharks.length = 0;
    this.#roster.forEach(({ kind, size }, i) => {
      const length = longest * size;
      const radius = side * rand(0.3, 0.42);
      const at = (i / this.#roster.length) * tau + rand(-0.4, 0.4);
      const orbit: 1 | -1 = i % 2 === 0 ? 1 : -1;
      const x = width / 2 + Math.cos(at) * radius * (width / side) * 0.9;
      const y = height / 2 + Math.sin(at) * radius;
      const heading = at + (orbit * Math.PI) / 2;
      const spine = new Float32Array(joints * 2);
      const segment = length / (joints - 1);
      for (let n = 0; n < joints; n++) {
        spine[n * 2] = x - Math.cos(heading) * segment * n;
        spine[n * 2 + 1] = y - Math.sin(heading) * segment * n;
      }
      this.sharks.push({
        id: i + 1,
        kind,
        length,
        spine,
        heading,
        speed: 30,
        phase: rand(0, tau),
        turn: 0,
        hunger: rand(0.25, 0.75),
        wander: 0,
        orbit,
        radius,
        target: null,
        retarget: 0,
        depth: size,
      });
    });
    // The smaller, deeper sharks first, so that the biggest swims over them.
    this.sharks.sort((a, b) => a.length - b.length);

    const total = clamp(Math.round((width * height) / 4400), 85, 340);
    this.fish.length = 0;
    while (this.fish.length < total) {
      const kind = pickKind();
      const of = kinds[kind] ?? kinds[0];
      if (of === undefined) {
        break;
      }
      const size = Math.min(randInt(of.school[0], of.school[1]), total - this.fish.length);
      const mill: 1 | -1 = Math.random() < 0.5 ? 1 : -1;
      const cx = rand(width * 0.06, width * 0.94);
      const cy = rand(height * 0.08, height * 0.92);
      // Mostly level: fish cruise sideways far more than up or down.
      const heading = (Math.random() < 0.5 ? 0 : Math.PI) + rand(-0.5, 0.5);
      for (let k = 0; k < size; k++) {
        this.fish.push({
          x: cx + rand(-1, 1) * (this.#roomX[kind] ?? 0) * Math.sqrt(size),
          y: cy + rand(-1, 1) * (this.#roomY[kind] ?? 0) * Math.sqrt(size) * 0.6,
          vx: Math.cos(heading) * of.cruise,
          vy: Math.sin(heading) * of.cruise,
          kind,
          alarm: 0,
          alive: true,
          returns: 0,
          turn: 0,
          depth: rand(0.55, 1),
          mill,
        });
      }
    }
  }

  #bucketOf(x: number, y: number): number {
    const c = clamp(Math.floor(x / this.#reach) + 2, 0, this.#columns - 1);
    const r = clamp(Math.floor(y / this.#reach) + 2, 0, this.#rows - 1);
    return r * this.#columns + c;
  }

  /** Files every living fish under the bucket it is in, for its neighbours to be found quickly. */
  #bucket(): void {
    this.#columns = Math.ceil(this.width / this.#reach) + 4;
    this.#rows = Math.ceil(this.height / this.#reach) + 4;
    const buckets = this.#columns * this.#rows;
    if (this.#head.length !== buckets) {
      this.#head = new Int32Array(buckets);
      this.#count = new Uint16Array(buckets);
    }
    if (this.#next.length !== this.fish.length) {
      this.#next = new Int32Array(this.fish.length);
    }
    this.#head.fill(-1);
    this.#count.fill(0);
    this.fish.forEach((fish, i) => {
      if (fish.alive) {
        const b = this.#bucketOf(fish.x, fish.y);
        this.#next[i] = this.#head[b] ?? -1;
        this.#head[b] = i;
        this.#count[b] = (this.#count[b] ?? 0) + 1;
      }
    });
  }

  #swim(dt: number): void {
    const { fish, sharks, pointer, width, height, time } = this;
    const reach = this.#reach;
    const foreign = this.#foreign;
    const columns = this.#columns;
    const rows = this.#rows;
    const head = this.#head;
    const next = this.#next;
    const flow = this.#flow;
    const calming = Math.exp(-dt * 0.7);
    const contagion = Math.min(1, dt * 6);

    fish.forEach((f, i) => {
      const of = kinds[f.kind];
      if (!f.alive || of === undefined) {
        return;
      }
      // Alarmed fish want more room: the school flashes apart and closes up again after.
      const spread = 1 + 1.8 * f.alarm;
      const roomX = (this.#roomX[f.kind] ?? 1) * spread;
      const roomY = (this.#roomY[f.kind] ?? 1) * spread;
      const speed = Math.hypot(f.vx, f.vy) || 1;
      const hx = f.vx / speed;
      const hy = f.vy / speed;
      let ax = 0;
      let ay = 0;
      let sx = 0;
      let sy = 0;
      let mx = 0;
      let my = 0;
      let cx = 0;
      let cy = 0;
      let n = 0;
      let heard = 0;

      const bc = clamp(Math.floor(f.x / reach) + 2, 0, columns - 1);
      const br = clamp(Math.floor(f.y / reach) + 2, 0, rows - 1);
      for (let r = Math.max(0, br - 1); r <= Math.min(rows - 1, br + 1); r++) {
        for (let c = Math.max(0, bc - 1); c <= Math.min(columns - 1, bc + 1); c++) {
          let j = head[r * columns + c] ?? -1;
          while (j !== -1) {
            const o = fish[j];
            if (j !== i && o !== undefined) {
              const dx = o.x - f.x;
              const dy = o.y - f.y;
              const d2 = dx * dx + dy * dy;
              if (d2 < reach * reach && d2 > 1e-6) {
                const d = Math.sqrt(d2);
                if ((dx * hx + dy * hy) / d > sight) {
                  const qx = dx / roomX;
                  const qy = dy / roomY;
                  const q2 = qx * qx + qy * qy;
                  if (q2 < 1) {
                    const q = Math.sqrt(q2) || 1e-3;
                    sx -= (qx * (1 - q)) / q;
                    sy -= (qy * (1 - q)) / q;
                  }
                  if (o.kind === f.kind) {
                    mx += o.vx;
                    my += o.vy;
                    cx += dx;
                    cy += dy;
                    n++;
                  } else if (d < foreign) {
                    // Each kind keeps to its own school.
                    const k = ((1 - d / foreign) / d) * 0.6;
                    sx -= dx * k;
                    sy -= dy * k;
                  }
                  heard = Math.max(heard, o.alarm);
                }
              }
            }
            j = next[j] ?? -1;
          }
        }
      }

      ax += sx * separation;
      ay += sy * separation;
      if (n > 0) {
        const align = alignment * of.align;
        const cohere = cohesion * of.cohere * (1 - 0.8 * f.alarm);
        ax += (mx / n - f.vx) * align + (cx / n) * cohere;
        ay += (my / n - f.vy) * align + (cy / n) * cohere;
        if (of.mill > 0) {
          const l = Math.hypot(cx, cy) || 1;
          ax += (-cy / l) * f.mill * of.mill * (1 - f.alarm);
          ay += (cx / l) * f.mill * of.mill * (1 - f.alarm);
        }
      }

      // Sharks are kept clear of along their front half, flanks as well as snout.
      let fear = 0;
      for (const shark of sharks) {
        const range = shark.length * 0.6 + 60;
        let best = Infinity;
        let bx = 0;
        let by = 0;
        for (let k = 0; k <= 12; k += 3) {
          const nx = shark.spine[k * 2] ?? 0;
          const ny = shark.spine[k * 2 + 1] ?? 0;
          const d2 = (f.x - nx) ** 2 + (f.y - ny) ** 2;
          if (d2 < best) {
            best = d2;
            bx = nx;
            by = ny;
          }
        }
        const d = Math.sqrt(best);
        if (d >= range || d < 1e-3) {
          continue;
        }
        const w = (1 - d / range) ** 2;
        // The fountain: break to whichever side of the shark's path you are on.
        const fx = Math.cos(shark.heading);
        const fy = Math.sin(shark.heading);
        const side = fx * (f.y - (shark.spine[1] ?? 0)) - fy * (f.x - (shark.spine[0] ?? 0)) >= 0 ? 1 : -1;
        ax += (((f.x - bx) / d) * 0.7 - fy * side * 0.9) * flight * w;
        ay += (((f.y - by) / d) * 0.7 + fx * side * 0.9) * flight * w;
        fear = Math.max(fear, Math.sqrt(w));
      }
      if (pointer !== null) {
        const dx = f.x - pointer.x;
        const dy = f.y - pointer.y;
        const d = Math.hypot(dx, dy);
        if (d < 130 && d > 1e-3) {
          const w = (1 - d / 130) ** 2;
          ax += (dx / d) * flight * w;
          ay += (dy / d) * flight * w;
          fear = Math.max(fear, Math.sqrt(w) * 0.8);
        }
      }

      // Alarm is set by a threat, passed on a little weaker by neighbours, and fades by itself.
      let alarm = Math.max(f.alarm * calming, fear);
      const passed = heard * 0.86;
      if (passed > alarm) {
        alarm += (passed - alarm) * contagion;
      }
      f.alarm = alarm;

      const margin = 36;
      if (f.x < margin) {
        ax += (margin - f.x) * 7;
      } else if (f.x > width - margin) {
        ax -= (f.x - (width - margin)) * 7;
      }
      if (f.y < margin) {
        ay += (margin - f.y) * 7;
      } else if (f.y > height - margin) {
        ay -= (f.y - (height - margin)) * 7;
      }

      current(f.x, f.y, time, flow);
      ax += flow.x * 0.5 + (Math.random() - 0.5) * of.jitter;
      ay += flow.y * 0.5 + (Math.random() - 0.5) * of.jitter;
      ay -= f.vy * of.level * (1 - 0.7 * f.alarm);
      const preferred = of.cruise * (1 + 1.3 * f.alarm);
      ax += (preferred - speed) * hx * 1.6;
      ay += (preferred - speed) * hy * 1.6;

      const before = Math.atan2(f.vy, f.vx);
      f.vx += ax * dt;
      f.vy += ay * dt;
      const fastest = of.fastest * (1 + 1.8 * f.alarm);
      const s = Math.hypot(f.vx, f.vy);
      if (s > fastest) {
        f.vx *= fastest / s;
        f.vy *= fastest / s;
      } else if (s < of.slowest && s > 1e-3) {
        f.vx *= of.slowest / s;
        f.vy *= of.slowest / s;
      }
      f.turn += (angleBetween(before, Math.atan2(f.vy, f.vx)) / dt - f.turn) * Math.min(1, dt * 8);
      f.x = clamp(f.x + f.vx * dt, -60, width + 60);
      f.y = clamp(f.y + f.vy * dt, -60, height + 60);
    });
  }

  #hunt(dt: number): void {
    const { sharks, width, height, time } = this;
    const side = Math.min(width, height);
    const mx = width / 2;
    const my = height / 2;

    for (const shark of sharks) {
      const length = shark.length;
      const spine = shark.spine;
      const hx = spine[0] ?? 0;
      const hy = spine[1] ?? 0;
      shark.hunger = Math.min(1, shark.hunger + dt * 0.03);

      let dx = Math.cos(shark.heading);
      let dy = Math.sin(shark.heading);
      // Wander: a slowly drifting aim to one side of the snout.
      shark.wander = clamp(shark.wander + (Math.random() - 0.5) * dt * 3.2, -1.1, 1.1);
      dx += Math.cos(shark.heading + shark.wander) * 0.45;
      dy += Math.sin(shark.heading + shark.wander) * 0.45;

      if (time >= shark.retarget) {
        shark.target = this.#prey(shark);
        shark.retarget = time + 0.45;
      }
      const target = shark.target;
      let hunting = false;
      let closing = 0;
      if (target?.alive === true && shark.hunger > 0.3) {
        // Aim where the fish is about to be.
        const tx = target.x + target.vx * 0.35 - hx;
        const ty = target.y + target.vy * 0.35 - hy;
        const d = Math.hypot(tx, ty) || 1;
        const w = 1.4 + 2.6 * shark.hunger;
        dx += (tx / d) * w;
        dy += (ty / d) * w;
        hunting = true;
        closing = clamp(1 - d / (length * 0.9), 0, 1);
      } else {
        // Patrol: a lazy round of the middle.
        const rx = (hx - mx) / (width / side);
        const ry = hy - my;
        const r = Math.hypot(rx, ry) || 1;
        const radius = shark.radius * (1 + 0.15 * Math.sin(time * 0.05 + shark.id));
        const radial = clamp((radius - r) / radius, -1, 1);
        dx += ((-ry / r) * shark.orbit + (rx / r) * radial * 0.9) * 0.55;
        dy += ((rx / r) * shark.orbit + (ry / r) * radial * 0.9) * 0.55;
      }

      for (const other of sharks) {
        if (other === shark) {
          continue;
        }
        for (let k = 0; k < joints; k += 4) {
          const ox = hx - (other.spine[k * 2] ?? 0);
          const oy = hy - (other.spine[k * 2 + 1] ?? 0);
          const d = Math.hypot(ox, oy);
          const range = (length + other.length) * 0.45;
          if (d < range && d > 1e-3) {
            const w = (1 - d / range) * 3;
            dx += (ox / d) * w;
            dy += (oy / d) * w;
          }
        }
      }

      // The name and what is under it are mostly left clear.
      const ex = (hx - width * this.clear.x) / (width * this.clear.rx);
      const ey = (hy - height * this.clear.y) / (height * this.clear.ry);
      const e2 = ex * ex + ey * ey;
      if (e2 < 1) {
        const e = Math.sqrt(e2) || 1e-3;
        const w = (1 - e) * (hunting ? 1 : 2.5);
        dx += (ex / e) * w;
        dy += (ey / e) * w;
      }

      // Back once the snout is out of the water's edge: bodies dip out of sight but come back.
      const over = Math.max(-hx, hx - width, -hy, hy - height);
      if (over > -length * 0.05) {
        const w = clamp((over + length * 0.05) / (length * 0.35), 0, 1) * 3.5;
        const d = Math.hypot(mx - hx, my - hy) || 1;
        dx += ((mx - hx) / d) * w;
        dy += ((my - hy) / d) * w;
      }

      // A shark cannot turn on the spot: its circle widens with its speed.
      const agility = Math.min(hunting ? 1.7 + closing : 0.8, shark.speed / (length * 0.22));
      const turned = clamp(angleBetween(shark.heading, Math.atan2(dy, dx)), -agility * dt, agility * dt);
      shark.heading += turned;
      shark.turn += (turned / dt - shark.turn) * Math.min(1, dt * 3);
      const cruise = 30 + length * 0.04;
      shark.speed += ((hunting ? cruise * (1.45 + closing * 1.5) : cruise) - shark.speed) * Math.min(1, dt * 1.1);
      shark.phase += dt * (2 + shark.speed / 24);

      const sx = hx + Math.cos(shark.heading) * shark.speed * dt;
      const sy = hy + Math.sin(shark.heading) * shark.speed * dt;
      spine[0] = sx;
      spine[1] = sy;
      // Each joint follows the one before, bending a little at most, so the body makes a C at most.
      const segment = length / (joints - 1);
      let previous = shark.heading + Math.PI;
      for (let k = 1; k < joints; k++) {
        const px = spine[(k - 1) * 2] ?? 0;
        const py = spine[(k - 1) * 2 + 1] ?? 0;
        let angle = Math.atan2((spine[k * 2 + 1] ?? 0) - py, (spine[k * 2] ?? 0) - px);
        angle = previous + clamp(angleBetween(previous, angle), -0.16, 0.16);
        spine[k * 2] = px + Math.cos(angle) * segment;
        spine[k * 2 + 1] = py + Math.sin(angle) * segment;
        previous = angle;
      }

      if (shark.hunger > 0.15) {
        const mouth = length * 0.05 + 8;
        for (const fish of this.fish) {
          if (fish.alive && (fish.x - sx) ** 2 + (fish.y - sy) ** 2 < mouth * mouth) {
            fish.alive = false;
            fish.returns = time + rand(3, 8);
            shark.hunger = Math.max(0, shark.hunger - 0.16);
            this.ripples.push({ kind: "eat", x: fish.x, y: fish.y });
          }
        }
      }
    }
  }

  /** The fish ahead of `shark` it would rather have: near, in front, and not lost in a crowd. */
  #prey(shark: Shark): Fish | null {
    const range = shark.length * 0.9 + 160;
    const hx = shark.spine[0] ?? 0;
    const hy = shark.spine[1] ?? 0;
    const fx = Math.cos(shark.heading);
    const fy = Math.sin(shark.heading);
    let best: Fish | null = null;
    let bestScore = Infinity;
    let currentScore = Infinity;
    for (const fish of this.fish) {
      const dx = fish.x - hx;
      const dy = fish.y - hy;
      const d = Math.hypot(dx, dy);
      if (!fish.alive || d > range || d < 1e-3) {
        continue;
      }
      const ahead = (dx * fx + dy * fy) / d;
      if (ahead < 0.2) {
        continue;
      }
      // A dense school confuses a predator, so stragglers are taken first.
      const crowd = this.#count[this.#bucketOf(fish.x, fish.y)] ?? 0;
      const score = d * (1 + (1 - ahead) * 0.8) * (1 + crowd * 0.07);
      if (score < bestScore) {
        bestScore = score;
        best = fish;
      }
      if (fish === shark.target) {
        currentScore = score;
      }
    }
    return shark.target !== null && currentScore < bestScore * 1.3 ? shark.target : best;
  }

  /** Eaten fish come back as a new school swimming in from an edge, keeping the numbers up. */
  #respawn(): void {
    const { time, width, height } = this;
    const due = this.fish.filter((fish) => !fish.alive && fish.returns <= time);
    if (due.length === 0 || (due.length < 6 && time - this.#spawned < 9)) {
      return;
    }
    this.#spawned = time;
    const edge = randInt(0, 3);
    const along = rand(0.15, 0.85);
    const x = edge === 0 ? -20 : edge === 1 ? width + 20 : along * width;
    const y = edge === 2 ? -20 : edge === 3 ? height + 20 : along * height;
    const inward = Math.atan2(height / 2 - y, width / 2 - x) + rand(-0.5, 0.5);
    const kind = pickKind();
    const of = kinds[kind];
    if (of === undefined) {
      return;
    }
    const mill: 1 | -1 = Math.random() < 0.5 ? 1 : -1;
    for (const fish of due.slice(0, of.school[1])) {
      fish.alive = true;
      fish.kind = kind;
      fish.alarm = 0;
      fish.turn = 0;
      fish.mill = mill;
      fish.x = x + rand(-1, 1) * this.#reach;
      fish.y = y + rand(-1, 1) * this.#reach;
      fish.vx = Math.cos(inward) * of.cruise * 1.4;
      fish.vy = Math.sin(inward) * of.cruise * 1.4;
    }
  }
}
