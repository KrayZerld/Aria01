export interface AppMeta {
  /** Product display name (4 letters + 2 digits) */
  readonly name: string;
  /** Uppercase masthead word */
  readonly brandWord: string;
  /** Unique 2-digit product code */
  readonly code: string;
  /** Single-line English colophon subtitle */
  readonly subtitle: string;
  /** SPDX license label */
  readonly license: string;
  /** Author attribution */
  readonly authors: string;
  /** Homepage URL shown in Colophon copy strip */
  readonly homepage: string;
  /** Contact email shown in Colophon copy strip */
  readonly email: string;
  /** Surface mode: always-dark gallery canvas */
  readonly surfacePreset: "dual" | "darkroom";
  /** Compile-time fallback version injected by Vite */
  readonly version: string;
}

export const APP_META: AppMeta = {
  name: "Aria01",
  brandWord: "ARIA",
  code: "01",
  subtitle: "Minimalist Desktop Music Player",
  license: "APACHE-2.0",
  authors: "KrayZerld & Geminyan & Whispyrm",
  homepage: "https://krayzerld.github.io/",
  email: "Kray7erld@gmail.com",
  surfacePreset: "darkroom",
  version: typeof __APP_VERSION__ !== "undefined" ? __APP_VERSION__ : "0.4.0",
};
