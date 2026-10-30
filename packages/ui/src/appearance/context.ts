import { createContext, useContext } from "react";
import type { LiveAppearance } from "./live";

export const AppearanceContext = createContext<LiveAppearance | null>(null);

export function useAppearance(): LiveAppearance {
  const appearance = useContext(AppearanceContext);
  if (appearance === null) {
    throw new Error("the appearance is provided by the app");
  }
  return appearance;
}
