import { describe, expect, it } from "vitest";
import {
  MAX_DIFF_LINES,
  diffMarkdownBlocks,
  diffMarkdownLines,
  diffWordSegments,
  splitFrontmatter,
  withDefinitions,
  type BlockDiff,
  type LineDiff,
} from "./markdownDiff";

const numbered = (n: number, tag = "line") => Array.from({ length: n }, (_, i) => `${tag} ${i + 1}`);

function lines(original: string, updated: string, context?: number): LineDiff {
  const diff = diffMarkdownLines(original, updated, context == null ? undefined : { context });
  if (diff.kind !== "lines") throw new Error("expected a line diff");
  return diff;
}

function blocks(original: string, updated: string): BlockDiff {
  const diff = diffMarkdownBlocks(original, updated);
  if (diff.kind !== "blocks") throw new Error("expected a block diff");
  return diff;
}

describe("diffMarkdownLines", () => {
  it("reports identical documents", () => {
    const diff = lines("a\nb\n", "a\nb\n");
    expect(diff.identical).toBe(true);
    expect(diff.sections).toEqual([{ type: "gap", start: 0, end: 2 }]);
  });

  it("keeps three context lines around a change and hides the rest as gaps", () => {
    const before = numbered(20);
    const after = [...before];
    after[9] = "changed 10";
    const diff = lines(before.join("\n"), after.join("\n"));

    expect(diff.additions).toBe(1);
    expect(diff.deletions).toBe(1);
    expect(diff.sections.map((s) => [s.type, s.start, s.end])).toEqual([
      ["gap", 0, 6],
      ["hunk", 6, 13],
      ["gap", 13, 20],
    ]);
    const hunk = diff.sections[1];
    expect(hunk).toMatchObject({ oldStart: 7, oldCount: 7, newStart: 7, newCount: 7 });
    expect(diff.rows[9]).toMatchObject({ kind: "modified", oldNumber: 10, newNumber: 10 });
  });

  it("merges hunks whose context overlaps and leaves a gap between distant ones", () => {
    const before = numbered(40);
    const after = [...before];
    after[4] = "x";
    after[8] = "y";
    after[30] = "z";
    const diff = lines(before.join("\n"), after.join("\n"));
    expect(diff.sections.map((s) => [s.type, s.start, s.end])).toEqual([
      ["gap", 0, 1],
      ["hunk", 1, 12],
      ["gap", 12, 27],
      ["hunk", 27, 34],
      ["gap", 34, 40],
    ]);
  });

  it("numbers added and removed lines on their own side", () => {
    const diff = lines("a\nb\nc\n", "a\nc\nd\n");
    expect(diff.rows.map((r) => [r.kind, r.oldNumber, r.newNumber])).toEqual([
      ["context", 1, 1],
      ["removed", 2, null],
      ["context", 3, 2],
      ["added", null, 3],
    ]);
  });

  it("pairs removed and added runs 1:1 and leaves the rest unpaired", () => {
    const diff = lines("keep\nold one\nold two\nold three\n", "keep\nnew one\nnew two\n");
    expect(diff.rows.map((r) => r.kind)).toEqual(["context", "modified", "modified", "removed"]);
    expect(diff.rows[1]).toMatchObject({ oldText: "old one", newText: "new one", oldNumber: 2, newNumber: 2 });
    expect(diff.rows[3]).toMatchObject({ oldText: "old three", oldNumber: 4, newNumber: null });
  });

  it("highlights changed words in a modified pair", () => {
    const diff = lines("The quick brown fox\n", "The slow brown fox\n");
    const row = diff.rows[0];
    expect(row.kind).toBe("modified");
    expect(row.oldSegments).toEqual([
      { text: "The ", kind: "equal" },
      { text: "quick", kind: "removed" },
      { text: " brown fox", kind: "equal" },
    ]);
    expect(row.newSegments).toEqual([
      { text: "The ", kind: "equal" },
      { text: "slow", kind: "added" },
      { text: " brown fox", kind: "equal" },
    ]);
  });

  it("skips word segments for very long lines and for lines with nothing in common", () => {
    expect(diffWordSegments(`${"a".repeat(2001)} x`, `${"a".repeat(2001)} y`)).toBeNull();
    expect(diffWordSegments("alpha beta", "gamma delta")).toBeNull();
  });

  it("skips word segments for a pair needing too many word edits", () => {
    const words = (tag: string) => Array.from({ length: 150 }, (_, i) => `${tag}${i}`).join(" ");
    expect(diffWordSegments(`same ${words("a")}`, `same ${words("b")}`)).toBeNull();
  });

  it("treats CRLF and LF as the same and ignores a missing final newline", () => {
    expect(lines("a\r\nb\r\n", "a\nb").identical).toBe(true);
    const diff = lines("a\r\nb\r\n", "a\nc\n");
    expect(diff.rows.map((r) => [r.kind, r.oldText, r.newText])).toEqual([
      ["context", "a", "a"],
      ["modified", "b", "c"],
    ]);
  });

  it("handles an empty side", () => {
    const diff = lines("", "one\ntwo\n");
    expect(diff.additions).toBe(2);
    expect(diff.rows.every((r) => r.kind === "added")).toBe(true);
  });

  it("returns tooLarge above the line budget instead of diffing", () => {
    const half = Math.ceil(MAX_DIFF_LINES / 2) + 1;
    expect(diffMarkdownLines(numbered(half, "a").join("\n"), numbered(half, "b").join("\n"))).toEqual({
      kind: "tooLarge",
    });
  });

  it("returns tooLarge when the edit distance is too long to compute", () => {
    expect(diffMarkdownLines(numbered(6000, "a").join("\n"), numbered(6000, "b").join("\n"))).toEqual({
      kind: "tooLarge",
    });
  });
});

describe("splitFrontmatter", () => {
  it("splits a leading YAML block from the body", () => {
    expect(splitFrontmatter("---\nname: x\n---\n\n# Title\n")).toEqual({ frontmatter: "name: x", body: "# Title\n" });
  });

  it("leaves a document without a closed block alone", () => {
    expect(splitFrontmatter("---\nname: x\n# Title")).toEqual({ frontmatter: null, body: "---\nname: x\n# Title" });
    expect(splitFrontmatter("# Title")).toEqual({ frontmatter: null, body: "# Title" });
  });
});

describe("diffMarkdownBlocks", () => {
  it("splits top-level blocks and marks equal, added and removed ones", () => {
    const diff = blocks("# Title\n\nFirst.\n\nGone.\n", "# Title\n\nFirst.\n\n- new item\n- another\n\nTail.\n");
    expect(diff.items.map((i) => i.kind)).toEqual(["equal", "equal", "changed", "added"]);
    expect(diff.items[2]).toEqual({ kind: "changed", before: "Gone.", after: "- new item\n- another" });
    expect(diff.items[3]).toEqual({ kind: "added", after: "Tail." });
    expect(diff.identical).toBe(false);
  });

  it("pairs removed and added runs into changed items, leftovers stay removed", () => {
    const diff = blocks("Keep.\n\nOld A.\n\nOld B.\n\nOld C.\n", "Keep.\n\nNew A.\n");
    expect(diff.items).toEqual([
      { kind: "equal", before: "Keep.", after: "Keep." },
      { kind: "changed", before: "Old A.", after: "New A." },
      { kind: "removed", before: "Old B." },
      { kind: "removed", before: "Old C." },
    ]);
  });

  it("compares CRLF and LF documents as equal", () => {
    expect(blocks("# T\r\n\r\nBody\r\n", "# T\n\nBody\n").identical).toBe(true);
  });

  it("reports a frontmatter change as its own item and keeps it out of the blocks", () => {
    const diff = blocks("---\nname: a\n---\n# Title\n", "---\nname: b\n---\n# Title\n");
    expect(diff.frontmatter).toEqual({ before: "name: a", after: "name: b", changed: true });
    expect(diff.items).toEqual([{ kind: "equal", before: "# Title", after: "# Title" }]);
    expect(diff.identical).toBe(false);
  });

  it("reports unchanged frontmatter as unchanged", () => {
    const diff = blocks("---\nname: a\n---\nBody\n", "---\nname: a\n---\nBody\n");
    expect(diff.frontmatter?.changed).toBe(false);
    expect(diff.identical).toBe(true);
    expect(blocks("Body\n", "Body\n").frontmatter).toBeNull();
  });

  it("collects link reference definitions per side instead of diffing them as blocks", () => {
    const diff = blocks(
      "See [docs][ref].\n\n[ref]: https://old.example\n",
      "See [docs][ref] now.\n\n[ref]: https://new.example\n"
    );
    expect(diff.items.map((i) => i.kind)).toEqual(["changed", "changed"]);
    expect(diff.items[1].after).toContain("[ref]: https://new.example");
    expect(diff.definitions).toEqual({ before: "[ref]: https://old.example", after: "[ref]: https://new.example" });
    expect(withDefinitions(diff.items[0].after!, diff.definitions.after)).toBe(
      "See [docs][ref] now.\n\n[ref]: https://new.example\n"
    );
  });

  it("shows a change to reference definitions alone", () => {
    const diff = blocks("See [docs][ref].\n\n[ref]: https://old.example\n", "See [docs][ref].\n\n[ref]: https://new.example\n");
    expect(diff.items.map((i) => i.kind)).toEqual(["equal", "changed"]);
    expect(diff.identical).toBe(false);
  });

  it("strips a BOM before the frontmatter and keeps an indented first block", () => {
    const diff = blocks("﻿---\nname: a\n---\n\n    code()\n", "---\nname: b\n---\n\n    code()\n");
    expect(diff.frontmatter?.changed).toBe(true);
    expect(diff.items).toEqual([{ kind: "equal", before: "    code()", after: "    code()" }]);
  });

  it("returns tooLarge above the line budget", () => {
    const half = Math.ceil(MAX_DIFF_LINES / 2) + 1;
    expect(diffMarkdownBlocks(numbered(half).join("\n"), numbered(half).join("\n"))).toEqual({ kind: "tooLarge" });
  });
});
