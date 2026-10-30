import { dialog, nativeImage, type BrowserWindow, type NativeImage, type OpenDialogOptions } from "electron";
import { createHash, randomUUID } from "node:crypto";
import { readdirSync, rmSync } from "node:fs";
import { mkdir, open, rename, rm, writeFile } from "node:fs/promises";
import path from "node:path";
import {
  decodable,
  fitted,
  imageHeader,
  imageName,
  maxImageBytes,
  maxWallpapers,
  thumbnailWidth,
  wallpaperSide,
  type ImageFormat,
  type WallpaperImage,
  type Text,
} from "@dither/ui/shell";
import type { Source } from "./bridge/checks";
import { log } from "./log";

export interface Batch {
  readonly images: readonly WallpaperImage[];
  readonly skipped: number;
}

interface Encoded {
  readonly image: WallpaperImage;
  readonly full: Buffer;
  readonly thumb: Buffer;
}

function fileNames(image: WallpaperImage): readonly [string, string] {
  return [`${image.id}.${image.format}`, `${image.id}.thumb.${image.format}`];
}

function encoded(picture: NativeImage, format: ImageFormat, quality: number): Buffer {
  return format === "png" ? picture.toPNG() : picture.toJPEG(quality);
}

function encode(source: Source, checksum: string): Encoded | null {
  const header = imageHeader(source.bytes);
  if (header === null || !decodable(header)) {
    return null;
  }
  const decoded = nativeImage.createFromBuffer(Buffer.from(source.bytes));
  const size = decoded.getSize();
  const upright = size.width === header.width && size.height === header.height;
  const turned = size.width === header.height && size.height === header.width;
  if (decoded.isEmpty() || !(upright || turned)) {
    return null;
  }
  const target = fitted(size.width, size.height, wallpaperSide);
  const full = target.width === size.width ? decoded : decoded.resize({ ...target, quality: "best" });
  const thumb = decoded.resize({ ...fitted(size.width, size.height, thumbnailWidth), quality: "good" });
  const result = {
    image: {
      id: randomUUID(),
      name: imageName(source.name),
      format: header.format,
      width: target.width,
      height: target.height,
      checksum,
    },
    full: encoded(full, header.format, 90),
    thumb: encoded(thumb, header.format, 82),
  };
  return result.full.length > 0 && result.thumb.length > 0 ? result : null;
}

async function readSource(file: string): Promise<Source> {
  const name = path.basename(file);
  try {
    const handle = await open(file, "r");
    try {
      const info = await handle.stat();
      if (!info.isFile() || info.size === 0 || info.size > maxImageBytes) {
        return { name, bytes: new Uint8Array() };
      }
      return { name, bytes: new Uint8Array(await handle.readFile()) };
    } finally {
      await handle.close();
    }
  } catch {
    return { name, bytes: new Uint8Array() };
  }
}

async function put(file: string, bytes: Buffer): Promise<void> {
  const temporary = `${file}.tmp`;
  await writeFile(temporary, bytes, { flag: "w" });
  await rename(temporary, file);
}

export class WallpaperFiles {
  readonly dir: string;

  constructor(dir: string) {
    this.dir = dir;
  }

  async choose(owner: BrowserWindow | null, words: Text["dialogs"]["wallpapers"]): Promise<Source[] | null> {
    const options: OpenDialogOptions = {
      title: words.title,
      buttonLabel: words.button,
      properties: ["openFile", "multiSelections"],
      filters: [{ name: words.images, extensions: ["jpg", "jpeg", "png"] }],
    };
    const result = owner === null ? await dialog.showOpenDialog(options) : await dialog.showOpenDialog(owner, options);
    return result.canceled ? null : Promise.all(result.filePaths.map(readSource));
  }

  async store(sources: readonly Source[], library: readonly WallpaperImage[]): Promise<Batch> {
    const known = new Set(library.map((image) => image.checksum));
    const images: WallpaperImage[] = [];
    let skipped = 0;
    for (const source of sources) {
      const checksum = createHash("sha256").update(source.bytes).digest("hex");
      const room = library.length + images.length < maxWallpapers;
      const fresh = source.bytes.length > 0 && source.bytes.length <= maxImageBytes && !known.has(checksum);
      const result = room && fresh ? encode(source, checksum) : null;
      if (result === null) {
        skipped += 1;
        continue;
      }
      try {
        await mkdir(this.dir, { recursive: true });
        const [full, thumb] = fileNames(result.image);
        await put(path.join(this.dir, thumb), result.thumb);
        await put(path.join(this.dir, full), result.full);
        known.add(checksum);
        images.push(result.image);
      } catch (error) {
        log("warn", `wallpaper not stored: ${String(error)}`);
        skipped += 1;
      }
    }
    return { images, skipped };
  }

  async remove(images: readonly WallpaperImage[]): Promise<void> {
    const names = images.flatMap(fileNames);
    await Promise.all(names.map((name) => rm(path.join(this.dir, name), { force: true })));
  }

  prune(library: readonly WallpaperImage[]): void {
    const kept = new Set(library.flatMap(fileNames));
    let present: string[];
    try {
      present = readdirSync(this.dir);
    } catch {
      return;
    }
    for (const name of present.filter((known) => !kept.has(known))) {
      rmSync(path.join(this.dir, name), { force: true, recursive: true });
    }
  }
}
