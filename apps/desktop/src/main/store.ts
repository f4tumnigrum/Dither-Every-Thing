import { readFileSync, renameSync, writeFileSync } from "node:fs";
import { log } from "./log";
import { emptyState, parseState, type ShellState } from "./state";

const delay = 300;

function read(file: string): ShellState {
  try {
    return parseState(readFileSync(file, "utf8"));
  } catch {
    return emptyState;
  }
}

export class StateFile {
  readonly #file: string;
  #state: ShellState;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(file: string) {
    this.#file = file;
    this.#state = read(file);
  }

  get state(): ShellState {
    return this.#state;
  }

  update(change: (state: ShellState) => ShellState): void {
    this.#state = change(this.#state);
    this.#timer ??= setTimeout(() => {
      this.flush();
    }, delay);
  }

  flush(): void {
    clearTimeout(this.#timer);
    this.#timer = undefined;
    const temporary = `${this.#file}.tmp`;
    try {
      writeFileSync(temporary, `${JSON.stringify(this.#state, null, 2)}\n`);
      renameSync(temporary, this.#file);
    } catch (error) {
      log("warn", `shell state not saved: ${String(error)}`);
    }
  }
}
