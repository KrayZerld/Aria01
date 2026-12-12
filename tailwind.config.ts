import type { Config } from "tailwindcss";

const config: Config = {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        canvas: "rgb(var(--bg-canvas-rgb) / <alpha-value>)",
        darkroom: "rgb(var(--bg-darkroom-rgb) / <alpha-value>)",
        surface: "rgb(var(--bg-surface-rgb) / <alpha-value>)",
        elevated: "rgb(var(--bg-elevated-rgb) / <alpha-value>)",
        subtle: "rgb(var(--bg-subtle-rgb) / <alpha-value>)",
        ink: {
          primary: "rgb(var(--ink-primary-rgb) / <alpha-value>)",
          secondary: "rgb(var(--ink-secondary-rgb) / <alpha-value>)",
          muted: "rgb(var(--ink-muted-rgb) / <alpha-value>)",
          inverse: "rgb(var(--ink-inverse-rgb) / <alpha-value>)",
        },
        signal: {
          DEFAULT: "rgb(var(--signal-rgb) / <alpha-value>)",
          soft: "var(--signal-soft)",
        },
        danger: "rgb(var(--danger-rgb) / <alpha-value>)",
      },
      borderColor: {
        hairline: "var(--border-hairline)",
        strong: "var(--border-strong)",
        faint: "var(--border-faint)",
      },
      divideColor: {
        hairline: "var(--border-hairline)",
        faint: "var(--border-faint)",
      },
      fontFamily: {
        sans: [
          '"Inter Variable"',
          "Inter",
          '"Noto Sans SC"',
          '"PingFang SC"',
          '"Hiragino Sans"',
          '"Yu Gothic"',
          '"Segoe UI Variable"',
          '"Microsoft YaHei"',
          "sans-serif",
        ],
        mono: [
          '"JetBrains Mono Variable"',
          '"JetBrains Mono"',
          '"Cascadia Mono"',
          '"SF Mono"',
          '"Noto Sans SC"',
          '"PingFang SC"',
          '"Hiragino Sans"',
          '"Yu Gothic"',
          '"Microsoft YaHei"',
          "ui-monospace",
          "sans-serif",
        ],
      },
      borderRadius: {
        cover: "var(--radius-cover)",
        control: "var(--radius-control)",
        modal: "var(--radius-modal)",
      },
      fontSize: {
        "2xs": ["10.5px", { lineHeight: "1.4" }],
        micro: ["11px", { lineHeight: "1.4" }],
        caption: ["11.5px", { lineHeight: "1.45" }],
        label: ["12px", { lineHeight: "1.45" }],
        "body-sm": ["12.5px", { lineHeight: "1.5" }],
        body: ["13px", { lineHeight: "1.5" }],
        "body-md": ["13.5px", { lineHeight: "1.5" }],
        "title-sm": ["14px", { lineHeight: "1.42" }],
      },
    },
  },
  plugins: [],
};

export default config;
