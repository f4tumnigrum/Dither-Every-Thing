import { Languages } from "lucide-react";
import { useState } from "react";
import { useReadable } from "../hooks/use-readable";
import type { Platform } from "../platform";
import { languageChoices, languageNames, type LanguageChoice, type LanguageState, type Text } from "../shell";
import { useText } from "../text";
import { ChoiceSelect, ControlRow, Section, type SelectOption } from "./controls";

function languageOption(choice: LanguageChoice, state: LanguageState, text: Text): SelectOption<LanguageChoice> {
  if (choice === "system") {
    return { value: choice, label: text.general.language.system(languageNames[state.system]) };
  }
  return { value: choice, label: languageNames[choice], lang: choice };
}

export function GeneralPage({ platform }: { readonly platform: Platform }) {
  const text = useText();
  const t = text.general.language;
  const state = useReadable(platform.language);
  const [failed, setFailed] = useState(false);
  const hint =
    state.choice === "system"
      ? t.followsSystem[platform.kind]
      : platform.kind === "desktop" && state.language !== state.system
        ? t.systemDrawn
        : t.applies;
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <header className="mb-2 px-1">
        <h1 className="text-heading font-semibold tracking-tight">{text.settings.general}</h1>
        <p className="mt-0.5 text-ui-body text-muted-foreground">{text.general.description}</p>
        <p role="status" className="text-ui-caption text-destructive empty:hidden">
          {failed ? text.settings.saveError : ""}
        </p>
      </header>
      <Section icon={Languages} title={t.title} description={t.description}>
        <ControlRow
          title={t.choice}
          description={hint}
          control={
            <ChoiceSelect
              label={t.choice}
              value={state.choice}
              options={languageChoices.map((choice) => languageOption(choice, state, text))}
              onValueChange={(choice) => {
                setFailed(false);
                platform.setLanguage(choice).catch(() => {
                  setFailed(true);
                });
              }}
            />
          }
        />
      </Section>
    </div>
  );
}
