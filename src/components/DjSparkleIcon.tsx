interface DjSparkleIconProps {
  className?: string;
}

/**
 * Minimalist solid-filled three-star sparkle glyph matching Aria01's Signal Red aesthetic.
 * Tightly cropped viewBox keeps the icon visually crisp and balanced next to CJK typography.
 */
export function DjSparkleIcon({ className = "w-[17px] h-[17px]" }: DjSparkleIconProps) {
  return (
    <svg
      viewBox="2 2 21 19"
      fill="currentColor"
      aria-hidden="true"
      className={className}
    >
      <path d="M14.5 3.5C15.1 9.4 16.6 10.9 22.5 11.5C16.6 12.1 15.1 13.6 14.5 19.5C13.9 13.6 12.4 12.1 6.5 11.5C12.4 10.9 13.9 9.4 14.5 3.5Z" />
      <path d="M6 2.5C6.35 4.85 7.15 5.65 9.5 6C7.15 6.35 6.35 7.15 6 9.5C5.65 7.15 4.85 6.35 2.5 6C4.85 5.65 5.65 4.85 6 2.5Z" />
      <path d="M6.5 15.5C6.75 17.15 7.35 17.75 9 18C7.35 18.25 6.75 18.85 6.5 20.5C6.25 18.85 5.65 18.25 4 18C5.65 17.75 6.25 17.15 6.5 15.5Z" />
    </svg>
  );
}
