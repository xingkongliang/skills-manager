import { useCallback, useSyncExternalStore } from "react";

export type MarkdownSaveMode = "auto" | "manual";
export type MarkdownViewMode = "editor" | "source" | "changes" | "diff";
export type StoredMarkdownViewMode = "editor" | "source";

export interface MarkdownPreferences {
  saveMode: MarkdownSaveMode;
  viewMode: StoredMarkdownViewMode;
  panelCollapsed: boolean;
}

const STORAGE_KEY = "skills-manager.markdownEditor";
export const DEFAULT_MARKDOWN_PREFERENCES: MarkdownPreferences = {
  saveMode: "auto",
  viewMode: "editor",
  panelCollapsed: false,
};

function normalizeViewMode(value: unknown): StoredMarkdownViewMode {
  if (value === "source") return "source";
  if (value === "editor" || value === "preview" || value === "inline" || value === "rich") {
    return "editor";
  }
  return "editor";
}

function read(): MarkdownPreferences {
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    if (stored) {
      const parsed = JSON.parse(stored) as Record<string, unknown>;
      return {
        saveMode: parsed.saveMode === "manual" ? "manual" : "auto",
        viewMode: normalizeViewMode(parsed.viewMode),
        panelCollapsed: parsed.panelCollapsed === true,
      };
    }
  } catch {
    // Use the defaults if local storage cannot be read.
  }
  return DEFAULT_MARKDOWN_PREFERENCES;
}

let current: MarkdownPreferences | null = null;
const listeners = new Set<() => void>();

function snapshot(): MarkdownPreferences {
  if (!current) current = read();
  return current;
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

export function reloadMarkdownPreferences(): MarkdownPreferences {
  current = read();
  listeners.forEach((listener) => listener());
  return current;
}

export function setMarkdownPreferences(
  patch: Partial<Omit<MarkdownPreferences, "viewMode"> & { viewMode: MarkdownViewMode }>
) {
  const { viewMode, ...rest } = patch;
  current = {
    ...snapshot(),
    ...rest,
    ...(viewMode === "editor" || viewMode === "source" ? { viewMode } : {}),
  };
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(current));
  } catch {
    // Keep the preference for this session if local storage cannot be written.
  }
  listeners.forEach((listener) => listener());
}

/** Shares editor preferences across documents and Settings. */
export function useMarkdownPreferences() {
  const preferences = useSyncExternalStore(subscribe, snapshot, snapshot);
  const update = useCallback(
    (patch: Partial<Omit<MarkdownPreferences, "viewMode"> & { viewMode: MarkdownViewMode }>) =>
      setMarkdownPreferences(patch),
    []
  );
  return [preferences, update] as const;
}
