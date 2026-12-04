import { useCallback, useEffect, useLayoutEffect, useRef } from "react";

/** Runs one refresh after calls stop for `delayMs`. */
export function useDebouncedRefresh(refresh: (() => unknown) | undefined, delayMs = 1500) {
  const timer = useRef<number | null>(null);
  const latest = useRef(refresh);
  useLayoutEffect(() => {
    latest.current = refresh;
  });

  useEffect(
    () => () => {
      if (timer.current !== null) {
        window.clearTimeout(timer.current);
        latest.current?.();
      }
    },
    []
  );

  return useCallback(() => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      timer.current = null;
      latest.current?.();
    }, delayMs);
  }, [delayMs]);
}
