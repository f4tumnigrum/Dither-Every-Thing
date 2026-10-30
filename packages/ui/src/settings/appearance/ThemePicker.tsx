import { Import } from "lucide-react";
import { useMemo, useState } from "react";
import { Button } from "../../components/button";
import {
  Combobox,
  ComboboxCollection,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxGroup,
  ComboboxInput,
  ComboboxItem,
  ComboboxLabel,
  ComboboxList,
  ComboboxTrigger,
} from "../../components/combobox";
import type { Theme, ThemeSource } from "../../shell";
import { useText } from "../../text";
import { Swatches } from "./previews";

interface ThemeGroup {
  readonly value: ThemeSource;
  readonly items: readonly Theme[];
}

const sources: readonly ThemeSource[] = ["dither", "tweakcn", "saved"];

export function ThemePicker({
  themes,
  current,
  onPreview,
  onChoose,
  onImport,
}: {
  readonly themes: readonly Theme[];
  readonly current: Theme;
  readonly onPreview: (id: string | null) => void;
  readonly onChoose: (id: string) => void;
  readonly onImport: () => void;
}) {
  const t = useText().look.theme;
  const [open, setOpen] = useState(false);
  const groups = useMemo<ThemeGroup[]>(
    () =>
      sources
        .map((value) => ({ value, items: themes.filter((theme) => theme.source === value) }))
        .filter((group) => group.items.length > 0),
    [themes],
  );
  return (
    <Combobox<Theme>
      items={groups}
      value={current}
      open={open}
      itemToStringLabel={(theme) => theme.name}
      isItemEqualToValue={(item, value) => item.id === value.id}
      onOpenChange={(next) => {
        setOpen(next);
        if (!next) {
          onPreview(null);
        }
      }}
      onItemHighlighted={(theme, details) => {
        if (details.reason === "keyboard" && theme !== undefined) {
          onPreview(theme.id);
        }
      }}
      onValueChange={(theme) => {
        if (theme !== null) {
          onChoose(theme.id);
        }
      }}
    >
      <ComboboxTrigger
        aria-label={t.title}
        className="flex h-7 w-[min(13.5rem,40vw)] min-w-0 items-center gap-2 rounded-lg bg-(--control) px-2 text-ui-label text-foreground/85 outline-none hover:bg-(--control-hover) focus-visible:ring-2 focus-visible:ring-ring/50 data-popup-open:bg-(--control-hover)"
      >
        <Swatches styles={current.styles} />
        <span className="min-w-0 flex-1 truncate text-start" data-testid="current-theme">
          {current.name}
        </span>
      </ComboboxTrigger>
      <ComboboxContent
        align="end"
        className="w-72 min-w-72 *:data-[slot=input-group]:h-7 *:data-[slot=input-group]:border-0 *:data-[slot=input-group]:bg-(--control)"
      >
        <ComboboxInput showTrigger={false} placeholder={t.search} aria-label={t.search} />
        <ComboboxEmpty>{t.noMatch}</ComboboxEmpty>
        <ComboboxList className="max-h-[min(22rem,calc(var(--available-height)-5.5rem))]">
          {(group: ThemeGroup) => (
            <ComboboxGroup key={group.value} items={group.items}>
              <ComboboxLabel>{t.groups[group.value]}</ComboboxLabel>
              <ComboboxCollection>
                {(theme: Theme) => (
                  <ComboboxItem key={theme.id} value={theme} className="text-ui-label">
                    <Swatches styles={theme.styles} />
                    <span className="min-w-0 truncate">{theme.name}</span>
                  </ComboboxItem>
                )}
              </ComboboxCollection>
            </ComboboxGroup>
          )}
        </ComboboxList>
        <div className="p-1 pt-0">
          <Button
            variant="ghost"
            size="sm"
            className="w-full justify-start font-normal text-muted-foreground hover:text-foreground"
            onClick={() => {
              setOpen(false);
              onPreview(null);
              onImport();
            }}
          >
            <Import data-icon="inline-start" />
            {t.importTheme}
          </Button>
        </div>
      </ComboboxContent>
    </Combobox>
  );
}
