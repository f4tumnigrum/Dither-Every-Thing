import { createContext, useContext } from "react";
import type { Language } from "../../shell";
import { en, type StudioText } from "./en";
import { zhHans } from "./zh-hans";

export type { StudioText } from "./en";

export const studioTexts: Readonly<Record<Language, StudioText>> = { en, "zh-Hans": zhHans };

export const StudioTextContext = createContext<StudioText>(en);

export function useStudioText(): StudioText {
  return useContext(StudioTextContext);
}
