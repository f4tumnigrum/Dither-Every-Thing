import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { LiveAppearance } from "./appearance/live";
import { paintRoot } from "./appearance/paint";
import { canonicalize } from "./frame/route";
import type { Platform } from "./platform";

function markRoot(root: HTMLElement, platform: Platform): void {
  root.dataset["os"] = platform.os;
  root.dataset["kind"] = platform.kind;
  const activity = (): void => {
    root.dataset["active"] = String(document.hasFocus());
  };
  activity();
  window.addEventListener("focus", activity);
  window.addEventListener("blur", activity);
}

function markLanguage(root: HTMLElement, platform: Platform): void {
  const apply = (): void => {
    root.lang = platform.language.get().language;
  };
  apply();
  platform.language.subscribe(apply);
}

export function mount(element: Element, platform: Platform): void {
  const appearance = new LiveAppearance(platform);
  markRoot(document.documentElement, platform);
  markLanguage(document.documentElement, platform);
  paintRoot(document.documentElement, appearance, platform.surface);
  canonicalize();
  createRoot(element).render(
    <StrictMode>
      <App platform={platform} appearance={appearance} />
    </StrictMode>,
  );
}
