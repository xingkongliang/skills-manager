import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";

export interface RowFold {
  /** Height of the first row; 0 until measured. */
  height: number;
  /** Index of the first tag below the first row, or null when they all fit. */
  firstFoldedIndex: number | null;
}

const NOTHING_FOLDED: RowFold = { height: 0, firstFoldedIndex: null };

/**
 * Where a wrapping list of `[data-foldable]` elements has to fold to be one row,
 * measured from the rendered DOM.
 *
 * The fold point is geometric, not a count: the same tags are two rows in the
 * narrow drawer and one row on the full-width page, and the text-size setting
 * moves it again. Per-child geometry (rather than a single overflow test) is
 * what lets the caller keep the visible part interactive and fold only the tail.
 *
 * Two guards keep the measurement from feeding itself. The result is only
 * written when it actually changed, and a measurement only runs when the
 * content or the container's width changed: folding changes the container's
 * height, which fires the ResizeObserver. A control the caller shows beside the
 * list only while it is folded is safe: it makes the list narrower, so what did
 * not fit without it does not fit with it either.
 */
export function useRowOverflow(contentKey: string) {
  const ref = useRef<HTMLDivElement | null>(null);
  const [fold, setFold] = useState<RowFold>(NOTHING_FOLDED);
  const lastMeasured = useRef({ contentKey: "", width: -1 });

  const measure = useCallback(
    (force = false) => {
      const node = ref.current;
      const children = node ? [...node.querySelectorAll<HTMLElement>("[data-foldable]")] : [];
      if (!node || children.length === 0) {
        setFold((prev) => (prev === NOTHING_FOLDED ? prev : NOTHING_FOLDED));
        return;
      }

      const width = node.getBoundingClientRect().width;
      const last = lastMeasured.current;
      if (!force && last.contentKey === contentKey && Math.abs(last.width - width) < 0.5) {
        return;
      }
      lastMeasured.current = { contentKey, width };

      // They flow in order, so the first one that starts below the first row
      // bounds everything that follows.
      const firstRow = children[0].getBoundingClientRect();
      // Not laid out: every box is empty and would count as "below".
      const found = firstRow.height === 0
        ? -1
        : children.findIndex((child) => child.getBoundingClientRect().top >= firstRow.bottom);
      const firstFoldedIndex = found === -1 ? null : found;
      const height = children[0].offsetHeight;

      setFold((prev) =>
        prev.height === height && prev.firstFoldedIndex === firstFoldedIndex
          ? prev
          : { height, firstFoldedIndex }
      );
    },
    [contentKey]
  );

  // Before the first paint: a fold applied one frame later is a visible jump
  // from five rows to one. The measurement above is guarded, so it cannot
  // cascade — the rule cannot see that far.
  useLayoutEffect(() => {
    // eslint-disable-next-line react-hooks/set-state-in-effect
    measure(true);
  }, [measure]);

  useEffect(() => {
    const node = ref.current;
    if (!node) return;

    if (typeof ResizeObserver === "undefined") {
      const frame = requestAnimationFrame(() => measure());
      return () => cancelAnimationFrame(frame);
    }

    const observer = new ResizeObserver(() => measure());
    observer.observe(node);
    return () => observer.disconnect();
  }, [measure]);

  return { ref, ...fold };
}
