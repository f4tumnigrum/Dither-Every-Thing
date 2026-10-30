import type { Language } from "../language";
import { en, type Text } from "./en";
import { zhHans } from "./zh-hans";

export type { Text } from "./en";

export const texts: Readonly<Record<Language, Text>> = { en, "zh-Hans": zhHans };
