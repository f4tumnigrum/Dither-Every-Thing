import { useEffect } from "react";

/**
 * Has `target` read its colors again whenever the theme, scheme or artwork tint changes. Artwork
 * colors ease in over a moment, so they are read once more after they have arrived.
 */
export function useColorRefresh(target: { refreshColors(): void } | null): void {
  useEffect(() => {
    if (target === null) {
      return;
    }
    let settle: ReturnType<typeof setTimeout> | undefined;
    const refresh = (): void => {
      target.refreshColors();
      clearTimeout(settle);
      settle = setTimeout(() => {
        target.refreshColors();
      }, 900);
    };
    const observer = new MutationObserver(refresh);
    observer.observe(document.documentElement, { attributes: true });
    const scheme = window.matchMedia("(prefers-color-scheme: dark)");
    scheme.addEventListener("change", refresh);
    return () => {
      observer.disconnect();
      scheme.removeEventListener("change", refresh);
      clearTimeout(settle);
    };
  }, [target]);
}
