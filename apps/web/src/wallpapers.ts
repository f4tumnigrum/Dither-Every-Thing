import {
  decodable,
  fingerprint,
  fitted,
  imageHeader,
  imageName,
  maxImageBytes,
  maxWallpapers,
  thumbnailWidth,
  wallpaperSide,
  type WallpaperImage,
} from "@dither/ui/shell";
import { newId } from "@dither/ui/lib/id";

const databaseName = "dither";
const storeName = "wallpapers";

interface Stored {
  readonly full: Blob;
  readonly thumb: Blob;
}

interface Urls {
  readonly full: string;
  readonly thumb: string;
}

export interface Batch {
  readonly images: readonly WallpaperImage[];
  readonly skipped: number;
}

function done<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.addEventListener("success", () => {
      resolve(request.result);
    });
    request.addEventListener("error", () => {
      reject(request.error ?? new Error("the wallpaper store failed"));
    });
  });
}

async function openDatabase(): Promise<IDBDatabase | null> {
  try {
    const request = indexedDB.open(databaseName, 1);
    request.addEventListener("upgradeneeded", () => {
      request.result.createObjectStore(storeName);
    });
    return await done(request);
  } catch {
    return null;
  }
}

async function scaled(bitmap: ImageBitmap, side: number, type: string): Promise<Blob> {
  const { width, height } = fitted(bitmap.width, bitmap.height, side);
  const canvas = new OffscreenCanvas(width, height);
  const context = canvas.getContext("2d");
  if (context === null) {
    throw new Error("images cannot be drawn here");
  }
  context.imageSmoothingQuality = "high";
  context.drawImage(bitmap, 0, 0, width, height);
  return canvas.convertToBlob({ type, quality: side === thumbnailWidth ? 0.82 : 0.9 });
}

export function chooseFiles(): Promise<File[]> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.multiple = true;
    input.accept = "image/png,image/jpeg";
    input.addEventListener("change", () => {
      resolve([...(input.files ?? [])]);
    });
    input.addEventListener("cancel", () => {
      resolve([]);
    });
    input.click();
  });
}

export class BrowserWallpapers {
  readonly #database: IDBDatabase | null;
  readonly #urls = new Map<string, Urls>();

  private constructor(database: IDBDatabase | null) {
    this.#database = database;
  }

  static async open(): Promise<BrowserWallpapers> {
    return new BrowserWallpapers(await openDatabase());
  }

  url(id: string, size: "full" | "thumb"): string | null {
    return this.#urls.get(id)?.[size] ?? null;
  }

  async load(library: readonly WallpaperImage[]): Promise<void> {
    const database = this.#database;
    if (database === null) {
      return;
    }
    await Promise.all(
      library
        .filter((image) => !this.#urls.has(image.id))
        .map(async (image) => {
          try {
            const request = database.transaction(storeName, "readonly").objectStore(storeName).get(image.id);
            const stored = (await done(request)) as Partial<Stored> | undefined;
            if (stored?.full instanceof Blob && stored.thumb instanceof Blob) {
              this.#remember(image.id, { full: stored.full, thumb: stored.thumb });
            }
          } catch {
            return;
          }
        }),
    );
  }

  async store(files: readonly File[], library: readonly WallpaperImage[]): Promise<Batch> {
    const known = new Set(library.map((image) => image.checksum));
    const images: WallpaperImage[] = [];
    let skipped = 0;
    for (const file of files) {
      const room = library.length + images.length < maxWallpapers;
      const image = room && file.size > 0 && file.size <= maxImageBytes ? await this.#add(file, known) : null;
      if (image === null) {
        skipped += 1;
      } else {
        known.add(image.checksum);
        images.push(image);
      }
    }
    return { images, skipped };
  }

  async remove(ids: readonly string[]): Promise<void> {
    for (const id of ids) {
      const urls = this.#urls.get(id);
      if (urls !== undefined) {
        URL.revokeObjectURL(urls.full);
        URL.revokeObjectURL(urls.thumb);
        this.#urls.delete(id);
      }
    }
    const database = this.#database;
    if (database !== null) {
      const objects = database.transaction(storeName, "readwrite").objectStore(storeName);
      await Promise.all(ids.map((id) => done(objects.delete(id))));
    }
  }

  async #add(file: File, known: ReadonlySet<string>): Promise<WallpaperImage | null> {
    const bytes = new Uint8Array(await file.arrayBuffer());
    const header = imageHeader(bytes);
    const checksum = fingerprint(bytes);
    if (header === null || !decodable(header) || known.has(checksum)) {
      return null;
    }
    const type = header.format === "png" ? "image/png" : "image/jpeg";
    let bitmap: ImageBitmap;
    try {
      bitmap = await createImageBitmap(new Blob([bytes], { type }));
    } catch {
      return null;
    }
    try {
      const stored: Stored = {
        full: await scaled(bitmap, wallpaperSide, type),
        thumb: await scaled(bitmap, thumbnailWidth, type),
      };
      const size = fitted(bitmap.width, bitmap.height, wallpaperSide);
      const image: WallpaperImage = {
        id: newId(),
        name: imageName(file.name),
        format: header.format,
        ...size,
        checksum,
      };
      if (this.#database !== null) {
        await done(this.#database.transaction(storeName, "readwrite").objectStore(storeName).put(stored, image.id));
      }
      this.#remember(image.id, stored);
      return image;
    } finally {
      bitmap.close();
    }
  }

  #remember(id: string, stored: Stored): void {
    this.#urls.set(id, { full: URL.createObjectURL(stored.full), thumb: URL.createObjectURL(stored.thumb) });
  }
}
