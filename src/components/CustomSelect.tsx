import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { Check, ChevronDown } from "lucide-react";

export interface SelectOption<T extends string | number> {
  value: T;
  label: string;
}

interface CustomSelectProps<T extends string | number> {
  value: T;
  options: readonly SelectOption<T>[];
  onChange: (value: T) => void;
  ariaLabel: string;
  size?: "md" | "sm";
  mono?: boolean;
  disabled?: boolean;
  className?: string;
}

/**
 * Swiss Editorial Darkroom custom listbox control.
 * Avoids native Windows WebView2 `<select>` light-theme popup contrast bugs
 * while preserving full keyboard navigation and ARIA listbox semantics.
 */
export function CustomSelect<T extends string | number>({
  value,
  options,
  onChange,
  ariaLabel,
  size = "md",
  mono = false,
  disabled = false,
  className = "",
}: CustomSelectProps<T>) {
  const [open, setOpen] = useState(false);
  const [highlightedIndex, setHighlightedIndex] = useState(-1);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const triggerRef = useRef<HTMLButtonElement | null>(null);
  const listboxId = useId();

  const selectedIndex = options.findIndex((opt) => opt.value === value);
  const selectedOption = selectedIndex >= 0 ? options[selectedIndex] : options[0];

  useEffect(() => {
    if (!open) return;

    const handlePointerDown = (e: MouseEvent) => {
      if (
        containerRef.current &&
        !containerRef.current.contains(e.target as Node)
      ) {
        setOpen(false);
      }
    };
    const handleBlur = () => setOpen(false);

    document.addEventListener("mousedown", handlePointerDown);
    window.addEventListener("blur", handleBlur);
    return () => {
      document.removeEventListener("mousedown", handlePointerDown);
      window.removeEventListener("blur", handleBlur);
    };
  }, [open]);

  const openMenu = () => {
    if (disabled || options.length === 0) return;
    setHighlightedIndex(selectedIndex >= 0 ? selectedIndex : 0);
    setOpen(true);
  };

  const commitSelection = (idx: number) => {
    const opt = options[idx];
    if (!opt) return;
    if (opt.value !== value) {
      onChange(opt.value);
    }
    setOpen(false);
    triggerRef.current?.focus();
  };

  const handleKeyDown = (e: KeyboardEvent<HTMLButtonElement>) => {
    if (disabled || options.length === 0) return;

    if (!open) {
      if (
        e.key === "ArrowDown" ||
        e.key === "ArrowUp" ||
        e.key === "Enter" ||
        e.key === " "
      ) {
        e.preventDefault();
        e.stopPropagation();
        openMenu();
      }
      return;
    }

    switch (e.key) {
      case "Escape":
        e.preventDefault();
        e.stopPropagation();
        setOpen(false);
        break;
      case "ArrowDown":
        e.preventDefault();
        e.stopPropagation();
        setHighlightedIndex((prev) =>
          prev < options.length - 1 ? prev + 1 : 0
        );
        break;
      case "ArrowUp":
        e.preventDefault();
        e.stopPropagation();
        setHighlightedIndex((prev) =>
          prev > 0 ? prev - 1 : options.length - 1
        );
        break;
      case "Home":
        e.preventDefault();
        e.stopPropagation();
        setHighlightedIndex(0);
        break;
      case "End":
        e.preventDefault();
        e.stopPropagation();
        setHighlightedIndex(options.length - 1);
        break;
      case "Enter":
      case " ":
        e.preventDefault();
        e.stopPropagation();
        if (highlightedIndex >= 0) {
          commitSelection(highlightedIndex);
        }
        break;
      case "Tab":
        setOpen(false);
        break;
    }
  };

  const triggerSizing =
    size === "sm"
      ? "h-7 px-2.5 text-label min-w-[96px]"
      : "h-8 px-3 text-body-sm min-w-[168px]";

  return (
    <div ref={containerRef} className={`relative shrink-0 select-none ${className}`}>
      <button
        ref={triggerRef}
        type="button"
        disabled={disabled}
        aria-label={ariaLabel}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listboxId : undefined}
        onClick={() => (open ? setOpen(false) : openMenu())}
        onKeyDown={handleKeyDown}
        className={`${triggerSizing} ${mono ? "font-mono-num" : ""} rounded-control bg-elevated border ${
          open ? "border-strong" : "border-hairline hover:border-strong"
        } text-ink-primary flex items-center justify-between gap-2.5 focus:outline-none focus:border-strong disabled:opacity-40 transition-colors`}
      >
        <span className="truncate">{selectedOption?.label ?? ""}</span>
        <ChevronDown
          className={`w-3.5 h-3.5 text-ink-muted shrink-0 transition-transform duration-150 ${
            open ? "rotate-180 text-ink-primary" : ""
          }`}
        />
      </button>

      {open && (
        <div
          id={listboxId}
          role="listbox"
          aria-label={ariaLabel}
          className="absolute right-0 mt-1 min-w-full w-max max-w-[260px] z-40 py-1 rounded-modal bg-elevated border border-strong shadow-[0_10px_24px_-10px_rgba(0,0,0,0.52)]"
        >
          {options.map((opt, idx) => {
            const isSelected = opt.value === value;
            const isHighlighted = idx === highlightedIndex;
            return (
              <button
                key={String(opt.value)}
                type="button"
                role="option"
                aria-selected={isSelected}
                onMouseEnter={() => setHighlightedIndex(idx)}
                onMouseDown={(e) => {
                  // Prevent trigger blur before click commits selection
                  e.preventDefault();
                }}
                onClick={() => commitSelection(idx)}
                className={`w-full px-3 py-1.5 text-left flex items-center justify-between gap-3 transition-colors ${
                  size === "sm" ? "text-label" : "text-body-sm"
                } ${mono ? "font-mono-num" : ""} ${
                  isHighlighted
                    ? "bg-white/[0.08] text-ink-primary"
                    : isSelected
                      ? "text-ink-primary"
                      : "text-ink-secondary"
                }`}
              >
                <span className="truncate">{opt.label}</span>
                <Check
                  className={`w-3.5 h-3.5 shrink-0 ${
                    isSelected ? "text-signal opacity-100" : "opacity-0"
                  }`}
                />
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
