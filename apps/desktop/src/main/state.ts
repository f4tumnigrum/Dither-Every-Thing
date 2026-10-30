import {
  defaultPreferences,
  parseLanguageChoice,
  parsePreferences,
  type LanguageChoice,
  type Preferences,
} from "@dither/ui/shell";

export interface WindowEntry {
  readonly name: string;
  readonly view: string;
}

export interface ShellState {
  readonly appearance: Preferences;
  readonly language: LanguageChoice;
  readonly windows: readonly WindowEntry[];
}

export const emptyState: ShellState = { appearance: defaultPreferences, language: "system", windows: [] };

const windowName = /^window-[1-9][0-9]{0,2}$/;

export function viewOf(url: string): string | null {
  const parsed = URL.parse(url);
  if (parsed?.protocol !== "app:" || parsed.host !== "dither") {
    return null;
  }
  return `${parsed.pathname}${parsed.search}${parsed.hash}`;
}

function entryOf(value: unknown): WindowEntry | null {
  if (typeof value !== "object" || value === null || !("name" in value) || !("view" in value)) {
    return null;
  }
  const { name, view } = value;
  if (typeof name !== "string" || !windowName.test(name) || typeof view !== "string" || !view.startsWith("/")) {
    return null;
  }
  return viewOf(`app://dither${view}`) === view ? { name, view } : null;
}

export function parseState(text: string): ShellState {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return emptyState;
  }
  if (typeof value !== "object" || value === null) {
    return emptyState;
  }
  const appearance = parsePreferences("appearance" in value ? value.appearance : undefined);
  const language = parseLanguageChoice("language" in value ? value.language : undefined);
  const listed: unknown[] = "windows" in value && Array.isArray(value.windows) ? value.windows : [];
  const windows: WindowEntry[] = [];
  for (const item of listed) {
    const entry = entryOf(item);
    if (entry !== null && !windows.some((known) => known.name === entry.name)) {
      windows.push(entry);
    }
  }
  return { appearance, language, windows };
}

export function withAppearance(state: ShellState, appearance: Preferences): ShellState {
  return { ...state, appearance };
}

export function withLanguage(state: ShellState, language: LanguageChoice): ShellState {
  return { ...state, language };
}

export function withWindow(state: ShellState, entry: WindowEntry): ShellState {
  return { ...state, windows: [...state.windows.filter((known) => known.name !== entry.name), entry] };
}

export function withView(state: ShellState, name: string, view: string): ShellState {
  return { ...state, windows: state.windows.map((known) => (known.name === name ? { name, view } : known)) };
}

export function withoutWindow(state: ShellState, name: string): ShellState {
  return { ...state, windows: state.windows.filter((known) => known.name !== name) };
}
