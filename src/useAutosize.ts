import { useEffect, useRef } from "react";
import { getCurrentWindow, LogicalSize } from "@tauri-apps/api/window";

/**
 * Resize the (frameless) popup window to snugly fit its content. The width is
 * fixed; the height tracks the measured content height, clamped to a sane range.
 */
export function useAutosize(width = 460, minH = 96, maxH = 620) {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;

    let win: ReturnType<typeof getCurrentWindow> | null = null;
    try {
      win = getCurrentWindow();
    } catch {
      return; // not in Tauri
    }

    let raf = 0;
    const apply = () => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => {
        const h = Math.min(maxH, Math.max(minH, Math.ceil(el.scrollHeight)));
        void win!.setSize(new LogicalSize(width, h)).catch(() => {});
      });
    };

    const ro = new ResizeObserver(apply);
    ro.observe(el);
    apply();

    return () => {
      ro.disconnect();
      cancelAnimationFrame(raf);
    };
  }, [width, minH, maxH]);

  return ref;
}
