import { createContext, useContext } from "react";
import { texts, type Text } from "./shell";

export const TextContext = createContext<Text>(texts.en);

export function useText(): Text {
  return useContext(TextContext);
}
