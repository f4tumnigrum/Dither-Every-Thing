import { Layers } from "lucide-react";
import { Switch } from "../../components/switch";
import { useMediaQuery } from "../../frame/media";
import { cn } from "../../lib/utils";
import type { Surface, Wallpapers } from "../../platform";
import {
  isMacMaterial,
  levelSources,
  ranges,
  resolveLevels,
  wallpaperFor,
  wallpaperShown,
  type AppearancePatch,
  type Levels,
  type MaterialChoice,
  type Os,
  type Preferences,
  type Range,
  type Text,
} from "../../shell";
import { useText } from "../../text";
import { ChoiceSelect, ControlRow, RangeControl, Section, Segmented, type SelectOption } from "../controls";

const solidOnly = "(prefers-reduced-transparency: reduce), (prefers-contrast: more), (forced-colors: active)";
const floating: ReadonlySet<MaterialChoice> = new Set([
  "popover",
  "menu",
  "sheet",
  "hud",
  "fullscreen-ui",
  "tooltip",
  "selection",
]);
const levelKeys = ["sidebar", "content", "panels", "menus", "blur"] as const satisfies readonly (keyof Levels)[];
const levelRanges: Readonly<Record<keyof Levels, Range>> = {
  sidebar: ranges.surface,
  content: ranges.surface,
  panels: ranges.surface,
  menus: ranges.menu,
  blur: ranges.glass,
};
const percent = (value: number): string => `${String(Math.round(value * 100))}%`;
const pixels = (value: number): string => `${String(value)}px`;

function materialOption(choice: MaterialChoice, t: Text["look"]["transparency"]): SelectOption<MaterialChoice> {
  const label = t.materials[choice];
  if (!isMacMaterial(choice)) {
    return { value: choice, label };
  }
  return { value: choice, label, group: floating.has(choice) ? t.groups.floating : t.groups.window };
}

function shownMaterial(choice: MaterialChoice, surface: Surface): MaterialChoice {
  if (surface.materials.includes(choice)) {
    return choice;
  }
  return surface.materials.includes("auto") ? "auto" : "solid";
}

function LayersPreview({
  preferences,
  surface,
  wallpapers,
}: {
  readonly preferences: Preferences;
  readonly surface: Surface;
  readonly wallpapers: Wallpapers;
}) {
  const light = wallpaperFor(preferences.wallpaper, "light");
  const dark = wallpaperFor(preferences.wallpaper, "dark") ?? light;
  const lightUrl = light === null ? null : wallpapers.url(light, "thumb");
  const darkUrl = dark === null || dark.id === light?.id ? null : wallpapers.url(dark, "thumb");
  return (
    <div className="mx-[3px] mb-px rounded-lg bg-foreground/[0.03] p-2.5" aria-hidden>
      <div
        data-testid="layers-preview"
        className={cn(
          "relative h-32 overflow-hidden rounded-md ring-1 ring-foreground/8",
          light === null && (surface.material === "none" ? "bg-sidebar" : "layers-desktop"),
        )}
      >
        {lightUrl === null ? null : (
          <img
            src={lightUrl}
            alt=""
            className={cn("absolute inset-0 size-full object-cover", darkUrl !== null && "dark:hidden")}
          />
        )}
        {darkUrl === null ? null : (
          <img src={darkUrl} alt="" className="absolute inset-0 hidden size-full object-cover dark:block" />
        )}
        <div className="absolute inset-x-6 top-4 bottom-0 grid grid-cols-[32%_minmax(0,1fr)] overflow-hidden rounded-t-lg shadow-lg ring-1 ring-foreground/12 [backdrop-filter:var(--glass-filter)]">
          <div className="flex flex-col gap-1.5 bg-(--chrome) px-2.5 pt-5">
            <span className="h-1.5 w-3/4 rounded-full bg-foreground/22" />
            <span className="h-1.5 w-1/2 rounded-full bg-foreground/14" />
            <span className="h-1.5 w-2/3 rounded-full bg-foreground/14" />
          </div>
          <div className="flex min-w-0 flex-col">
            <div className="h-4 flex-none bg-(--chrome)" />
            <div className="flex-1 rounded-tl-md border-t border-l bg-(--canvas) p-2.5">
              <div className="flex h-9 flex-col justify-center gap-1.5 rounded-md bg-(--section) px-2 ring-1 ring-(--section-edge)">
                <span className="h-1.5 w-2/5 rounded-full bg-foreground/22" />
                <span className="h-1.5 w-3/5 rounded-full bg-foreground/12" />
              </div>
            </div>
          </div>
        </div>
        <div className="absolute right-10 bottom-3 flex h-12 w-24 flex-col justify-center gap-1.5 rounded-md bg-popover px-2 shadow-md ring-1 ring-foreground/10 [backdrop-filter:var(--menu-filter)]">
          <span className="h-1.5 w-3/4 rounded-full bg-foreground/22" />
          <span className="h-1.5 w-1/2 rounded-full bg-foreground/14" />
        </div>
      </div>
    </div>
  );
}

export function TransparencySection({
  preferences,
  surface,
  wallpapers,
  os,
  preview,
  commit,
}: {
  readonly preferences: Preferences;
  readonly surface: Surface;
  readonly wallpapers: Wallpapers;
  readonly os: Os;
  readonly preview: (patch: AppearancePatch | null) => void;
  readonly commit: (patch: AppearancePatch) => void;
}) {
  const t = useText().look.transparency;
  const reduced = useMediaQuery(solidOnly, false);
  const { transparency } = preferences;
  const translucent = surface.materials.some((choice) => choice !== "solid");
  const custom = transparency.source === "custom";
  const levels = resolveLevels(preferences);
  const through = wallpaperShown(preferences.wallpaper) ? "wallpaper" : surface.material === "none" ? null : "material";
  const materialHint = !translucent ? t.materialUnavailable : reduced ? t.materialReduced : t.materialHint;
  const levelsHint = reduced
    ? t.opaque
    : through === null
      ? t.nothing(translucent)
      : custom
        ? t.custom
        : through === "wallpaper"
          ? t.autoWallpaper
          : t.autoMaterial;
  const levelsPatch = (key: keyof Levels, value: number): AppearancePatch => ({
    transparency: { levels: { [key]: value } },
  });
  return (
    <Section icon={Layers} title={t.title} description={t.description}>
      {surface.materials.length === 0 ? null : (
        <ControlRow
          title={t.material}
          description={materialHint}
          control={
            <ChoiceSelect
              label={t.material}
              value={shownMaterial(transparency.material, surface)}
              disabled={!translucent}
              options={surface.materials.map((choice) => materialOption(choice, t))}
              onValueChange={(material) => {
                commit({ transparency: { material } });
              }}
            />
          }
        />
      )}
      {os === "mac" && translucent ? (
        <ControlRow
          title={t.inactive}
          description={t.inactiveHint}
          muted={surface.material === "none"}
          control={
            <Switch
              size="sm"
              checked={transparency.stayTranslucent}
              disabled={surface.material === "none"}
              aria-label={t.inactive}
              onCheckedChange={(stayTranslucent) => {
                commit({ transparency: { stayTranslucent } });
              }}
            />
          }
        />
      ) : null}
      <ControlRow
        title={t.levels}
        description={levelsHint}
        control={
          <Segmented
            label={t.levels}
            value={transparency.source}
            options={levelSources.map((source) => ({ value: source, label: t.sources[source] }))}
            onValueChange={(source) => {
              commit({
                transparency: source === "custom" ? { source, levels: resolveLevels(preferences) } : { source },
              });
            }}
          />
        }
      />
      {custom ? <LayersPreview preferences={preferences} surface={surface} wallpapers={wallpapers} /> : null}
      {custom
        ? levelKeys.map((key) => (
            <ControlRow
              key={key}
              title={t.surfaces[key].title}
              description={t.surfaces[key].hint}
              control={
                <RangeControl
                  value={levels[key]}
                  range={levelRanges[key]}
                  label={t.surfaces[key].label}
                  format={key === "blur" ? pixels : percent}
                  onPreview={(value) => {
                    preview(levelsPatch(key, value));
                  }}
                  onCommit={(value) => {
                    commit(levelsPatch(key, value));
                  }}
                />
              }
            />
          ))
        : null}
    </Section>
  );
}
