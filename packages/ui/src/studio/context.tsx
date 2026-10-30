import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { useReadable } from "../hooks/use-readable";
import type { Platform } from "../platform";
import { openLibrary } from "./library";
import { Studio } from "./studio";
import { studioTexts, StudioTextContext } from "./text";

const StudioContext = createContext<Studio | null>(null);

export function useStudio(): Studio {
  const studio = useContext(StudioContext);
  if (studio === null) {
    throw new Error("the studio is provided by the app");
  }
  return studio;
}

/**
 * Gives the app its studio, which lives as long as the window: it connects to the engine once and
 * keeps the connection through every route, so a work opens without waiting.
 */
export function StudioProvider({ platform, children }: { readonly platform: Platform; readonly children: ReactNode }) {
  const { language } = useReadable(platform.language);
  const [studio] = useState(() => new Studio(platform.engine, openLibrary()));
  useEffect(() => {
    studio.start();
    const leave = (): void => {
      studio.flush();
    };
    window.addEventListener("pagehide", leave);
    return () => {
      window.removeEventListener("pagehide", leave);
    };
  }, [studio]);
  return (
    <StudioContext value={studio}>
      <StudioTextContext value={studioTexts[language]}>{children}</StudioTextContext>
    </StudioContext>
  );
}
