/**
 * Animated PNG (APNG 1.0, Mozilla 2008; PNG Third Edition, W3C 2025): lossless frames of any color,
 * which the engine reads back as a video. Each row is filtered the way that leaves the least to
 * compress, and the rows are deflated by the platform's CompressionStream.
 */

const signature = [137, 80, 78, 71, 13, 10, 26, 10];

const crcTable = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k++) {
    c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  }
  return c >>> 0;
});

function crc32(bytes: Uint8Array): number {
  let c = 0xffffffff;
  for (const byte of bytes) {
    c = (crcTable[(c ^ byte) & 0xff] ?? 0) ^ (c >>> 8);
  }
  return (c ^ 0xffffffff) >>> 0;
}

function u32(view: DataView, at: number, value: number): void {
  view.setUint32(at, value >>> 0);
}

/** A chunk: length, type, data, then the CRC of type and data. */
function chunk(type: string, data: Uint8Array): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(12 + data.length);
  const view = new DataView(out.buffer);
  u32(view, 0, data.length);
  for (let k = 0; k < 4; k++) {
    out[4 + k] = type.charCodeAt(k);
  }
  out.set(data, 8);
  u32(view, 8 + data.length, crc32(out.subarray(4, 8 + data.length)));
  return out;
}

function fields(size: number, write: (view: DataView) => void): Uint8Array {
  const data = new Uint8Array(size);
  write(new DataView(data.buffer));
  return data;
}

function paeth(a: number, b: number, c: number): number {
  const p = a + b - c;
  const pa = Math.abs(p - a);
  const pb = Math.abs(p - b);
  const pc = Math.abs(p - c);
  return pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
}

/**
 * The scanlines of `rgba`, each led by its filter byte, with `channels` of the four kept. Each row
 * takes whichever of None, Sub, Up and Paeth leaves the smallest sum of absolute differences.
 */
export function scanlines(rgba: ArrayLike<number>, width: number, height: number, channels: 3 | 4): Uint8Array {
  const stride = width * channels;
  const out = new Uint8Array((stride + 1) * height);
  let previous = new Uint8Array(stride);
  let row = new Uint8Array(stride);
  const trial = [new Uint8Array(stride), new Uint8Array(stride), new Uint8Array(stride), new Uint8Array(stride)];
  const types = [0, 1, 2, 4];
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      for (let c = 0; c < channels; c++) {
        row[x * channels + c] = rgba[(y * width + x) * 4 + c] ?? 0;
      }
    }
    let best = 0;
    let least = Infinity;
    trial.forEach((filtered, k) => {
      let sum = 0;
      for (let i = 0; i < stride; i++) {
        const value = row[i] ?? 0;
        const left = i >= channels ? (row[i - channels] ?? 0) : 0;
        const up = previous[i] ?? 0;
        const corner = i >= channels ? (previous[i - channels] ?? 0) : 0;
        const predicted = k === 0 ? 0 : k === 1 ? left : k === 2 ? up : paeth(left, up, corner);
        const residue = (value - predicted) & 0xff;
        filtered[i] = residue;
        sum += residue < 128 ? residue : 256 - residue;
      }
      if (sum < least) {
        least = sum;
        best = k;
      }
    });
    const at = y * (stride + 1);
    out[at] = types[best] ?? 0;
    out.set(trial[best] ?? row, at + 1);
    [previous, row] = [row, previous];
  }
  return out;
}

async function deflate(data: Uint8Array<ArrayBuffer>): Promise<Uint8Array> {
  const stream = new Blob([data]).stream().pipeThrough(new CompressionStream("deflate"));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

/** Frames written one at a time, each held for its own delay; the file loops forever. */
export class ApngWriter {
  readonly #width: number;
  readonly #height: number;
  readonly #channels: 3 | 4;
  readonly #parts: Uint8Array<ArrayBuffer>[] = [];
  #sequence = 0;
  #written = 0;

  /** `frames` is how many will be added; `alpha` keeps transparency, at some cost in size. */
  constructor(width: number, height: number, frames: number, alpha = false) {
    this.#width = width;
    this.#height = height;
    this.#channels = alpha ? 4 : 3;
    this.#parts.push(Uint8Array.from(signature));
    this.#parts.push(
      chunk(
        "IHDR",
        fields(13, (view) => {
          u32(view, 0, width);
          u32(view, 4, height);
          view.setUint8(8, 8);
          view.setUint8(9, alpha ? 6 : 2);
        }),
      ),
    );
    this.#parts.push(
      chunk(
        "acTL",
        fields(8, (view) => {
          u32(view, 0, frames);
          u32(view, 4, 0);
        }),
      ),
    );
  }

  /** Adds a frame of `width × height` RGBA bytes, shown for `seconds`. */
  async add(rgba: ArrayLike<number>, seconds: number): Promise<void> {
    // The delay as a fraction both of whose parts fit in 16 bits.
    const den = 1000;
    const num = Math.min(65535, Math.max(0, Math.round(seconds * den)));
    this.#parts.push(
      chunk(
        "fcTL",
        fields(26, (view) => {
          u32(view, 0, this.#sequence++);
          u32(view, 4, this.#width);
          u32(view, 8, this.#height);
          u32(view, 12, 0);
          u32(view, 16, 0);
          view.setUint16(20, num);
          view.setUint16(22, den);
          view.setUint8(24, 0);
          view.setUint8(25, 0);
        }),
      ),
    );
    const data = await deflate(scanlines(rgba, this.#width, this.#height, this.#channels) as Uint8Array<ArrayBuffer>);
    if (this.#written === 0) {
      this.#parts.push(chunk("IDAT", data));
    } else {
      const framed = new Uint8Array(4 + data.length);
      u32(new DataView(framed.buffer), 0, this.#sequence++);
      framed.set(data, 4);
      this.#parts.push(chunk("fdAT", framed));
    }
    this.#written++;
  }

  finish(): Blob {
    this.#parts.push(chunk("IEND", new Uint8Array(0)));
    return new Blob(this.#parts, { type: "image/png" });
  }
}
