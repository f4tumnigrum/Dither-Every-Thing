import type { Platform, Readable } from "../platform";
import { applyPatch, samePreferences, type AppearancePatch, type Preferences } from "../shell";

export class LiveAppearance implements Readable<Preferences> {
  readonly #platform: Platform;
  readonly #listeners = new Set<() => void>();
  #preview: AppearancePatch | null = null;
  #value: Preferences;

  constructor(platform: Platform) {
    this.#platform = platform;
    this.#value = platform.preferences.get();
    platform.preferences.subscribe(() => {
      this.#refresh();
    });
  }

  readonly get = (): Preferences => this.#value;

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  };

  get saved(): Preferences {
    return this.#platform.preferences.get();
  }

  preview(patch: AppearancePatch | null): void {
    this.#preview = patch;
    this.#refresh();
  }

  commit(patch: AppearancePatch): Promise<void> {
    this.#preview = null;
    const saving = this.#platform.update(patch);
    this.#refresh();
    return saving;
  }

  #refresh(): void {
    const saved = this.#platform.preferences.get();
    const next = this.#preview === null ? saved : applyPatch(saved, this.#preview);
    if (samePreferences(next, this.#value)) {
      return;
    }
    this.#value = next;
    for (const listener of [...this.#listeners]) {
      listener();
    }
  }
}
