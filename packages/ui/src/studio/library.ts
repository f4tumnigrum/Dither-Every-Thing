import type { Recipe } from "./recipe";

/** A work as the library keeps it: its recipe, and a small picture of how it last looked. */
export interface Work {
  readonly id: string;
  readonly name: string;
  readonly created: number;
  readonly updated: number;
  readonly recipe: Recipe;
  /** A PNG of the result, a few hundred pixels across. */
  readonly thumb: Blob | null;
}

export interface StoredAsset {
  readonly id: string;
  readonly name: string;
  readonly type: string;
  readonly bytes: ArrayBuffer;
}

/** Where works and the images they start from are kept between sessions. */
export interface Library {
  list(): Promise<Work[]>;
  get(id: string): Promise<Work | null>;
  put(work: Work): Promise<void>;
  remove(id: string): Promise<void>;
  asset(id: string): Promise<StoredAsset | null>;
  putAsset(asset: StoredAsset): Promise<void>;
  removeAsset(id: string): Promise<void>;
}

export class MemoryLibrary implements Library {
  readonly #works = new Map<string, Work>();
  readonly #assets = new Map<string, StoredAsset>();

  list(): Promise<Work[]> {
    return Promise.resolve([...this.#works.values()].sort((a, b) => b.updated - a.updated));
  }

  get(id: string): Promise<Work | null> {
    return Promise.resolve(this.#works.get(id) ?? null);
  }

  put(work: Work): Promise<void> {
    this.#works.set(work.id, work);
    return Promise.resolve();
  }

  remove(id: string): Promise<void> {
    this.#works.delete(id);
    return Promise.resolve();
  }

  asset(id: string): Promise<StoredAsset | null> {
    return Promise.resolve(this.#assets.get(id) ?? null);
  }

  putAsset(asset: StoredAsset): Promise<void> {
    this.#assets.set(asset.id, asset);
    return Promise.resolve();
  }

  removeAsset(id: string): Promise<void> {
    this.#assets.delete(id);
    return Promise.resolve();
  }
}

const database = "dither-works";
const version = 1;

function request<T>(req: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    req.onsuccess = () => {
      resolve(req.result);
    };
    req.onerror = () => {
      reject(req.error ?? new Error("the library could not be read"));
    };
  });
}

function done(transaction: IDBTransaction): Promise<void> {
  return new Promise((resolve, reject) => {
    transaction.oncomplete = () => {
      resolve();
    };
    transaction.onabort = transaction.onerror = () => {
      reject(transaction.error ?? new Error("the library could not be written"));
    };
  });
}

/** Works and images in IndexedDB, which both the desktop window and the browser have. */
export class BrowserLibrary implements Library {
  readonly #db: IDBDatabase;

  private constructor(db: IDBDatabase) {
    this.#db = db;
  }

  static async open(): Promise<BrowserLibrary> {
    const opening = indexedDB.open(database, version);
    opening.onupgradeneeded = () => {
      const db = opening.result;
      if (!db.objectStoreNames.contains("works")) {
        db.createObjectStore("works", { keyPath: "id" });
      }
      if (!db.objectStoreNames.contains("assets")) {
        db.createObjectStore("assets", { keyPath: "id" });
      }
    };
    return new BrowserLibrary(await request(opening));
  }

  async list(): Promise<Work[]> {
    const works = (await request(this.#db.transaction("works").objectStore("works").getAll())) as Work[];
    return works.sort((a, b) => b.updated - a.updated);
  }

  async get(id: string): Promise<Work | null> {
    return ((await request(this.#db.transaction("works").objectStore("works").get(id))) as Work | undefined) ?? null;
  }

  put(work: Work): Promise<void> {
    const transaction = this.#db.transaction("works", "readwrite");
    transaction.objectStore("works").put(work);
    return done(transaction);
  }

  remove(id: string): Promise<void> {
    const transaction = this.#db.transaction("works", "readwrite");
    transaction.objectStore("works").delete(id);
    return done(transaction);
  }

  async asset(id: string): Promise<StoredAsset | null> {
    const found = (await request(this.#db.transaction("assets").objectStore("assets").get(id))) as
      StoredAsset | undefined;
    return found ?? null;
  }

  putAsset(asset: StoredAsset): Promise<void> {
    const transaction = this.#db.transaction("assets", "readwrite");
    transaction.objectStore("assets").put(asset);
    return done(transaction);
  }

  removeAsset(id: string): Promise<void> {
    const transaction = this.#db.transaction("assets", "readwrite");
    transaction.objectStore("assets").delete(id);
    return done(transaction);
  }
}

/** The browser library where there is IndexedDB, else one that forgets on reload. */
export async function openLibrary(): Promise<Library> {
  if (typeof indexedDB === "undefined") {
    return new MemoryLibrary();
  }
  try {
    return await BrowserLibrary.open();
  } catch {
    return new MemoryLibrary();
  }
}
