import type {
  AppearancePatch,
  LanguageChoice,
  LanguageState,
  Material,
  MaterialChoice,
  Preferences,
} from "@dither/ui/shell";

export interface ShellInfo {
  readonly version: string;
  readonly platform: string;
  readonly updateAvailable: boolean;
  readonly material: Material;
  readonly materials: readonly MaterialChoice[];
  readonly accent: string | null;
  readonly language: LanguageState;
}

export interface WallpaperFile {
  readonly name: string;
  readonly bytes: ArrayBuffer;
}

export interface WallpaperResult {
  readonly preferences: Preferences;
  readonly added: number;
  readonly skipped: number;
}

export interface DitherShell {
  requestPort(): void;
  openExternal(url: string): void;
  copyText(text: string): Promise<void>;
  shellInfo(): Promise<ShellInfo>;
  onShellInfo(listener: (info: ShellInfo) => void): () => void;
  setLanguage(choice: LanguageChoice): Promise<LanguageState>;
  appearance(): Promise<Preferences>;
  updateAppearance(patch: AppearancePatch): Promise<Preferences>;
  onAppearance(listener: (preferences: Preferences) => void): () => void;
  chooseWallpapers(): Promise<WallpaperResult>;
  addWallpapers(files: readonly WallpaperFile[]): Promise<WallpaperResult>;
  removeWallpaper(id: string): Promise<Preferences>;
  clearWallpapers(): Promise<Preferences>;
  onCommand(listener: (id: string) => void): () => void;
  setAttentionCount(count: number): void;
}
