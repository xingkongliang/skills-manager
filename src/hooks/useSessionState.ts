import { useEffect, useState, type Dispatch, type SetStateAction } from "react";

const kept = new Map<string, unknown>();

/** Under which the skill page keeps its search and filters: for the library, or
 *  a preset's page. A notice that sends the user to the library forgets those,
 *  or they could hide the very skills it is about. */
export const filtersOf = (presetId = "") => `filters:${presetId}:`;
export const LIBRARY_FILTERS = filtersOf();

/** `useState` whose value outlives the page, until the app quits. The key is
 *  read once: give a page of its own a component key of its own. */
export function useSessionState<T>(key: string, initial: T): [T, Dispatch<SetStateAction<T>>] {
  const [value, setValue] = useState<T>(() => (kept.has(key) ? (kept.get(key) as T) : initial));
  useEffect(() => {
    kept.set(key, value);
  }, [key, value]);
  return [value, setValue];
}

/** Forget every value whose key starts with `prefix`. */
export function forgetSessionState(prefix: string) {
  for (const key of kept.keys()) if (key.startsWith(prefix)) kept.delete(key);
}
