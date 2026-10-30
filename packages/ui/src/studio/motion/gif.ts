/**
 * GIF89a (CompuServe 1990) of indexed frames, as a dithered work already is: each frame keeps its
 * own indices, under the first frame's palette or, when its palette differs, a table of its own.
 * Delays are carried in hundredths of a second, the rounding passed on so the whole keeps time;
 * none is shorter than two, since browsers slow anything quicker down to a tenth.
 */

/** ASCII text as bytes. */
function ascii(text: string): number[] {
  return Array.from({ length: text.length }, (_, k) => text.charCodeAt(k));
}

/** The bits a code needs for `size` colors: at least one, since tables have two entries or more. */
function bitsFor(size: number): number {
  let bits = 1;
  while (1 << bits < size) {
    bits++;
  }
  return bits;
}

function bytesOf(hex: string): readonly [number, number, number] {
  const value = Number.parseInt(hex.slice(1, 7), 16);
  return [(value >> 16) & 255, (value >> 8) & 255, value & 255];
}

/** A color table of `palette` padded with black to `2 ** bits` entries. */
function table(palette: readonly string[], bits: number): Uint8Array {
  const out = new Uint8Array(3 * (1 << bits));
  palette.forEach((color, k) => {
    out.set(bytesOf(color), k * 3);
  });
  return out;
}

/** Collects bytes into data sub-blocks of at most 255. */
class Blocks {
  readonly bytes: number[] = [];
  #block: number[] = [];

  push(byte: number): void {
    this.#block.push(byte);
    if (this.#block.length === 255) {
      this.#flush();
    }
  }

  #flush(): void {
    this.bytes.push(this.#block.length, ...this.#block);
    this.#block = [];
  }

  end(): number[] {
    if (this.#block.length > 0) {
      this.#flush();
    }
    this.bytes.push(0);
    return this.bytes;
  }
}

/** Variable-length LZW of `indices`, codes packed least significant bit first, in sub-blocks. */
export function lzw(indices: ArrayLike<number>, minCodeSize: number): number[] {
  const clear = 1 << minCodeSize;
  const end = clear + 1;
  const out = new Blocks();
  let size = minCodeSize + 1;
  let next = end + 1;
  let codes = new Map<number, number>();
  let buffer = 0;
  let filled = 0;
  const emit = (code: number): void => {
    buffer |= code << filled;
    filled += size;
    while (filled >= 8) {
      out.push(buffer & 0xff);
      buffer >>>= 8;
      filled -= 8;
    }
  };
  emit(clear);
  if (indices.length === 0) {
    emit(end);
  } else {
    let current = indices[0] ?? 0;
    for (let i = 1; i < indices.length; i++) {
      const k = indices[i] ?? 0;
      const key = (current << 8) | k;
      const known = codes.get(key);
      if (known !== undefined) {
        current = known;
        continue;
      }
      emit(current);
      if (next === 4096) {
        emit(clear);
        codes = new Map();
        size = minCodeSize + 1;
        next = end + 1;
      } else {
        // The decoder widens its codes one entry later than the encoder adds them.
        if (next >= 1 << size) {
          size++;
        }
        codes.set(key, next++);
      }
      current = k;
    }
    emit(current);
    emit(end);
  }
  if (filled > 0) {
    out.push(buffer & 0xff);
  }
  return out.end();
}

/** Frames written one at a time; the file loops forever. */
export class GifWriter {
  readonly #width: number;
  readonly #height: number;
  readonly #palette: readonly string[];
  readonly #parts: Uint8Array<ArrayBuffer>[] = [];
  /** Hundredths of a second owed to or by the frames so far. */
  #owed = 0;

  /** `palette` is the global one, for frames that do not bring their own. */
  constructor(width: number, height: number, palette: readonly string[]) {
    this.#width = width;
    this.#height = height;
    this.#palette = palette.slice(0, 256);
    const bits = bitsFor(this.#palette.length);
    const header = new Uint8Array(13);
    header.set(ascii("GIF89a"));
    const view = new DataView(header.buffer);
    view.setUint16(6, width, true);
    view.setUint16(8, height, true);
    header[10] = 0x80 | (7 << 4) | (bits - 1);
    this.#parts.push(header, table(this.#palette, bits) as Uint8Array<ArrayBuffer>);
    // NETSCAPE2.0: loop forever.
    this.#parts.push(
      Uint8Array.from([0x21, 0xff, 0x0b, ...ascii("NETSCAPE2.0")]),
      Uint8Array.from([0x03, 0x01, 0x00, 0x00, 0x00]),
    );
  }

  /** Adds a frame of one index per pixel into `palette`, shown for `seconds`. */
  add(indices: ArrayLike<number>, palette: readonly string[], seconds: number): void {
    const wanted = seconds * 100 + this.#owed;
    const delay = Math.max(2, Math.round(wanted));
    this.#owed = wanted - delay;
    const own = palette.length !== this.#palette.length || palette.some((color, k) => color !== this.#palette[k]);
    const colors = own ? palette.slice(0, 256) : this.#palette;
    const bits = bitsFor(colors.length);
    const control = new Uint8Array(8);
    control.set([0x21, 0xf9, 0x04, 1 << 2]);
    new DataView(control.buffer).setUint16(4, Math.min(65535, delay), true);
    const descriptor = new Uint8Array(10);
    descriptor[0] = 0x2c;
    const view = new DataView(descriptor.buffer);
    view.setUint16(5, this.#width, true);
    view.setUint16(7, this.#height, true);
    descriptor[9] = own ? 0x80 | (bits - 1) : 0;
    this.#parts.push(control, descriptor);
    if (own) {
      this.#parts.push(table(colors, bits) as Uint8Array<ArrayBuffer>);
    }
    const minCodeSize = Math.max(2, bits);
    this.#parts.push(Uint8Array.of(minCodeSize), Uint8Array.from(lzw(indices, minCodeSize)));
  }

  finish(): Blob {
    this.#parts.push(Uint8Array.from([0x3b]));
    return new Blob(this.#parts, { type: "image/gif" });
  }
}
