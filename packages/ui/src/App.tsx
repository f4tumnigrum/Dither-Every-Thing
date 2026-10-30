import { CSPProvider } from "@base-ui/react/csp-provider";
import { Backdrop } from "./appearance/Backdrop";
import { AppearanceContext } from "./appearance/context";
import type { LiveAppearance } from "./appearance/live";
import { TooltipProvider } from "./components/tooltip";
import { Frame } from "./frame/Frame";
import { useReadable } from "./hooks/use-readable";
import type { Platform } from "./platform";
import { texts } from "./shell";
import { StudioProvider } from "./studio/context";
import { TextContext } from "./text";

export function App({ platform, appearance }: { readonly platform: Platform; readonly appearance: LiveAppearance }) {
  const { language } = useReadable(platform.language);
  return (
    <CSPProvider disableStyleElements>
      <TextContext value={texts[language]}>
        <AppearanceContext value={appearance}>
          <TooltipProvider delay={600}>
            <Backdrop appearance={appearance} wallpapers={platform.wallpapers} />
            <StudioProvider platform={platform}>
              <Frame platform={platform} />
            </StudioProvider>
          </TooltipProvider>
        </AppearanceContext>
      </TextContext>
    </CSPProvider>
  );
}
