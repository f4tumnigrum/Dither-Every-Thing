import { EngineClient, Store, type EngineLink } from "@dither/client";
import type {
  AssetKind,
  AssetPutResult,
  DocResult,
  NodeSchema,
  PaletteInfo,
  Project,
  ViewFailed,
  ViewSpec,
} from "@dither/protocol";
import { decodeFrame, type Picture } from "@dither/render";
import { diff } from "./recipe";

export type EngineStatus =
  | { readonly kind: "unavailable" }
  | { readonly kind: "connecting" }
  | { readonly kind: "ready"; readonly version: string; readonly threads: number }
  | { readonly kind: "offline"; readonly reason: string };

export interface Catalog {
  readonly nodes: ReadonlyMap<string, NodeSchema>;
  readonly palettes: readonly PaletteInfo[];
}

export interface ViewHandle {
  /** Shows `spec` instead, keeping the frames already shown until new ones arrive. */
  update(spec: ViewSpec): void;
  close(): void;
}

export interface ViewListener {
  readonly picture: (picture: Picture) => void;
  readonly failed?: (failure: ViewFailed) => void;
}

interface View {
  spec: ViewSpec;
  readonly listener: ViewListener;
  /** The newest revision shown, so older frames are dropped. */
  rev: number;
  generation: number;
}

interface Held {
  readonly kind: AssetKind;
  readonly name: string;
  readonly bytes: ArrayBuffer;
  result: AssetPutResult | null;
}

/** Waits before connecting again, longer after each failure. */
const retryDelays = [250, 1000, 3000, 8000];

/**
 * A window's conversation with the engine: the document, assets and views it needs, kept in step
 * with whatever engine is there. The document goes as typed patches, one batch in flight at a
 * time, so a dragged slider sends its latest value rather than every value it passed. When the
 * engine restarts, the session sends everything again: the assets, the whole document, the views.
 */
export class EngineSession {
  readonly status: Store<EngineStatus>;
  readonly catalog = new Store<Catalog | null>(null);
  /** Why the engine refused the newest document, or null. */
  readonly rejected = new Store<string | null>(null);
  readonly #connect: (() => Promise<EngineLink>) | null;
  readonly #views = new Map<number, View>();
  readonly #assets = new Map<string, Held>();
  #client: EngineClient | null = null;
  #desired: Project | null = null;
  #sent: Project | null = null;
  #rev = 0;
  #busy = false;
  #nextView = 1;
  #attempt = 0;
  #started = false;
  #stopped = false;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(connect: (() => Promise<EngineLink>) | null) {
    this.#connect = connect;
    this.status = new Store<EngineStatus>(connect === null ? { kind: "unavailable" } : { kind: "connecting" });
  }

  start(): void {
    if (this.#started || this.#connect === null) {
      return;
    }
    this.#started = true;
    void this.#open();
  }

  stop(): void {
    this.#stopped = true;
    clearTimeout(this.#timer);
    this.#client?.close();
    this.#client = null;
  }

  /** Makes the engine show `project`, now or as soon as it is connected. */
  setProject(project: Project | null): void {
    this.#desired = project;
    void this.#flush();
  }

  /** Sends asset bytes once; they are sent again whenever the engine restarts. */
  async putAsset(id: string, kind: AssetKind, name: string, bytes: ArrayBuffer): Promise<AssetPutResult> {
    const known = this.#assets.get(id);
    if (known?.result != null) {
      return known.result;
    }
    const held: Held = known ?? { kind, name, bytes, result: null };
    this.#assets.set(id, held);
    const client = await this.#ready();
    held.result = await client.putAsset(id, kind, name, held.bytes.slice(0));
    return held.result;
  }

  hasAsset(id: string): boolean {
    return this.#assets.get(id)?.result != null;
  }

  /** Forgets an asset the document no longer uses. */
  releaseAsset(id: string): void {
    if (this.#assets.delete(id) && this.#client !== null) {
      void this.#client.call("asset/release", { id }).catch(() => undefined);
    }
  }

  openView(spec: ViewSpec, listener: ViewListener): ViewHandle {
    const id = this.#nextView++;
    const view: View = { spec, listener, rev: -1, generation: -1 };
    this.#views.set(id, view);
    this.#show(id, view);
    return {
      update: (next) => {
        if (JSON.stringify(next) === JSON.stringify(view.spec) || !this.#views.has(id)) {
          return;
        }
        view.spec = next;
        this.#show(id, view);
      },
      close: () => {
        if (this.#views.delete(id) && this.#client !== null) {
          void this.#client.call("view/close", { view: id }).catch(() => undefined);
        }
      },
    };
  }

  #show(id: number, view: View): void {
    // A view opens only on a document that has its composition; #flush opens the rest after.
    if (this.#client === null || this.#sent === null) {
      return;
    }
    this.#client.call("view/open", { view: id, spec: view.spec }).catch(() => undefined);
  }

  #ready(): Promise<EngineClient> {
    if (this.#client !== null) {
      return Promise.resolve(this.#client);
    }
    return new Promise((resolve, reject) => {
      if (this.#connect === null) {
        reject(new Error("this build has no engine"));
        return;
      }
      const stop = this.status.subscribe(() => {
        if (this.#client !== null) {
          stop();
          resolve(this.#client);
        }
      });
    });
  }

  /** Read through a call, so a check after an `await` is not narrowed by the one before it. */
  #halted(): boolean {
    return this.#stopped;
  }

  async #open(): Promise<void> {
    if (this.#connect === null || this.#stopped) {
      return;
    }
    this.status.set({ kind: "connecting" });
    let client: EngineClient;
    try {
      client = await EngineClient.connect(await this.#connect());
    } catch (error) {
      this.#retry(error instanceof Error ? error.message : String(error));
      return;
    }
    if (this.#halted()) {
      client.close();
      return;
    }
    client.onFrame((frame) => {
      const view = this.#views.get(frame.header.view);
      if (view === undefined) {
        return;
      }
      const { rev, generation } = frame.header;
      if (rev < view.rev || (rev === view.rev && generation < view.generation)) {
        return;
      }
      const picture = decodeFrame(frame);
      if (picture !== null) {
        view.rev = rev;
        view.generation = generation;
        view.listener.picture(picture);
      }
    });
    client.on("view/failed", (failure) => {
      const view = this.#views.get(failure.view);
      if (view !== undefined && failure.rev >= view.rev && failure.error.type !== "cancelled") {
        view.listener.failed?.(failure);
      }
    });
    client.onClose(() => {
      if (this.#client === client) {
        this.#client = null;
        this.#sent = null;
        this.#busy = false;
        this.#retry("the engine stopped");
      }
    });
    try {
      const [list, capabilities] = await Promise.all([
        client.call("registry/list", {}),
        client.call("system/capabilities", {}),
      ]);
      this.catalog.set({ nodes: new Map(list.nodes.map((node) => [node.kind, node])), palettes: list.palettes });
      for (const [id, held] of this.#assets) {
        held.result = await client.putAsset(id, held.kind, held.name, held.bytes.slice(0));
      }
      this.#attempt = 0;
      this.#client = client;
      this.status.set({ kind: "ready", version: client.version, threads: capabilities.threads });
      for (const view of this.#views.values()) {
        view.rev = -1;
        view.generation = -1;
      }
      await this.#flush();
    } catch (error) {
      client.close();
      this.#retry(error instanceof Error ? error.message : String(error));
    }
  }

  #retry(reason: string): void {
    if (this.#stopped) {
      return;
    }
    this.status.set({ kind: "offline", reason });
    const delay = retryDelays[Math.min(this.#attempt, retryDelays.length - 1)] ?? 8000;
    this.#attempt++;
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => {
      void this.#open();
    }, delay);
  }

  async #flush(): Promise<void> {
    const client = this.#client;
    const desired = this.#desired;
    if (client === null || this.#busy || desired === null || desired === this.#sent) {
      return;
    }
    const opening = this.#sent === null;
    const ops = opening ? [] : diff(this.#sent ?? desired, desired);
    if (!opening && ops.length === 0) {
      this.#sent = desired;
      return;
    }
    this.#busy = true;
    this.#rev++;
    let result: DocResult;
    try {
      result = opening
        ? await client.call("doc/set", { rev: this.#rev, project: desired })
        : await client.call("doc/patch", { rev: this.#rev, ops });
    } catch {
      this.#busy = false;
      return;
    }
    this.#busy = false;
    if (client !== this.#client) {
      return;
    }
    if (result.status === "applied") {
      this.#sent = desired;
      this.rejected.set(null);
      if (opening) {
        for (const [id, view] of this.#views) {
          this.#show(id, view);
        }
      }
    } else {
      this.#rev = Math.max(this.#rev, result.rev);
      this.rejected.set(result.message);
      if (opening) {
        return;
      }
      // The engine kept its document; send this one whole next time it changes.
      this.#sent = null;
      return;
    }
    await this.#flush();
  }
}
