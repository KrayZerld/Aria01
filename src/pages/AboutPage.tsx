import { useEffect, useRef, useState } from "react";
import { Check, Globe, Mail } from "lucide-react";
import aboutAvatar from "@/assets/about-avatar.webp";
import { useToastStore } from "@/stores/useToastStore";
import { version as APP_VERSION } from "../../package.json";

const HOMEPAGE_URL = "https://krayzerld.github.io/";
const CONTACT_EMAIL = "Kray7erld@gmail.com";

export function AboutPage() {
  const [copiedField, setCopiedField] = useState<"homepage" | "email" | null>(
    null
  );
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current);
      }
    };
  }, []);

  const showToast = useToastStore((s) => s.showToast);

  const copyValue = async (field: "homepage" | "email", value: string) => {
    let copied = false;
    try {
      await navigator.clipboard.writeText(value);
      copied = true;
    } catch {
      try {
        const textarea = document.createElement("textarea");
        textarea.value = value;
        textarea.style.position = "fixed";
        textarea.style.opacity = "0";
        document.body.appendChild(textarea);
        textarea.select();
        copied = document.execCommand("copy");
        document.body.removeChild(textarea);
      } catch {
        copied = false;
      }
    }

    if (!copied) {
      showToast("复制失败，请手动选中复制");
      return;
    }

    setCopiedField(field);
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
    }
    timerRef.current = window.setTimeout(() => {
      setCopiedField(null);
      timerRef.current = null;
    }, 1800);
  };

  return (
    <div className="w-full max-w-[1120px] mx-auto space-y-8">
      {/* Header */}
      <div className="pb-6 border-b border-hairline flex flex-wrap items-end justify-between gap-4">
        <div>
          <div className="flex items-center gap-2 font-mono-num text-micro tracking-[0.14em] uppercase text-ink-muted">
            <span className="w-1.5 h-1.5 rounded-full bg-signal" />
            <span>ABOUT · COLOPHON</span>
          </div>
          <h1 className="mt-1.5 text-[42px] font-semibold tracking-[-0.035em] leading-none text-ink-primary">
            关于
          </h1>
        </div>
        <div className="font-mono-num text-caption tracking-[0.12em] uppercase text-ink-secondary">
          ARIA / 01 · v{APP_VERSION}
        </div>
      </div>

      {/* Main Identity Block */}
      <section className="w-full rounded-cover bg-surface border border-hairline overflow-hidden">
        <div className="p-7 sm:p-9 flex flex-col sm:flex-row items-start sm:items-center gap-7 border-b border-hairline">
          <div className="w-[116px] h-[116px] shrink-0 rounded-cover overflow-hidden cover-frame bg-elevated">
            <img
              src={aboutAvatar}
              alt="KrayZerld & Geminyan"
              className="w-full h-full object-cover"
            />
          </div>

          <div className="min-w-0 flex-1 space-y-2.5">
            <div className="flex flex-wrap items-center gap-2.5">
              <span className="text-[28px] font-semibold tracking-[-0.03em] text-ink-primary leading-none">
                Aria01
              </span>
              <span className="px-2 py-0.5 rounded-control border border-strong font-mono-num text-caption text-ink-primary leading-none">
                v{APP_VERSION}
              </span>
              <span className="px-2 py-0.5 rounded-control border border-hairline font-mono-num text-micro tracking-[0.06em] text-ink-secondary leading-none">
                APACHE-2.0
              </span>
            </div>

            <div className="text-[15px] font-medium text-ink-secondary">
              KrayZerld &amp; Geminyan
            </div>

            <p className="font-mono-num text-label tracking-[0.04em] text-ink-muted">
              License Apache 2.0 · Minimalist Desktop Music Player
            </p>
          </div>
        </div>

        {/* Metadata & Contact Action Strip */}
        <div className="grid grid-cols-1 md:grid-cols-2 divide-y md:divide-y-0 md:divide-x divide-hairline">
          <button
            type="button"
            onClick={() => void copyValue("homepage", HOMEPAGE_URL)}
            aria-label="点击复制主页地址"
            data-tooltip={copiedField === "homepage" ? "已复制到剪贴板" : "点击复制主页地址"}
            className="group p-5 sm:px-7 flex items-center justify-between gap-4 text-left hover:bg-white/[0.025] transition-colors"
          >
            <div className="min-w-0 space-y-1">
              <div className="font-mono-num text-micro tracking-[0.12em] uppercase text-ink-muted">
                HOMEPAGE
              </div>
              <div className="font-mono-num text-body-md text-ink-primary truncate">
                {HOMEPAGE_URL}
              </div>
            </div>

            <span
              className={`w-9 h-9 shrink-0 rounded-control border flex items-center justify-center transition-colors ${
                copiedField === "homepage"
                  ? "border-ink-primary bg-ink-primary text-ink-inverse"
                  : "border-hairline text-ink-secondary group-hover:border-strong group-hover:text-ink-primary"
              }`}
            >
              {copiedField === "homepage" ? (
                <Check className="w-4 h-4 stroke-[2.2]" />
              ) : (
                <Globe className="w-4 h-4 stroke-[1.75]" />
              )}
            </span>
          </button>

          <button
            type="button"
            onClick={() => void copyValue("email", CONTACT_EMAIL)}
            aria-label="点击复制邮箱地址"
            data-tooltip={copiedField === "email" ? "已复制到剪贴板" : "点击复制邮箱地址"}
            className="group p-5 sm:px-7 flex items-center justify-between gap-4 text-left hover:bg-white/[0.025] transition-colors"
          >
            <div className="min-w-0 space-y-1">
              <div className="font-mono-num text-micro tracking-[0.12em] uppercase text-ink-muted">
                EMAIL
              </div>
              <div className="font-mono-num text-body-md text-ink-primary truncate">
                {CONTACT_EMAIL}
              </div>
            </div>

            <span
              className={`w-9 h-9 shrink-0 rounded-control border flex items-center justify-center transition-colors ${
                copiedField === "email"
                  ? "border-ink-primary bg-ink-primary text-ink-inverse"
                  : "border-hairline text-ink-secondary group-hover:border-strong group-hover:text-ink-primary"
              }`}
            >
              {copiedField === "email" ? (
                <Check className="w-4 h-4 stroke-[2.2]" />
              ) : (
                <Mail className="w-4 h-4 stroke-[1.75]" />
              )}
            </span>
          </button>
        </div>
      </section>
    </div>
  );
}
