import type { CSSProperties } from "react";
import { useReadable } from "../hooks/use-readable";
import { cn } from "../lib/utils";
import type { Readable, Wallpapers } from "../platform";
import { wallpaperFor, type Overlay, type Preferences, type Wallpaper } from "../shell";

const sizes = { cover: "cover", contain: "contain", stretch: "100% 100%", tile: "auto" } as const;
const tints: Readonly<Record<Exclude<Overlay, "none">, string>> = {
  theme: "var(--background)",
  dark: "#000000",
  light: "#ffffff",
};

export function cssUrl(url: string): string {
  return `url("${url.replace(/["\\\n\r]/g, (character) => `\\${character}`)}")`;
}

function Picture({
  url,
  wallpaper,
  className,
}: {
  readonly url: string | null;
  readonly wallpaper: Wallpaper;
  readonly className?: string;
}) {
  if (url === null) {
    return null;
  }
  const spread = Math.ceil(wallpaper.blur * 2);
  const style: CSSProperties = {
    inset: `${String(-spread)}px`,
    backgroundImage: cssUrl(url),
    backgroundPosition: `${String(wallpaper.x)}% ${String(wallpaper.y)}%`,
    backgroundSize: sizes[wallpaper.fit],
    backgroundRepeat: wallpaper.fit === "tile" ? "repeat" : "no-repeat",
    opacity: wallpaper.opacity,
    ...(wallpaper.blur > 0 ? { filter: `blur(${String(wallpaper.blur)}px)` } : {}),
  };
  return <div className={cn("absolute transform-gpu", className)} style={style} />;
}

export function Backdrop({
  appearance,
  wallpapers,
}: {
  readonly appearance: Readable<Preferences>;
  readonly wallpapers: Wallpapers;
}) {
  const { wallpaper } = useReadable(appearance);
  const light = wallpaperFor(wallpaper, "light");
  if (light === null) {
    return null;
  }
  const dark = wallpaperFor(wallpaper, "dark") ?? light;
  const shared = dark.id === light.id;
  return (
    <div className="backdrop pointer-events-none fixed inset-0 overflow-hidden bg-background select-none" aria-hidden>
      <Picture
        url={wallpapers.url(light, "full")}
        wallpaper={wallpaper}
        {...(shared ? {} : { className: "dark:hidden" })}
      />
      {shared ? null : (
        <Picture url={wallpapers.url(dark, "full")} wallpaper={wallpaper} className="hidden dark:block" />
      )}
      {wallpaper.overlay === "none" || wallpaper.tint === 0 ? null : (
        <div
          className="absolute inset-0"
          style={{ backgroundColor: tints[wallpaper.overlay], opacity: wallpaper.tint }}
        />
      )}
    </div>
  );
}
