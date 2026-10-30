import type { BaseWindow, ContextMenuParams, MenuItemConstructorOptions } from "electron";
import { commands, type Command, type CommandId, type Os, type Text } from "@dither/ui/shell";

export interface MenuActions {
  command(window: BaseWindow | undefined, id: CommandId): void;
  zoom(window: BaseWindow | undefined, change: number | null): void;
}

export interface MenuSetup {
  readonly os: Os;
  readonly name: string;
  readonly text: Text;
  readonly develop: boolean;
}

export interface TextActions {
  replace(word: string): void;
  learn(word: string): void;
  lookUp(): void;
}

type Item = MenuItemConstructorOptions;

const available: ReadonlySet<CommandId> = new Set(["work.new", "settings.open", "sidebar.toggle"]);

const separator: Item = { type: "separator" };

function commandItem(command: Command, setup: MenuSetup, actions: MenuActions): Item {
  const [accelerator] = setup.os === "mac" ? command.mac : command.other;
  return {
    label: setup.text.commands[command.id],
    ...(accelerator === undefined ? {} : { accelerator }),
    enabled: available.has(command.id),
    click: (_item, window) => {
      actions.command(window, command.id);
    },
  };
}

function zoomItem(label: string, accelerator: string, change: number | null, actions: MenuActions): Item {
  return {
    label,
    accelerator,
    click: (_item, window) => {
      actions.zoom(window, change);
    },
  };
}

export function applicationTemplate(setup: MenuSetup, actions: MenuActions): Item[] {
  const { os, name } = setup;
  const mac = os === "mac";
  const words = setup.text.menu(os);
  const group = (menu: Command["menu"]): Item[] =>
    commands.filter((command) => command.menu === menu).map((command) => commandItem(command, setup, actions));
  const develop: Item[] = setup.develop
    ? [separator, { role: "reload", label: words.reload }, { role: "toggleDevTools", label: words.devTools }]
    : [];
  const view: Item[] = [
    ...group("view"),
    separator,
    zoomItem(words.actualSize, "CommandOrControl+0", null, actions),
    zoomItem(words.zoomIn, "CommandOrControl+Plus", 0.5, actions),
    { ...zoomItem(words.zoomIn, "CommandOrControl+=", 0.5, actions), visible: false, acceleratorWorksWhenHidden: true },
    zoomItem(words.zoomOut, "CommandOrControl+-", -0.5, actions),
    separator,
    { role: "togglefullscreen", label: words.fullScreen },
    ...develop,
  ];
  const editing: Item[] = mac
    ? [
        { role: "pasteAndMatchStyle", label: words.pasteAndMatchStyle },
        { role: "delete", label: words.delete },
        { role: "selectAll", label: words.selectAll },
        separator,
        {
          label: words.speech,
          submenu: [
            { role: "startSpeaking", label: words.startSpeaking },
            { role: "stopSpeaking", label: words.stopSpeaking },
          ],
        },
      ]
    : [{ role: "delete", label: words.delete }, separator, { role: "selectAll", label: words.selectAll }];
  const edit: Item = {
    role: "editMenu",
    label: words.edit,
    submenu: [
      { role: "undo", label: words.undo },
      { role: "redo", label: words.redo },
      separator,
      { role: "cut", label: words.cut },
      { role: "copy", label: words.copy },
      { role: "paste", label: words.paste },
      ...editing,
    ],
  };
  const windowItems: Item[] = mac
    ? [separator, { role: "front", label: words.front }]
    : [{ role: "close", label: words.close }];
  const window: Item = {
    role: "windowMenu",
    label: words.window,
    submenu: [{ role: "minimize", label: words.minimize }, { role: "zoom", label: words.zoom }, ...windowItems],
  };
  if (!mac) {
    return [
      {
        label: words.file,
        submenu: [...group("file"), ...group("app"), separator, { role: "quit", label: words.quit(name) }],
      },
      edit,
      { label: words.view, submenu: view },
      window,
    ];
  }
  return [
    {
      label: name,
      submenu: [
        { role: "about", label: words.about(name) },
        separator,
        ...group("app"),
        separator,
        { role: "services", label: words.services },
        separator,
        { role: "hide", label: words.hide(name) },
        { role: "hideOthers", label: words.hideOthers },
        { role: "unhide", label: words.showAll },
        separator,
        { role: "quit", label: words.quit(name) },
      ],
    },
    { label: words.file, submenu: [...group("file"), separator, { role: "close", label: words.close }] },
    edit,
    { label: words.view, submenu: view },
    window,
  ];
}

function excerpt(text: string): string {
  const line = text.trim().replace(/\s+/g, " ");
  return line.length > 24 ? `${line.slice(0, 24)}…` : line;
}

export function textTemplate(params: ContextMenuParams, setup: MenuSetup, actions: TextActions): Item[] {
  const words = setup.text.menu(setup.os);
  const selected = params.selectionText.trim() !== "";
  const items: Item[] = params.dictionarySuggestions.slice(0, 5).map((word) => ({
    label: word,
    click: () => {
      actions.replace(word);
    },
  }));
  if (params.misspelledWord !== "") {
    items.push({
      label: words.addToDictionary,
      click: () => {
        actions.learn(params.misspelledWord);
      },
    });
  }
  if (items.length > 0) {
    items.push(separator);
  }
  if (params.isEditable) {
    items.push(
      { role: "cut", label: words.cut, enabled: params.editFlags.canCut },
      { role: "copy", label: words.copy, enabled: params.editFlags.canCopy },
      { role: "paste", label: words.paste, enabled: params.editFlags.canPaste },
      separator,
      { role: "selectAll", label: words.selectAll, enabled: params.editFlags.canSelectAll },
    );
  } else if (selected) {
    items.push({ role: "copy", label: words.copy });
  }
  if (selected && setup.os === "mac") {
    items.push(separator, {
      label: words.lookUp(excerpt(params.selectionText)),
      click: () => {
        actions.lookUp();
      },
    });
  }
  return items;
}
