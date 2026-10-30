import type { Rational } from "@dither/protocol";

/** How a work plays: its frame rate and how many frames it has. One frame when it does not move. */
export interface Clock {
  readonly fps: Rational;
  readonly frames: number;
}

function gcd(a: number, b: number): number {
  let x = Math.abs(a);
  let y = Math.abs(b);
  while (y !== 0) {
    [x, y] = [y, x % y];
  }
  return x;
}

/** `num / den`, reduced, as the engine keeps it. */
export function rational(num: number, den: number): Rational {
  const g = gcd(num, den) || 1;
  const sign = den < 0 ? -1 : 1;
  return [(sign * num) / g, (sign * den) / g];
}

export function seconds([num, den]: Rational): number {
  return den === 0 ? 0 : num / den;
}

/** When frame `frame` starts, at `fps`. */
export function timeOf(frame: number, fps: Rational): Rational {
  return rational(frame * fps[1], fps[0]);
}

/** The frames `duration` holds at `fps`; at least one. */
export function framesIn(duration: Rational, fps: Rational): number {
  return Math.max(1, Math.round(seconds(duration) * seconds(fps)));
}

export function sameTime(a: Rational | undefined, b: Rational | undefined): boolean {
  return seconds(a ?? [0, 1]) === seconds(b ?? [0, 1]);
}

/** `frame` wrapped into `0..frames`. */
export function wrap(frame: number, frames: number): number {
  return frames <= 0 ? 0 : ((Math.round(frame) % frames) + frames) % frames;
}
