import { useEffect, useState } from "react";

/**
 * Mounts an overlay immediately when `open` turns true, flips `visible` on the next
 * animation frame for CSS transitions, and unmounts after `exitMs` once closed.
 */
export function useAnimatedPresence(open: boolean, exitMs = 220) {
  const [shouldRender, setShouldRender] = useState(open);
  const [visible, setVisible] = useState(open);

  useEffect(() => {
    if (open) {
      setShouldRender(true);
      let raf2: number | null = null;
      const raf1 = window.requestAnimationFrame(() => {
        raf2 = window.requestAnimationFrame(() => {
          setVisible(true);
        });
      });
      return () => {
        window.cancelAnimationFrame(raf1);
        if (raf2 !== null) window.cancelAnimationFrame(raf2);
      };
    }

    setVisible(false);
    const timer = window.setTimeout(() => {
      setShouldRender(false);
    }, exitMs);
    return () => window.clearTimeout(timer);
  }, [open, exitMs]);

  return { shouldRender, visible };
}
