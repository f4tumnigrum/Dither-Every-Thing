import { Info } from "lucide-react";
import type { Platform } from "../platform";
import { useText } from "../text";
import { ControlRow, Section } from "./controls";

function Value({ children }: { readonly children: string }) {
  return <span className="text-ui-body text-muted-foreground tabular-nums select-text">{children}</span>;
}

export function AboutPage({ platform }: { readonly platform: Platform }) {
  const text = useText();
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <header className="mb-2 px-1">
        <h1 className="text-heading font-semibold tracking-tight">{text.settings.about}</h1>
      </header>
      <Section icon={Info} title={text.app}>
        <ControlRow
          title={text.app}
          control={<Value>{platform.kind === "desktop" ? text.about.desktop : text.about.web}</Value>}
        />
        <ControlRow
          title={text.about.version}
          control={<Value>{platform.version === "" ? "—" : platform.version}</Value>}
        />
        <ControlRow title={text.about.platform} control={<Value>{text.about.os[platform.os]}</Value>} />
      </Section>
    </div>
  );
}
