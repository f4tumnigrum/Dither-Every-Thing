import { crc32, deflateSync } from "node:zlib";

/** An 8-bit RGB PNG from `rgb(x, y)`, for feeding the engine in tests. */
export function png(width: number, height: number, rgb: (x: number, y: number) => readonly number[]): Buffer {
  const rows = Buffer.alloc((width * 3 + 1) * height);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const [r = 0, g = 0, b = 0] = rgb(x, y);
      rows.set([r, g, b], y * (width * 3 + 1) + 1 + x * 3);
    }
  }
  const chunk = (type: string, data: Buffer): Buffer => {
    const length = Buffer.alloc(4);
    length.writeUInt32BE(data.length);
    const body = Buffer.concat([Buffer.from(type, "latin1"), data]);
    const sum = Buffer.alloc(4);
    sum.writeUInt32BE(crc32(body));
    return Buffer.concat([length, body, sum]);
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header.set([8, 2, 0, 0, 0], 8);
  const signature = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  return Buffer.concat([
    signature,
    chunk("IHDR", header),
    chunk("IDAT", deflateSync(rows)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

/** A diagonal blue-to-orange gradient. */
export function gradient(width: number, height: number): Buffer {
  return png(width, height, (x, y) => {
    const t = (x / (width - 1) + y / (height - 1)) / 2;
    return [
      Math.round(0x3b + (0xf9 - 0x3b) * t),
      Math.round(0x82 + (0x73 - 0x82) * t),
      Math.round(0xf6 + (0x16 - 0xf6) * t),
    ];
  });
}
