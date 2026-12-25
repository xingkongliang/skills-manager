// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as api from "../lib/tauri";
import type { SkillLatestChange, SkillSourceDiffEntry } from "../lib/tauri";
import { SkillLatestChangePanel } from "./SkillLatestChangePanel";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) => (opts ? `${key}${JSON.stringify(opts)}` : key),
    i18n: { language: "en" },
  }),
}));
vi.mock("../lib/tauri", () => ({ getSkillLatestChange: vi.fn() }));
vi.mock("./DocumentDiffViewer", () => ({
  DocumentDiffViewer: ({ original, updated }: { original: string; updated: string }) => `${original} → ${updated}`,
}));

const entry: SkillSourceDiffEntry = {
  relative_path: "SKILL.md",
  status: "modified",
  content_kind: "text",
  original_text: "old text",
  updated_text: "new text",
  executable_before: false,
  executable_after: false,
};

const change: SkillLatestChange = {
  changed_at: Date.UTC(2026, 11, 24, 10),
  old_revision: "1111111aaaa",
  new_revision: "2222222bbbb",
  changed_since: false,
  entries: [entry],
  truncated: false,
  record_error: null,
};

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});

async function show(result: Promise<SkillLatestChange | null>): Promise<string> {
  vi.mocked(api.getSkillLatestChange).mockReturnValue(result);
  await act(async () => root.render(<SkillLatestChangePanel skillId="demo" />));
  return container.textContent ?? "";
}

describe("SkillLatestChangePanel", () => {
  it("shows what the update changed, when, and between which revisions", async () => {
    const text = await show(Promise.resolve(change));
    expect(text).toContain("SKILL.md");
    expect(text).toContain("old text → new text");
    expect(text).toContain("12/24/2026");
    expect(text).toContain("1111111 → 2222222");
    expect(text).not.toContain("changedSince");
    expect(text).not.toContain("libraryUnreadable");
  });

  // A reason of its own for each way of having no diff.
  it.each([
    ["no update was recorded", () => Promise.resolve(null), "mySkills.latestChange.none"],
    [
      "recording failed",
      () => Promise.resolve({ ...change, entries: [], record_error: "disk is full" }),
      'mySkills.latestChange.notRecorded{"date":"12/24/2026',
    ],
    [
      "reading failed",
      () => Promise.reject({ kind: "database", message: "malformed" }),
      'mySkills.latestChange.loadFailed{"error":"malformed"}',
    ],
    ["it is still loading", () => new Promise<null>(() => {}), "common.loading"],
  ])("says so when %s", async (_case, result, message) => {
    const text = await show(result());
    expect(text.startsWith(message), text).toBe(true);
    expect(text).not.toContain("noChanges");
  });

  it("names why recording failed", async () => {
    const text = await show(Promise.resolve({ ...change, entries: [], record_error: "disk is full" }));
    expect(text).toContain("disk is full");
  });

  it.each(["binary", "too_large", "unreadable", "omitted"] as const)(
    "gives a file without a diff its own reason: %s",
    async (kind) => {
      const file = { ...entry, content_kind: kind, original_text: null, updated_text: null };
      const text = await show(Promise.resolve({ ...change, entries: [file] }));
      expect(text).toContain(`mySkills.sourceDiff.summary.${kind}`);
    }
  );

  it("says when the library copy changed again since", async () => {
    const text = await show(Promise.resolve({ ...change, changed_since: true }));
    expect(text).toContain("mySkills.latestChange.changedSince");
  });

  it("still shows the change when the library copy cannot be read, and says so", async () => {
    const text = await show(Promise.resolve({ ...change, changed_since: null }));
    expect(text).toContain("mySkills.latestChange.libraryUnreadable");
    expect(text).not.toContain("changedSince");
    expect(text).toContain("old text → new text");
  });

  it("says when the update changed more files than were recorded", async () => {
    const text = await show(Promise.resolve({ ...change, truncated: true }));
    expect(text).toContain('mySkills.latestChange.truncated{"count":1}');
    expect(text).not.toContain("mySkills.sourceDiff.truncated");
  });
});
