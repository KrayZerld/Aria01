import { useLayoutEffect, useRef, useState } from "react";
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
  const imgRef = useRef<HTMLImageElement | null>(null);
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  const [loadedSrc, setLoadedSrc] = useState<string | null>(null);

  const proxied = src ? getCoverProxyUrl(src, size) : "";
  const failed = Boolean(proxied) && failedSrc === proxied;
  const loaded = Boolean(proxied) && loadedSrc === proxied;

  // Reveal already-cached images synchronously before paint to avoid flicker
  useLayoutEffect(() => {
    const el = imgRef.current;
    if (proxied && el && el.complete && el.naturalWidth > 0) {
      setLoadedSrc(proxied);
    }
  }, [proxied]);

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
      ref={imgRef}
      src={proxied}
      alt={alt}
      loading="lazy"
      decoding="async"
      crossOrigin={crossOrigin}
      onLoad={() => setLoadedSrc(proxied)}
      onError={() => setFailedSrc(proxied)}
      className={`object-cover bg-elevated transition-opacity duration-200 ease-out ${
        loaded ? "opacity-100" : "opacity-0"
      } ${className}`}
    />
  );
}
