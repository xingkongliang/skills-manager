// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DiffHunk, DiffRow, DiffSegment, DocumentDiff } from "../lib/tauri";
import { diffDocuments } from "../lib/tauri";
import { DocumentDiffViewer } from "./DocumentDiffViewer";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) => (opts ? `${key}${JSON.stringify(opts)}` : key),
  }),
}));
// The diff is computed by the `diff_documents` command; the viewer only renders it.
vi.mock("../lib/tauri", () => ({ diffDocuments: vi.fn() }));
const mockDiff = vi.mocked(diffDocuments);

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  mockDiff.mockReset();
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.useRealTimers();
});

// ── Models as the command returns them ──

const plain = (text: string): DiffSegment => ({ text, changed: false });
const marked = (text: string): DiffSegment => ({ text, changed: true });

const context = (l: number, r: number, text: string): DiffRow => ({
  kind: "context",
  left_number: l,
  right_number: r,
  left_content: text,
  right_content: text,
  left_segments: null,
  right_segments: null,
});
const removed = (l: number, text: string): DiffRow => ({
  kind: "removed",
  left_number: l,
  right_number: null,
  left_content: text,
  right_content: "",
  left_segments: null,
  right_segments: null,
});
const added = (r: number, text: string): DiffRow => ({
  kind: "added",
  left_number: null,
  right_number: r,
  left_content: "",
  right_content: text,
  left_segments: null,
  right_segments: null,
});
const modified = (
  l: number,
  r: number,
  left: string,
  right: string,
  segments: { left: DiffSegment[]; right: DiffSegment[] } | null = null
): DiffRow => ({
  kind: "modified",
  left_number: l,
  right_number: r,
  left_content: left,
  right_content: right,
  left_segments: segments?.left ?? null,
  right_segments: segments?.right ?? null,
});
const hunk = (rows: DiffRow[], header: [number, number, number, number] = [1, 1, 1, 1]): DiffHunk => ({
  left_start: header[0],
  left_count: header[1],
  right_start: header[2],
  right_count: header[3],
  rows,
});
const diffOf = (...hunks: DiffHunk[]): DocumentDiff => ({ too_large: false, alignment_cut_short: false, hunks });
const TOO_LARGE: DocumentDiff = { too_large: true, alignment_cut_short: false, hunks: [] };

/** Renders once the command has answered with `diff`. */
async function renderDiff(diff: DocumentDiff, original = "a", updated = "b", className?: string) {
  mockDiff.mockResolvedValue(diff);
  await act(async () => root.render(<DocumentDiffViewer original={original} updated={updated} className={className} />));
}

/** Each table row as [left number, left marker + text, right number, right marker + text]. */
const rows = () =>
  Array.from(container.querySelectorAll("tr")).map((tr) =>
    Array.from(tr.querySelectorAll("td")).map((td) => td.textContent ?? "")
  );

const background = (el: Element, variant: "" | "dark:") =>
  el.className.split(/\s+/).find((c) => c.startsWith(`${variant}bg-`));

const QUICK_SLOW = modified(1, 1, "the quick brown fox", "the slow brown fox", {
  left: [plain("the "), marked("quick"), plain(" brown fox")],
  right: [plain("the "), marked("slow"), plain(" brown fox")],
});

describe("DocumentDiffViewer side by side", () => {
  it("asks the command for the diff of the two texts", async () => {
    await renderDiff(diffOf(), "old text", "new text");
    expect(mockDiff).toHaveBeenCalledWith("old text", "new text");
  });

  it("shows a replaced line on the same row as its replacement, with both markers", async () => {
    await renderDiff(diffOf(hunk([context(1, 1, "same"), modified(2, 2, "old line", "new line"), context(3, 3, "end")])));
    expect(rows()).toEqual([
      ["1", " same", "1", " same"],
      ["2", "-old line", "2", "+new line"],
      ["3", " end", "3", " end"],
    ]);
  });

  it("shows each hunk's header with its starts and counts", async () => {
    await renderDiff(
      diffOf(
        hunk([context(1, 1, "same"), modified(2, 2, "old one", "new one"), removed(3, "old two")], [1, 4, 1, 3]),
        hunk([added(14, "tail")], [20, 0, 14, 1])
      )
    );
    expect(container.textContent).toContain("@@ -1,4");
    expect(container.textContent).toContain("@@ +1,3");
    expect(container.textContent).toContain("@@ -20,0");
    expect(container.textContent).toContain("@@ +14,1");
    expect(container.querySelectorAll("table")).toHaveLength(2);
    expect(rows()[2]).toEqual(["3", "-old two", "", "  "]);
  });

  it("gives only the changed word the strong tint, in both themes", async () => {
    await renderDiff(diffOf(hunk([QUICK_SLOW])));
    const del = Array.from(container.querySelectorAll("del"));
    const ins = Array.from(container.querySelectorAll("ins"));
    expect(del.map((el) => el.textContent)).toEqual(["quick"]);
    expect(ins.map((el) => el.textContent)).toEqual(["slow"]);
    const cells = container.querySelectorAll("tr td");
    // A strong tint in each theme, distinct from the line's own tint.
    for (const [word, line] of [[del[0], cells[1]], [ins[0], cells[3]]]) {
      expect(background(word, "")).toBeDefined();
      expect(background(word, "dark:")).toBeDefined();
      expect(background(word, "")).not.toBe(background(line, ""));
      expect(background(word, "dark:")).not.toBe(background(line, "dark:"));
    }
  });

  it("shows a pair without word highlights as tinted lines only", async () => {
    await renderDiff(diffOf(hunk([modified(1, 1, "old one", "new one")])));
    expect(rows()).toEqual([["1", "-old one", "1", "+new one"]]);
    expect(container.querySelectorAll("del, ins")).toHaveLength(0);
  });

  it("tints a replaced line like a removed and an added line", async () => {
    await renderDiff(diffOf(hunk([modified(1, 1, "old one", "new one"), removed(2, "old two"), added(2, "new two")])));
    const [paired, removedOnly, addedOnly] = Array.from(container.querySelectorAll("tr")).map((tr) =>
      tr.querySelectorAll("td")
    );
    expect(paired[0].className).toBe(removedOnly[0].className);
    expect(paired[1].className).toBe(removedOnly[1].className);
    expect(paired[2].className).toBe(addedOnly[2].className);
    expect(paired[3].className).toBe(addedOnly[3].className);
  });

  it("keeps the line text whole for copying, inside the wrapping span", async () => {
    const long = `start ${"word ".repeat(60)}end`;
    const rest = long.slice("start".length);
    await renderDiff(
      diffOf(
        hunk([
          modified(1, 1, long, `begin${rest}`, {
            left: [marked("start"), plain(rest)],
            right: [marked("begin"), plain(rest)],
          }),
        ])
      )
    );
    const wrappers = container.querySelectorAll("td span.whitespace-pre-wrap.break-words");
    expect(wrappers).toHaveLength(2);
    expect(wrappers[0].textContent).toBe(long);
    expect(wrappers[1].textContent).toBe(`begin${rest}`);
  });

  it("shows an empty line as a blank cell", async () => {
    await renderDiff(diffOf(hunk([removed(2, "text"), added(2, "")])));
    expect(rows()).toEqual([
      ["2", "-text", "", "  "],
      ["", "  ", "2", "+ "],
    ]);
  });

  it("shows a blank line that gained whitespace as a blank cell beside the highlighted spaces", async () => {
    await renderDiff(diffOf(hunk([modified(2, 2, "", "  ", { left: [], right: [marked("  ")] })])));
    expect(rows()[0]).toEqual(["2", "- ", "2", "+  "]);
    expect(Array.from(container.querySelectorAll("ins")).map((el) => el.textContent)).toEqual(["  "]);
  });

  it("shows a dropped carriage return as a highlighted ␍", async () => {
    await renderDiff(diffOf(hunk([modified(1, 1, "a\r", "a", { left: [plain("a"), marked("\r")], right: [plain("a")] })])));
    expect(rows()[0]).toEqual(["1", "-a␍", "1", "+a"]);
    expect(Array.from(container.querySelectorAll("del")).map((el) => el.textContent)).toEqual(["␍"]);
  });

  it("strikes through removed words and underlines added ones only in forced-colors mode", async () => {
    await renderDiff(diffOf(hunk([QUICK_SLOW])));
    const del = container.querySelector("del")!.className.split(/\s+/);
    const ins = container.querySelector("ins")!.className.split(/\s+/);
    expect(del).toEqual(expect.arrayContaining(["no-underline", "forced-colors:line-through"]));
    expect(ins).toEqual(expect.arrayContaining(["no-underline", "forced-colors:underline"]));
  });
});

/** `n` lines of text, as the size check counts them. */
const lines = (n: number) => Array(n).fill("x").join("\n");

const busy = () => container.firstElementChild?.getAttribute("aria-busy") ?? null;

describe("DocumentDiffViewer states", () => {
  it("puts the caller's classes on the element that has the spacing or border they override", async () => {
    const two = diffOf(hunk([removed(1, "old")]), hunk([added(9, "new")]));
    await renderDiff(two, "a", "b1", "!space-y-0");
    expect(container.querySelector(".space-y-4")?.classList).toContain("!space-y-0");
    await renderDiff(diffOf(), "a", "b2", "!border-0");
    expect(container.querySelector(".rounded-xl")?.classList).toContain("!border-0");
    await renderDiff(TOO_LARGE, "a", "b3", "!px-0");
    expect(container.querySelector(".px-4")?.classList).toContain("!px-0");
    mockDiff.mockRejectedValue({ kind: "internal", message: "task panicked" });
    await act(async () => root.render(<DocumentDiffViewer original="a" updated="b4" className="!px-0" />));
    expect(container.querySelector('[role="alert"]')?.classList).toContain("!px-0");
  });

  it("says some lines may not sit beside their replacements when a run was too large to align", async () => {
    await renderDiff({ ...diffOf(hunk([removed(1, "old one"), added(1, "new one")])), alignment_cut_short: true });
    const note = container.querySelector('[role="note"]');
    expect(note?.textContent).toBe("common.diffAlignmentCutShort");
    // Above the hunks, which still render.
    expect(note?.nextElementSibling?.querySelector("table")).not.toBeNull();
  });

  it("shows no such note when every run was aligned", async () => {
    await renderDiff(diffOf(hunk([QUICK_SLOW])));
    expect(container.querySelector('[role="note"]')).toBeNull();
    expect(container.textContent).not.toContain("common.diffAlignmentCutShort");
  });

  it("shows the too-large summary without asking the command, past 4,000 lines", async () => {
    // 4,000 + 1 lines: past the budget the command also checks.
    await renderDiff(diffOf(hunk([QUICK_SLOW])), lines(4_000), lines(1));
    expect(container.textContent).toBe("common.diffTooLarge");
    expect(mockDiff).not.toHaveBeenCalled();
    // 3,999 + 1 lines: within it.
    await renderDiff(diffOf(hunk([QUICK_SLOW])), lines(3_999), lines(1));
    expect(mockDiff).toHaveBeenCalledWith(lines(3_999), lines(1));
    expect(container.querySelectorAll("table")).toHaveLength(1);
  });

  it("shows the too-large summary when the command says the pair is too large", async () => {
    await renderDiff(TOO_LARGE);
    expect(container.textContent).toBe("common.diffTooLarge");
    expect(container.querySelector("table")).toBeNull();
  });

  it("says there are no content changes when the command finds no hunks", async () => {
    await renderDiff(diffOf());
    expect(container.textContent).toBe("common.noContentChanges");
  });

  it("shows the command's error when it fails, not another state", async () => {
    mockDiff.mockRejectedValue({ kind: "internal", message: "task panicked" });
    await act(async () => root.render(<DocumentDiffViewer original="a" updated="b" />));
    expect(container.textContent).toBe('common.diffFailed{"error":"task panicked"}');
    expect(container.querySelector('[role="alert"]')).not.toBeNull();
    expect(container.querySelector("table")).toBeNull();
  });

  it("shows a generic error when the failure carries no message", async () => {
    mockDiff.mockRejectedValue(undefined);
    await act(async () => root.render(<DocumentDiffViewer original="a" updated="b" />));
    expect(container.textContent).toBe('common.diffFailed{"error":"common.error"}');
  });

  it("shows nothing while a fast diff computes, and says it is comparing once it is slow", async () => {
    vi.useFakeTimers();
    let answer: (diff: DocumentDiff) => void = () => {};
    mockDiff.mockReturnValue(new Promise((resolve) => (answer = resolve)));
    act(() => root.render(<DocumentDiffViewer original="a" updated="b" />));
    expect(container.textContent).toBe("");
    act(() => vi.advanceTimersByTime(199));
    expect(container.textContent).toBe("");
    act(() => vi.advanceTimersByTime(1));
    expect(container.textContent).toBe("common.diffComputing");
    await act(async () => answer(diffOf(hunk([QUICK_SLOW]))));
    expect(container.querySelectorAll("table")).toHaveLength(1);
    expect(container.textContent).not.toContain("common.diffComputing");
  });

  it("never shows a result for texts it no longer displays", async () => {
    const answers: ((diff: DocumentDiff) => void)[] = [];
    mockDiff.mockImplementation(() => new Promise((resolve) => answers.push(resolve)));
    act(() => root.render(<DocumentDiffViewer original="first" updated="one" />));
    // Only the original changes.
    act(() => root.render(<DocumentDiffViewer original="second" updated="one" />));
    // The first answer arrives late: it belongs to texts no longer shown.
    await act(async () => answers[0](TOO_LARGE));
    expect(container.textContent).toBe("");
    expect(busy()).toBe("true");
    await act(async () => answers[1](diffOf(hunk([QUICK_SLOW]))));
    expect(container.querySelectorAll("table")).toHaveLength(1);
    expect(busy()).toBeNull();
    // Only the original changes again: the diff on screen is no longer current.
    act(() => root.render(<DocumentDiffViewer original="third" updated="one" />));
    expect(busy()).toBe("true");
  });

  it("keeps the previous diff on screen, marked busy, until the diff of new texts arrives", async () => {
    let answer: (diff: DocumentDiff) => void = () => {};
    await renderDiff(diffOf(hunk([QUICK_SLOW])), "first", "one");
    expect(busy()).toBeNull();
    mockDiff.mockReturnValue(new Promise((resolve) => (answer = resolve)));
    // Only the updated text changes.
    act(() => root.render(<DocumentDiffViewer original="first" updated="two" />));
    expect(container.querySelectorAll("table")).toHaveLength(1);
    expect(rows()[0]).toEqual(["1", "-the quick brown fox", "1", "+the slow brown fox"]);
    expect(busy()).toBe("true");
    await act(async () => answer(diffOf(hunk([modified(1, 1, "first", "two")]))));
    expect(rows()).toEqual([["1", "-first", "1", "+two"]]);
    expect(busy()).toBeNull();
  });

  it("says it is comparing above the previous diff once the new one is slow", async () => {
    await renderDiff(diffOf(hunk([QUICK_SLOW])), "first", "one");
    vi.useFakeTimers();
    mockDiff.mockReturnValue(new Promise(() => {}));
    act(() => root.render(<DocumentDiffViewer original="second" updated="two" />));
    act(() => vi.advanceTimersByTime(199));
    expect(container.textContent).not.toContain("common.diffComputing");
    act(() => vi.advanceTimersByTime(1));
    expect(container.firstElementChild?.firstElementChild?.textContent).toBe("common.diffComputing");
    expect(container.querySelectorAll("table")).toHaveLength(1);
  });

  it("waits the full delay again before saying it is comparing new texts", async () => {
    vi.useFakeTimers();
    let answer: (diff: DocumentDiff) => void = () => {};
    mockDiff.mockReturnValue(new Promise((resolve) => (answer = resolve)));
    act(() => root.render(<DocumentDiffViewer original="first" updated="one" />));
    act(() => vi.advanceTimersByTime(200));
    expect(container.textContent).toBe("common.diffComputing");
    await act(async () => answer(diffOf(hunk([QUICK_SLOW]))));
    mockDiff.mockReturnValue(new Promise(() => {}));
    act(() => root.render(<DocumentDiffViewer original="second" updated="two" />));
    expect(container.textContent).not.toContain("common.diffComputing");
    act(() => vi.advanceTimersByTime(199));
    expect(container.textContent).not.toContain("common.diffComputing");
    act(() => vi.advanceTimersByTime(1));
    expect(container.textContent).toContain("common.diffComputing");
  });

  it("does not let the timer of texts left behind say it is comparing texts shown later", () => {
    vi.useFakeTimers();
    mockDiff.mockReturnValue(new Promise(() => {}));
    // first, then second at 100 ms, then first again at 150 ms.
    act(() => root.render(<DocumentDiffViewer original="first" updated="one" />));
    act(() => vi.advanceTimersByTime(100));
    act(() => root.render(<DocumentDiffViewer original="second" updated="two" />));
    act(() => vi.advanceTimersByTime(50));
    act(() => root.render(<DocumentDiffViewer original="first" updated="one" />));
    // 200 ms: the first request's timer, had it not been cleared.
    act(() => vi.advanceTimersByTime(50));
    expect(container.textContent).toBe("");
    // 350 ms: 200 ms after the texts came back.
    act(() => vi.advanceTimersByTime(149));
    expect(container.textContent).toBe("");
    act(() => vi.advanceTimersByTime(1));
    expect(container.textContent).toBe("common.diffComputing");
  });

  it("keeps the current result when an older request fails after it", async () => {
    const answers: { resolve: (diff: DocumentDiff) => void; reject: (error: unknown) => void }[] = [];
    mockDiff.mockImplementation(() => new Promise((resolve, reject) => answers.push({ resolve, reject })));
    act(() => root.render(<DocumentDiffViewer original="first" updated="one" />));
    act(() => root.render(<DocumentDiffViewer original="second" updated="two" />));
    await act(async () => answers[1].resolve(diffOf(hunk([QUICK_SLOW]))));
    await act(async () => answers[0].reject({ kind: "internal", message: "late failure" }));
    expect(container.querySelectorAll("table")).toHaveLength(1);
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(busy()).toBeNull();
  });

  it("keeps the current result when an older answer arrives after it", async () => {
    const answers: ((diff: DocumentDiff) => void)[] = [];
    mockDiff.mockImplementation(() => new Promise((resolve) => answers.push(resolve)));
    act(() => root.render(<DocumentDiffViewer original="first" updated="one" />));
    act(() => root.render(<DocumentDiffViewer original="second" updated="two" />));
    await act(async () => answers[1](diffOf(hunk([QUICK_SLOW]))));
    await act(async () => answers[0](TOO_LARGE));
    expect(container.querySelectorAll("table")).toHaveLength(1);
    expect(container.textContent).not.toContain("common.diffTooLarge");
  });
});
