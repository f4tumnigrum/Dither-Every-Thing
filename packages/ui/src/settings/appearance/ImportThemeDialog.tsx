import { ExternalLink, Import } from "lucide-react";
import { useId, useMemo, useState } from "react";
import { Button } from "../../components/button";
import { newId } from "../../lib/id";
import { cn } from "../../lib/utils";
import { importStyles, maxSavedThemes, maxThemeName, themeName, tweakcnEditor, type SavedTheme } from "../../shell";
import { useText } from "../../text";
import { CodeField, ControlRow, TextField } from "../controls";
import { DialogButton, SettingsDialog } from "../dialogs";
import { Swatches, ThemePreview } from "./previews";

function listed(names: readonly string[]): string {
  return names.length > 6 ? `${names.slice(0, 6).join(", ")}, …` : names.join(", ");
}

const placeholder = ":root {\n  --background: oklch(1 0 0);\n}\n\n.dark {\n  --background: oklch(0.145 0 0);\n}";

export function ImportThemeDialog({
  open,
  full,
  onOpenChange,
  onOpenLink,
  onImport,
}: {
  readonly open: boolean;
  readonly full: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onOpenLink: (url: string) => void;
  readonly onImport: (theme: SavedTheme) => void;
}) {
  const t = useText().look.theme.importing;
  const [code, setCode] = useState("");
  const [name, setName] = useState("");
  const codeId = useId();
  const parsed = useMemo(() => importStyles(code), [code]);
  const suggested = themeName(parsed?.name) ?? t.defaultName;
  const invalid = code.trim() !== "" && parsed === null;
  const close = (next: boolean): void => {
    if (!next) {
      setCode("");
      setName("");
    }
    onOpenChange(next);
  };
  const notes: { readonly text: string; readonly error: boolean }[] = [];
  if (full) {
    notes.push({ text: t.full(maxSavedThemes), error: true });
  }
  if (invalid) {
    notes.push({ text: t.invalid, error: true });
  }
  if (parsed !== null && !parsed.dark) {
    notes.push({ text: t.noDark, error: false });
  }
  if (parsed !== null && parsed.invalid.length > 0) {
    notes.push({ text: t.unusable(listed(parsed.invalid)), error: false });
  }
  if (parsed !== null && parsed.ignored.length > 0) {
    notes.push({ text: t.ignored(listed(parsed.ignored)), error: false });
  }
  const save = (): void => {
    if (parsed === null || full) {
      return;
    }
    onImport({ id: newId(), name: themeName(name) ?? suggested, styles: parsed.styles });
    close(false);
  };
  return (
    <SettingsDialog
      open={open}
      icon={Import}
      title={t.title}
      description={t.description}
      width="lg"
      onOpenChange={close}
      actions={
        <>
          <DialogButton
            onClick={() => {
              close(false);
            }}
          >
            {t.cancel}
          </DialogButton>
          <DialogButton primary disabled={parsed === null || full} onClick={save}>
            {t.save}
          </DialogButton>
        </>
      }
    >
      <div className="flex min-w-0 flex-col gap-1.5 px-2.5 pt-1 pb-1.5">
        <div className="flex min-h-6 items-center justify-between gap-2">
          <label htmlFor={codeId} className="text-ui-body text-foreground/88">
            {t.code}
          </label>
          <Button
            variant="ghost"
            size="xs"
            onClick={() => {
              onOpenLink(tweakcnEditor);
            }}
          >
            <ExternalLink data-icon="inline-start" />
            {t.open}
          </Button>
        </div>
        <CodeField
          id={codeId}
          value={code}
          spellCheck={false}
          autoCapitalize="off"
          autoComplete="off"
          placeholder={placeholder}
          aria-invalid={invalid ? true : undefined}
          className="h-44"
          onChange={(event) => {
            setCode(event.target.value);
          }}
        />
      </div>
      <ControlRow
        title={t.name}
        control={
          <TextField
            value={name}
            maxLength={maxThemeName}
            aria-label={t.name}
            placeholder={suggested}
            className="w-[min(15rem,42vw)]"
            onChange={(event) => {
              setName(event.target.value);
            }}
          />
        }
      />
      <ControlRow
        title={t.preview}
        control={
          <>
            {parsed === null ? null : <Swatches styles={parsed.styles} />}
            <span
              className="flex h-10 w-16 flex-none overflow-hidden rounded-md bg-foreground/5 p-0.5 ring-1 ring-foreground/8"
              data-testid="import-preview"
              aria-hidden
            >
              {parsed === null ? null : <ThemePreview styles={parsed.styles} />}
            </span>
          </>
        }
      />
      <ul role="status" className="flex min-w-0 flex-col gap-0.5 px-2.5 pt-1 empty:hidden">
        {notes.map((note) => (
          <li
            key={note.text}
            className={cn(
              "text-ui-caption [overflow-wrap:anywhere]",
              note.error ? "text-destructive" : "text-muted-foreground",
            )}
          >
            {note.text}
          </li>
        ))}
      </ul>
    </SettingsDialog>
  );
}
