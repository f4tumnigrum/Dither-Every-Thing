import { familyName, fontFamilies } from "../shell";

const loaders: Readonly<Record<string, () => Promise<unknown>>> = {
  "Inter Variable": () => import("@fontsource-variable/inter"),
  "Montserrat Variable": () => import("@fontsource-variable/montserrat"),
  "DM Sans Variable": () => import("@fontsource-variable/dm-sans"),
  "Plus Jakarta Sans Variable": () => import("@fontsource-variable/plus-jakarta-sans"),
  "Outfit Variable": () => import("@fontsource-variable/outfit"),
  "Open Sans Variable": () => import("@fontsource-variable/open-sans"),
  "Libre Baskerville Variable": () => import("@fontsource-variable/libre-baskerville"),
  "Source Code Pro Variable": () => import("@fontsource-variable/source-code-pro"),
  "Roboto Variable": () => import("@fontsource-variable/roboto"),
  "Quicksand Variable": () => import("@fontsource-variable/quicksand"),
  "Oxanium Variable": () => import("@fontsource-variable/oxanium"),
  "Merriweather Variable": () => import("@fontsource-variable/merriweather"),
  "Lora Variable": () => import("@fontsource-variable/lora"),
  "Source Serif 4 Variable": () => import("@fontsource-variable/source-serif-4"),
  "Playfair Display Variable": () => import("@fontsource-variable/playfair-display"),
  "JetBrains Mono Variable": () => import("@fontsource-variable/jetbrains-mono"),
  "Fira Code Variable": () => import("@fontsource-variable/fira-code"),
  "Roboto Mono Variable": () => import("@fontsource-variable/roboto-mono"),
  Poppins: () =>
    Promise.all([
      import("@fontsource/poppins/400.css"),
      import("@fontsource/poppins/500.css"),
      import("@fontsource/poppins/600.css"),
      import("@fontsource/poppins/700.css"),
    ]),
  "Architects Daughter": () => import("@fontsource/architects-daughter"),
  Antic: () => import("@fontsource/antic"),
  "Space Mono": () => Promise.all([import("@fontsource/space-mono/400.css"), import("@fontsource/space-mono/700.css")]),
  "IBM Plex Mono": () =>
    Promise.all([
      import("@fontsource/ibm-plex-mono/400.css"),
      import("@fontsource/ibm-plex-mono/500.css"),
      import("@fontsource/ibm-plex-mono/600.css"),
      import("@fontsource/ibm-plex-mono/700.css"),
    ]),
  "Ubuntu Mono": () =>
    Promise.all([import("@fontsource/ubuntu-mono/400.css"), import("@fontsource/ubuntu-mono/700.css")]),
};

const requested = new Set<string>();

export function loadFonts(stacks: readonly string[]): void {
  for (const family of stacks.flatMap(fontFamilies).map(familyName)) {
    const load = loaders[family];
    if (load !== undefined && !requested.has(family)) {
      requested.add(family);
      load().catch(() => {
        requested.delete(family);
      });
    }
  }
}
