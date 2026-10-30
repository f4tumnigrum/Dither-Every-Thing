import { ChevronLeft, ChevronRight, Copy, Ellipsis, ExternalLink, Import, Palette, Pencil, Trash2 } from "lucide-react";
import { useMemo, useState } from "react";
import { Button } from "../../components/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "../../components/dropdown-menu";
import type { Platform, Surface } from "../../platform";
import {
  accents,
  artworks,
  builtInThemes,
  isDitherThemeId,
  maxSavedThemes,
  maxThemeName,
  removeThemePatch,
  renameThemePatch,
  resolveAccent,
  savedThemeOf,
  saveThemePatch,
  themeCss,
  themeFor,
  themeName,
  tweakcnPreset,
  tweakcnUrl,
  type AppearancePatch,
  type Mode,
  type Preferences,
  type Theme,
} from "../../shell";
import { useText } from "../../text";
import { ControlRow, Section, Segmented, TextField } from "../controls";
import { ConfirmDialog, DialogButton, SettingsDialog } from "../dialogs";
import { ImportThemeDialog } from "./ImportThemeDialog";
import { ThemePicker } from "./ThemePicker";

const modeOrder: readonly Mode[] = ["light", "dark", "system"];

interface Status {
  readonly theme: string;
  readonly text: string;
}

function RenameDialog({
  theme,
  onClose,
  onRename,
}: {
  readonly theme: Theme | null;
  readonly onClose: () => void;
  readonly onRename: (name: string) => void;
}) {
  const t = useText().look.theme;
  const [draft, setDraft] = useState<string | null>(null);
  const value = draft ?? theme?.name ?? "";
  const name = themeName(value);
  const close = (): void => {
    setDraft(null);
    onClose();
  };
  const save = (): void => {
    if (name !== null) {
      onRename(name);
      close();
    }
  };
  return (
    <SettingsDialog
      open={theme !== null}
      icon={Pencil}
      title={t.renameTitle}
      onOpenChange={(open) => {
        if (!open) {
          close();
        }
      }}
      actions={
        <>
          <DialogButton onClick={close}>{t.cancel}</DialogButton>
          <DialogButton primary disabled={name === null} onClick={save}>
            {t.save}
          </DialogButton>
        </>
      }
    >
      <ControlRow
        title={t.name}
        control={
          <TextField
            value={value}
            maxLength={maxThemeName}
            aria-label={t.name}
            className="w-[min(15rem,42vw)]"
            onChange={(event) => {
              setDraft(event.target.value);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                save();
              }
            }}
          />
        }
      />
    </SettingsDialog>
  );
}

export function ThemeSection({
  preferences,
  platform,
  surface,
  preview,
  commit,
}: {
  readonly preferences: Preferences;
  readonly platform: Platform;
  readonly surface: Surface;
  readonly preview: (patch: AppearancePatch | null) => void;
  readonly commit: (patch: AppearancePatch) => void;
}) {
  const text = useText();
  const t = text.look.theme;
  const mode = text.look.mode;
  const [status, setStatus] = useState<Status | null>(null);
  const [importing, setImporting] = useState(false);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [removing, setRemoving] = useState<string | null>(null);
  const theme = themeFor(preferences);
  const saved = useMemo(() => preferences.savedThemes.map(savedThemeOf), [preferences.savedThemes]);
  const themes = useMemo(() => [...builtInThemes, ...saved], [saved]);
  const renamed = saved.find((item) => item.id === renaming) ?? null;
  const removed = saved.find((item) => item.id === removing) ?? null;
  const description = isDitherThemeId(theme.id) ? text.themes[theme.id] : t.kinds[theme.source];
  const accent = resolveAccent(preferences);
  const accentHint =
    preferences.accent === "auto" ? t.accentAuto : accent === "system" ? t.accentSystem[platform.os] : t.accentTheme;

  const say = (words: string): void => {
    setStatus({ theme: theme.id, text: words });
  };
  const choose = (id: string): void => {
    commit({ theme: id });
  };
  const step = (offset: number): void => {
    const at = themes.findIndex((item) => item.id === theme.id);
    const next = themes[(at + offset + themes.length) % themes.length];
    if (next !== undefined) {
      choose(next.id);
    }
  };
  const copy = async (): Promise<boolean> => {
    try {
      await platform.copyText(themeCss(theme.styles));
      return true;
    } catch {
      return false;
    }
  };
  const copyCss = async (): Promise<void> => {
    say((await copy()) ? t.copied : t.copyFailed);
  };
  const edit = async (): Promise<void> => {
    const copied = tweakcnPreset(theme) === null ? await copy() : false;
    platform.openLink(tweakcnUrl(theme));
    say(copied ? t.editingCopied : t.editing);
  };

  const controls = (
    <>
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={t.previous}
        title={t.previous}
        onClick={() => {
          step(-1);
        }}
      >
        <ChevronLeft />
      </Button>
      <ThemePicker
        themes={themes}
        current={theme}
        onPreview={(id) => {
          preview(id === null ? null : { theme: id });
        }}
        onChoose={choose}
        onImport={() => {
          setImporting(true);
        }}
      />
      <Button
        variant="ghost"
        size="icon-xs"
        aria-label={t.next}
        title={t.next}
        onClick={() => {
          step(1);
        }}
      >
        <ChevronRight />
      </Button>
      <DropdownMenu>
        <DropdownMenuTrigger render={<Button variant="ghost" size="icon-xs" aria-label={t.more} title={t.more} />}>
          <Ellipsis />
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="min-w-48">
          <DropdownMenuGroup>
            <DropdownMenuItem
              onClick={() => {
                void copyCss();
              }}
            >
              <Copy />
              {t.copy}
            </DropdownMenuItem>
            <DropdownMenuItem
              onClick={() => {
                void edit();
              }}
            >
              <ExternalLink />
              {t.edit}
            </DropdownMenuItem>
            <DropdownMenuItem
              onClick={() => {
                setImporting(true);
              }}
            >
              <Import />
              {t.importTheme}
            </DropdownMenuItem>
          </DropdownMenuGroup>
          {theme.source === "saved" ? (
            <DropdownMenuGroup className="mt-1">
              <DropdownMenuItem
                onClick={() => {
                  setRenaming(theme.id);
                }}
              >
                <Pencil />
                {t.rename}
              </DropdownMenuItem>
              <DropdownMenuItem
                variant="destructive"
                onClick={() => {
                  setRemoving(theme.id);
                }}
              >
                <Trash2 />
                {t.remove}
              </DropdownMenuItem>
            </DropdownMenuGroup>
          ) : null}
        </DropdownMenuContent>
      </DropdownMenu>
    </>
  );

  return (
    <Section icon={Palette} title={t.title} description={description} action={controls}>
      <p role="status" className="px-3 pb-1 text-ui-caption text-muted-foreground empty:hidden">
        {status?.theme === theme.id ? status.text : ""}
      </p>
      <ControlRow
        title={mode.title}
        description={mode.description}
        control={
          <Segmented
            label={mode.title}
            value={preferences.mode}
            options={modeOrder.map((value) => ({ value, label: mode.modes[value] }))}
            onValueChange={(value) => {
              commit({ mode: value });
            }}
          />
        }
      />
      {surface.accent === null ? null : (
        <ControlRow
          title={t.accent}
          description={accentHint}
          control={
            <>
              <Segmented
                label={t.accent}
                value={preferences.accent}
                options={accents.map((value) => ({ value, label: t.accents[value] }))}
                onValueChange={(value) => {
                  commit({ accent: value });
                }}
              />
              <span className="size-4 flex-none rounded-full bg-highlight ring-1 ring-foreground/15" aria-hidden />
            </>
          }
        />
      )}
      <ControlRow
        title={t.artwork}
        description={t.artworkHints[preferences.artwork]}
        control={
          <Segmented
            label={t.artwork}
            value={preferences.artwork}
            options={artworks.map((value) => ({ value, label: t.artworks[value] }))}
            onValueChange={(value) => {
              commit({ artwork: value });
            }}
          />
        }
      />
      <ImportThemeDialog
        open={importing}
        full={preferences.savedThemes.length >= maxSavedThemes}
        onOpenChange={setImporting}
        onOpenLink={platform.openLink}
        onImport={(imported) => {
          commit(saveThemePatch(preferences, imported));
        }}
      />
      <RenameDialog
        theme={renamed}
        onClose={() => {
          setRenaming(null);
        }}
        onRename={(next) => {
          if (renamed !== null) {
            commit(renameThemePatch(preferences, renamed.id, next));
          }
        }}
      />
      <ConfirmDialog
        open={removed !== null}
        icon={Trash2}
        title={t.removeTitle}
        description={removed === null ? "" : t.removeHint(removed.name, removed.id === theme.id)}
        cancel={t.cancel}
        confirm={t.confirmRemove}
        onOpenChange={(open) => {
          if (!open) {
            setRemoving(null);
          }
        }}
        onConfirm={() => {
          if (removed !== null) {
            commit(removeThemePatch(preferences, removed.id));
          }
          setRemoving(null);
        }}
      />
    </Section>
  );
}
