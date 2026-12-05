import { useCallback, useEffect, useRef } from "react";

/** The current history entry, as React Router records it, plus the URL. */
function historyEntry(): string {
  const state = window.history.state as { key?: string; idx?: number } | null;
  return `${state?.idx ?? ""}:${state?.key ?? ""}:${window.location.pathname}${window.location.search}`;
}

/**
 * Returns `run(then)`: awaits `save`, then calls `then` only if the save
 * succeeded and the user has not moved since. Any push, replace, Back or
 * Forward while the save runs, or unmounting, cancels `then`; so does a Back
 * and Forward that lands on the same entry again. A call made while another
 * is running is ignored, so held keys cannot queue up navigations.
 */
export function useSaveThenNavigate(save: () => Promise<boolean>) {
  const generationRef = useRef(0);
  const busyRef = useRef(false);

  useEffect(() => {
    const cancel = () => {
      generationRef.current += 1;
    };
    window.addEventListener("popstate", cancel);
    return () => {
      window.removeEventListener("popstate", cancel);
      cancel();
    };
  }, []);

  return useCallback(
    async (then: () => void) => {
      if (busyRef.current) return;
      busyRef.current = true;
      const generation = generationRef.current;
      const entry = historyEntry();
      try {
        const saved = await save();
        if (saved && generationRef.current === generation && historyEntry() === entry) then();
      } finally {
        busyRef.current = false;
      }
    },
    [save]
  );
}
