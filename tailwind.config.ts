import type { Config } from "tailwindcss";

const config: Config = {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        canvas: "var(--bg-canvas)",
        surface: "var(--bg-surface)",
        elevated: "var(--bg-elevated)",
        subtle: "var(--bg-subtle)",
        ink: {
          primary: "var(--ink-primary)",
          secondary: "var(--ink-secondary)",
          muted: "var(--ink-muted)",
          inverse: "var(--ink-inverse)",
        },
        signal: {
          DEFAULT: "var(--signal)",
          soft: "var(--signal-soft)",
        },
        danger: "var(--danger)",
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
      },
    },
  },
  plugins: [],
};

export default config;
