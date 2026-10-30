export const languages = ["en", "zh-Hans"] as const;
export const languageChoices = ["system", ...languages] as const;

export type Language = (typeof languages)[number];
export type LanguageChoice = (typeof languageChoices)[number];

export const languageNames: Readonly<Record<Language, string>> = { en: "English", "zh-Hans": "简体中文" };

export interface LanguageState {
  readonly choice: LanguageChoice;
  readonly system: Language;
  readonly language: Language;
}

function localeOf(tag: string): Intl.Locale | null {
  const cleaned = tag
    .trim()
    .replace(/[.@].*$/, "")
    .replaceAll("_", "-");
  try {
    return new Intl.Locale(cleaned).maximize();
  } catch {
    return null;
  }
}

const targets = languages.map((language) => ({ language, locale: new Intl.Locale(language).maximize() }));

export function matchLanguage(tag: string): Language | null {
  const locale = localeOf(tag);
  if (locale === null) {
    return null;
  }
  const found = targets.find(
    (target) => target.locale.language === locale.language && target.locale.script === locale.script,
  );
  return found?.language ?? null;
}

export function systemLanguage(preferred: readonly string[]): Language {
  for (const tag of preferred) {
    const found = matchLanguage(tag);
    if (found !== null) {
      return found;
    }
  }
  return "en";
}

export function languageState(choice: LanguageChoice, preferred: readonly string[]): LanguageState {
  const system = systemLanguage(preferred);
  return { choice, system, language: choice === "system" ? system : choice };
}

export function sameLanguage(first: LanguageState, second: LanguageState): boolean {
  return first.choice === second.choice && first.system === second.system && first.language === second.language;
}

export function isLanguageChoice(value: unknown): value is LanguageChoice {
  return languageChoices.some((choice) => choice === value);
}

export function parseLanguageChoice(value: unknown): LanguageChoice {
  return isLanguageChoice(value) ? value : "system";
}
