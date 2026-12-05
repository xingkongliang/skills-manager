import { useEffect } from "react";
import { getMarkdownPreferences } from "../../hooks/useMarkdownPreferences";
import { isMarkdownPath } from "./markdownSource";

export const loadSourceEditor = () => import("./SourceEditor");
export const loadRichMarkdownEditor = () => import("./RichMarkdownEditor");

export function preloadMarkdownEditor(filename?: string) {
  const { viewMode } = getMarkdownPreferences();
  const load = viewMode === "source" || !isMarkdownPath(filename) ? loadSourceEditor : loadRichMarkdownEditor;
  void load().catch(() => undefined);
}

export function usePreloadMarkdownEditor() {
  useEffect(() => {
    if (typeof window.requestIdleCallback === "function") {
      const callback = window.requestIdleCallback(() => preloadMarkdownEditor());
      return () => window.cancelIdleCallback(callback);
    }
    const timeout = window.setTimeout(() => preloadMarkdownEditor(), 200);
    return () => window.clearTimeout(timeout);
  }, []);
}
