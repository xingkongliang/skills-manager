import { clsx, type ClassValue } from "clsx";
import { twMerge } from "tailwind-merge";

export function cn(...inputs: ClassValue[]) {
    return twMerge(clsx(inputs));
}

/** "A, B and C" in the UI language ("A、B和C" in Chinese). */
export function formatList(items: string[], language: string) {
    return new Intl.ListFormat(language, { style: "long", type: "conjunction" }).format(items);
}

/** `selected` without what is no longer `available`; the same set if nothing is. */
export function keepAvailable(selected: Set<string>, available: Iterable<string>) {
    const still = new Set(available);
    const kept = new Set([...selected].filter((key) => still.has(key)));
    return kept.size === selected.size ? selected : kept;
}

/** Shorten the user's home directory to `~` for display. Windows paths also
 *  get their separators unified: agent dirs are joined from `/`-separated
 *  relative paths, which reads as `~\.workbuddy/skills` otherwise (#495). */
export function compactHomePath(path: string) {
    const display = /^[A-Za-z]:\\/.test(path) ? path.replace(/\//g, "\\") : path;
    return display
        .replace(/^\/Users\/[^/]+/, "~")
        .replace(/^\/home\/[^/]+/, "~")
        .replace(/^[A-Za-z]:\\Users\\[^\\]+/, "~");
}
