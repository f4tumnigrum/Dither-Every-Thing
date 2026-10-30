import type { Os } from "./window";

export type CommandId = "work.new" | "settings.open" | "sidebar.toggle" | "focus.next" | "focus.previous";

export interface Command {
  readonly id: CommandId;
  readonly mac: readonly string[];
  readonly other: readonly string[];
  readonly menu: "app" | "file" | "view" | null;
}

export const commands: readonly Command[] = [
  { id: "work.new", mac: ["Command+N"], other: ["Ctrl+N"], menu: "file" },
  { id: "settings.open", mac: ["Command+,"], other: ["Ctrl+,"], menu: "app" },
  { id: "sidebar.toggle", mac: ["Ctrl+Command+S"], other: ["Ctrl+B"], menu: "view" },
  { id: "focus.next", mac: ["F6", "Ctrl+F6"], other: ["F6"], menu: null },
  { id: "focus.previous", mac: ["Shift+F6", "Ctrl+Shift+F6"], other: ["Shift+F6"], menu: null },
];

export function isCommandId(value: unknown): value is CommandId {
  return commands.some((command) => command.id === value);
}

export function keysFor(command: Command, os: Os): readonly string[] {
  return os === "mac" ? command.mac : command.other;
}

export interface KeyPress {
  readonly key: string;
  readonly metaKey: boolean;
  readonly ctrlKey: boolean;
  readonly altKey: boolean;
  readonly shiftKey: boolean;
}

function split(accelerator: string): { readonly modifiers: readonly string[]; readonly key: string } {
  const parts = accelerator.split("+");
  const key = parts.pop() ?? "";
  return { modifiers: parts, key };
}

function matches(accelerator: string, press: KeyPress): boolean {
  const { modifiers, key } = split(accelerator);
  return (
    press.key.toLowerCase() === key.toLowerCase() &&
    press.metaKey === modifiers.includes("Command") &&
    press.ctrlKey === modifiers.includes("Ctrl") &&
    press.altKey === modifiers.includes("Alt") &&
    press.shiftKey === modifiers.includes("Shift")
  );
}

export function commandFor(press: KeyPress, os: Os, included: (command: Command) => boolean): CommandId | null {
  const found = commands.find(
    (command) => included(command) && keysFor(command, os).some((accelerator) => matches(accelerator, press)),
  );
  return found?.id ?? null;
}

const macSymbols = [
  ["Ctrl", "⌃"],
  ["Alt", "⌥"],
  ["Shift", "⇧"],
  ["Command", "⌘"],
] as const;

export function shortcut(accelerator: string, os: Os): string {
  const { modifiers, key } = split(accelerator);
  const name = key.length === 1 ? key.toUpperCase() : key;
  if (os === "mac") {
    const symbols = macSymbols.filter(([modifier]) => modifiers.includes(modifier)).map(([, symbol]) => symbol);
    return [...symbols, name].join("");
  }
  return [...["Ctrl", "Alt", "Shift"].filter((modifier) => modifiers.includes(modifier)), name].join("+");
}

export function shortcutFor(id: CommandId, os: Os): string | null {
  const command = commands.find((candidate) => candidate.id === id);
  const [accelerator] = command === undefined ? [] : keysFor(command, os);
  return accelerator === undefined ? null : shortcut(accelerator, os);
}
