export type Schedule = (flush: () => void) => void;

export class Store<T> {
  #value: T;
  #pending = false;
  readonly #listeners = new Set<() => void>();
  readonly #schedule: Schedule;

  constructor(
    value: T,
    schedule: Schedule = (flush) => {
      queueMicrotask(flush);
    },
  ) {
    this.#value = value;
    this.#schedule = schedule;
  }

  readonly get = (): T => this.#value;

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  };

  set(value: T): void {
    if (Object.is(value, this.#value)) {
      return;
    }
    this.#value = value;
    if (this.#pending) {
      return;
    }
    this.#pending = true;
    this.#schedule(() => {
      this.#pending = false;
      for (const listener of [...this.#listeners]) {
        listener();
      }
    });
  }
}
