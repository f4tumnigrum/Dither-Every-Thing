import type { SettingsPage } from "../frame/route";
import type { Platform } from "../platform";
import { AboutPage } from "./AboutPage";
import { AppearancePage } from "./appearance/AppearancePage";
import { GeneralPage } from "./GeneralPage";

function Page({ page, platform }: { readonly page: SettingsPage; readonly platform: Platform }) {
  switch (page) {
    case "general":
      return <GeneralPage platform={platform} />;
    case "appearance":
      return <AppearancePage platform={platform} />;
    case "about":
      return <AboutPage platform={platform} />;
  }
}

export function SettingsView({ page, platform }: { readonly page: SettingsPage; readonly platform: Platform }) {
  return (
    <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain">
      <div className="mx-auto w-full max-w-[720px] px-6 pt-8 pb-14">
        <Page page={page} platform={platform} />
      </div>
    </div>
  );
}
