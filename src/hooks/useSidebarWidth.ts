import { useState, useSyncExternalStore } from "react";

function subscribeToResize(onResize: () => void) {
  window.addEventListener("resize", onResize);
  return () => window.removeEventListener("resize", onResize);
}

function readWindowWidth() {
  return window.innerWidth;
}

export function useWindowWidth() {
  return useSyncExternalStore(subscribeToResize, readWindowWidth);
}

export function useSidebarWidth(sidebar: string, defaultWidth: number) {
  const storageKey = `skills-manager.sidebarWidth.${sidebar}`;
  const [width, setWidth] = useState(() => {
    try {
      const value = Number(localStorage.getItem(storageKey));
      if (Number.isFinite(value) && value > 0) return Math.round(value);
    } catch {
      return defaultWidth;
    }
    return defaultWidth;
  });

  const saveWidth = (next: number) => {
    setWidth(next);
    try {
      localStorage.setItem(storageKey, String(next));
    } catch {
      return;
    }
  };

  return [width, setWidth, saveWidth] as const;
}
