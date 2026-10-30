import { RotateCcw, Undo2 } from "lucide-react";
import { useCallback, useState } from "react";
import { useAppearance } from "../../appearance/context";
import { Button } from "../../components/button";
import { useReadable } from "../../hooks/use-readable";
import type { Platform } from "../../platform";
import {
  applyPatch,
  isDefault,
  resetPatch,
  restorePatch,
  samePreferences,
  type AppearancePatch,
  type Preferences,
} from "../../shell";
import { useText } from "../../text";
import { ThemeSection } from "./ThemeSection";
import { TransparencySection } from "./TransparencySection";
import { TypographySection } from "./TypographySection";
import { WallpaperSection } from "./WallpaperSection";

interface Reset {
  readonly before: Preferences;
  readonly after: Preferences;
}

export function AppearancePage({ platform }: { readonly platform: Platform }) {
  const text = useText();
  const look = text.look;
  const appearance = useAppearance();
  const preferences = useReadable(appearance);
  const saved = useReadable(platform.preferences);
  const surface = useReadable(platform.surface);
  const [failed, setFailed] = useState(false);
  const [reset, setReset] = useState<Reset | null>(null);

  const commit = useCallback(
    (patch: AppearancePatch): void => {
      setFailed(false);
      appearance.commit(patch).catch(() => {
        setFailed(true);
      });
    },
    [appearance],
  );
  const preview = useCallback(
    (patch: AppearancePatch | null): void => {
      appearance.preview(patch);
    },
    [appearance],
  );

  const undoable = reset !== null && samePreferences(reset.after, saved);
  const action = undoable ? (
    <Button
      variant="secondary"
      size="sm"
      onClick={() => {
        commit(restorePatch(reset.before));
        setReset(null);
      }}
    >
      <Undo2 data-icon="inline-start" />
      {look.undo}
    </Button>
  ) : isDefault(saved) ? null : (
    <Button
      variant="secondary"
      size="sm"
      onClick={() => {
        setReset({ before: saved, after: applyPatch(saved, resetPatch) });
        commit(resetPatch);
      }}
    >
      <RotateCcw data-icon="inline-start" />
      {look.reset}
    </Button>
  );

  return (
    <div className="flex min-w-0 flex-col gap-3">
      <header className="mb-2 flex min-h-9 items-start gap-4 px-1">
        <div className="min-w-0 flex-1">
          <h1 className="text-heading font-semibold tracking-tight">{text.settings.appearance}</h1>
          <p className="mt-0.5 text-ui-body text-muted-foreground">{look.description}</p>
          <p role="status" className="text-ui-caption text-destructive empty:hidden">
            {failed ? text.settings.saveError : ""}
          </p>
        </div>
        {action}
      </header>
      <ThemeSection preferences={preferences} platform={platform} surface={surface} preview={preview} commit={commit} />
      <TypographySection preferences={preferences} os={platform.os} preview={preview} commit={commit} />
      <WallpaperSection
        wallpaper={preferences.wallpaper}
        wallpapers={platform.wallpapers}
        preview={preview}
        commit={commit}
      />
      <TransparencySection
        preferences={preferences}
        surface={surface}
        wallpapers={platform.wallpapers}
        os={platform.os}
        preview={preview}
        commit={commit}
      />
    </div>
  );
}
