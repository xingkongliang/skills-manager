// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from "vitest";
import {
  DEFAULT_MARKDOWN_PREFERENCES,
  reloadMarkdownPreferences,
  setMarkdownPreferences,
} from "./useMarkdownPreferences";

const STORAGE_KEY = "skills-manager.markdownEditor";

beforeEach(() => {
  localStorage.clear();
  reloadMarkdownPreferences();
});

describe("useMarkdownPreferences", () => {
  it.each(["preview", "inline", "rich"])("migrates stored %s viewMode to editor", (legacyMode) => {
    localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify({ saveMode: "manual", viewMode: legacyMode, outline: true })
    );
    const prefs = reloadMarkdownPreferences();
    expect(prefs).toEqual({ saveMode: "manual", viewMode: "editor", panelCollapsed: false });
    expect("outline" in prefs).toBe(false);
  });

  it("keeps stored source viewMode and panelCollapsed", () => {
    localStorage.setItem(
      STORAGE_KEY,
      JSON.stringify({ saveMode: "auto", viewMode: "source", panelCollapsed: true })
    );
    expect(reloadMarkdownPreferences()).toEqual({
      saveMode: "auto",
      viewMode: "source",
      panelCollapsed: true,
    });
  });

  it("falls back to defaults on invalid stored JSON", () => {
    localStorage.setItem(STORAGE_KEY, "{not-json");
    expect(reloadMarkdownPreferences()).toEqual(DEFAULT_MARKDOWN_PREFERENCES);
  });

  it("persists panelCollapsed and ignores transient changes/diff viewModes", () => {
    setMarkdownPreferences({ viewMode: "source", panelCollapsed: true });
    setMarkdownPreferences({ viewMode: "changes" });
    setMarkdownPreferences({ viewMode: "diff" });

    const stored = JSON.parse(localStorage.getItem(STORAGE_KEY)!) as Record<string, unknown>;
    expect(stored).toEqual({ saveMode: "auto", viewMode: "source", panelCollapsed: true });
  });
});
