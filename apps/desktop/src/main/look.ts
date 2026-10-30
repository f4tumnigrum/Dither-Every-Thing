import { macMaterials, windowsMaterials, type Material, type MaterialChoice } from "@dither/ui/shell";

export interface SystemLook {
  readonly platform: string;
  readonly release: string;
  readonly reducedTransparency: boolean;
  readonly highContrast: boolean;
  readonly forcedColors: boolean;
}

const firstBackdropBuild = 22621;

function windowsBuild(release: string): number {
  const build = Number(release.split(".")[2]);
  return Number.isSafeInteger(build) ? build : 0;
}

export function materialsFor(platform: string, release: string): readonly MaterialChoice[] {
  if (platform === "darwin") {
    return ["auto", ...macMaterials, "solid"];
  }
  if (platform === "win32" && windowsBuild(release) >= firstBackdropBuild) {
    return ["auto", ...windowsMaterials, "solid"];
  }
  return ["solid"];
}

export function materialFor(system: SystemLook, choice: MaterialChoice): Material {
  const available = materialsFor(system.platform, system.release);
  const wanted = available.includes(choice) ? choice : "auto";
  if (wanted === "solid" || !available.includes(wanted)) {
    return "none";
  }
  if (system.reducedTransparency || system.highContrast || system.forcedColors) {
    return "none";
  }
  if (wanted === "auto") {
    return system.platform === "darwin" ? "sidebar" : "mica";
  }
  return wanted;
}

export function accentColor(value: unknown): string | null {
  return typeof value === "string" && /^[0-9a-f]{8}$/i.test(value) ? `#${value.slice(0, 6).toLowerCase()}` : null;
}
