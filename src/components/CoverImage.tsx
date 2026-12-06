import { useState } from "react";
import { Disc3 } from "lucide-react";
import { getCoverProxyUrl } from "@/services/tauriApi";

interface CoverImageProps {
  src?: string | null;
  alt: string;
  size?: number;
  className?: string;
  crossOrigin?: "anonymous" | "use-credentials";
}

export function CoverImage({
  src,
  alt,
  size = 400,
  className = "",
  crossOrigin,
}: CoverImageProps) {
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  const proxied = src ? getCoverProxyUrl(src, size) : "";
  const failed = Boolean(proxied) && failedSrc === proxied;

  if (!proxied || failed) {
    return (
      <div
        className={`flex items-center justify-center bg-elevated text-ink-muted ${className}`}
      >
        <Disc3 className="w-2/5 h-2/5 stroke-[1.4]" />
      </div>
    );
  }

  return (
    <img
      src={proxied}
      alt={alt}
      loading="lazy"
      crossOrigin={crossOrigin}
      onError={() => setFailedSrc(proxied)}
      className={`object-cover bg-elevated ${className}`}
    />
  );
}
