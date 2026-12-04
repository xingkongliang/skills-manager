import { diffArrays, diffLines, diffWordsWithSpace } from "diff";
import { unified } from "unified";
import remarkParse from "remark-parse";
import remarkGfm from "remark-gfm";
import type { Root, RootContent } from "mdast";

export const CONTEXT_LINES = 3;
export const MAX_DIFF_LINES = 20_000;
export const MAX_EDIT_LENGTH = 5_000;
export const MAX_WORD_DIFF_CHARS = 2_000;
const MAX_WORD_EDITS = 200;
const WORD_DIFF_BUDGET_CHARS = 200_000;
const DIFF_TIMEOUT_MS = 1_000;

export interface TooLarge {
  kind: "tooLarge";
}

export interface WordSegment {
  text: string;
  kind: "equal" | "added" | "removed";
}

export interface DiffRow {
  kind: "context" | "added" | "removed" | "modified";
  oldNumber: number | null;
  newNumber: number | null;
  oldText: string | null;
  newText: string | null;
  oldSegments?: WordSegment[];
  newSegments?: WordSegment[];
}

export interface DiffHunk {
  type: "hunk";
  start: number;
  end: number;
  oldStart: number;
  oldCount: number;
  newStart: number;
  newCount: number;
}

export interface DiffGap {
  type: "gap";
  start: number;
  end: number;
}

export interface LineDiff {
  kind: "lines";
  rows: DiffRow[];
  sections: Array<DiffHunk | DiffGap>;
  additions: number;
  deletions: number;
  identical: boolean;
}

export interface BlockDiffItem {
  kind: "equal" | "added" | "removed" | "changed";
  before?: string;
  after?: string;
}

export interface BlockDiff {
  kind: "blocks";
  frontmatter: { before: string; after: string; changed: boolean } | null;
  items: BlockDiffItem[];
  /** Reference definitions let Markdown links resolve when a block renders on its own. */
  definitions: { before: string; after: string };
  identical: boolean;
}

export function normalizeNewlines(text: string): string {
  return text.replace(/\r\n?/g, "\n");
}

function splitLines(text: string): string[] {
  if (text === "") return [];
  const lines = text.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  return lines;
}

function lineCount(text: string): number {
  let count = 1;
  for (let i = 0; i < text.length; i += 1) if (text.charCodeAt(i) === 10) count += 1;
  return count;
}

function exceedsLineBudget(original: string, updated: string): boolean {
  return lineCount(original) + lineCount(updated) > MAX_DIFF_LINES;
}

export function diffWordSegments(
  oldText: string,
  newText: string
): { oldSegments: WordSegment[]; newSegments: WordSegment[] } | null {
  if (oldText.length > MAX_WORD_DIFF_CHARS || newText.length > MAX_WORD_DIFF_CHARS) return null;
  const changes = diffWordsWithSpace(oldText, newText, { maxEditLength: MAX_WORD_EDITS });
  if (!changes) return null;
  const oldSegments: WordSegment[] = [];
  const newSegments: WordSegment[] = [];
  let sharedText = false;
  for (const change of changes) {
    if (change.added) {
      newSegments.push({ text: change.value, kind: "added" });
    } else if (change.removed) {
      oldSegments.push({ text: change.value, kind: "removed" });
    } else {
      oldSegments.push({ text: change.value, kind: "equal" });
      newSegments.push({ text: change.value, kind: "equal" });
      if (change.value.trim() !== "") sharedText = true;
    }
  }
  return sharedText ? { oldSegments, newSegments } : null;
}

function pairChangeRun(
  removed: string[],
  added: string[],
  oldNumber: number,
  newNumber: number,
  rows: DiffRow[],
  wordBudget: { chars: number }
) {
  const paired = Math.min(removed.length, added.length);
  for (let i = 0; i < paired; i += 1) {
    wordBudget.chars -= removed[i].length + added[i].length;
    const words = wordBudget.chars >= 0 ? diffWordSegments(removed[i], added[i]) : null;
    rows.push({
      kind: "modified",
      oldNumber: oldNumber + i,
      newNumber: newNumber + i,
      oldText: removed[i],
      newText: added[i],
      ...(words ?? {}),
    });
  }
  for (let i = paired; i < removed.length; i += 1) {
    rows.push({ kind: "removed", oldNumber: oldNumber + i, newNumber: null, oldText: removed[i], newText: null });
  }
  for (let i = paired; i < added.length; i += 1) {
    rows.push({ kind: "added", oldNumber: null, newNumber: newNumber + i, oldText: null, newText: added[i] });
  }
}

function buildSections(rows: DiffRow[], context: number): Array<DiffHunk | DiffGap> {
  const ranges: Array<[number, number]> = [];
  rows.forEach((row, index) => {
    if (row.kind === "context") return;
    const start = Math.max(0, index - context);
    const end = Math.min(rows.length, index + context + 1);
    const last = ranges[ranges.length - 1];
    if (last && start <= last[1]) last[1] = Math.max(last[1], end);
    else ranges.push([start, end]);
  });

  const sections: Array<DiffHunk | DiffGap> = [];
  let cursor = 0;
  for (const [start, end] of ranges) {
    if (start > cursor) sections.push({ type: "gap", start: cursor, end: start });
    const slice = rows.slice(start, end);
    const oldNumbers = slice.flatMap((row) => (row.oldNumber == null ? [] : [row.oldNumber]));
    const newNumbers = slice.flatMap((row) => (row.newNumber == null ? [] : [row.newNumber]));
    sections.push({
      type: "hunk",
      start,
      end,
      oldStart: oldNumbers[0] ?? 0,
      oldCount: oldNumbers.length,
      newStart: newNumbers[0] ?? 0,
      newCount: newNumbers.length,
    });
    cursor = end;
  }
  if (cursor < rows.length) sections.push({ type: "gap", start: cursor, end: rows.length });
  return sections;
}

/** Compares lines and ignores line-ending style and missing final newlines. */
export function diffMarkdownLines(
  original: string,
  updated: string,
  { context = CONTEXT_LINES }: { context?: number } = {}
): LineDiff | TooLarge {
  const before = normalizeNewlines(original);
  const after = normalizeNewlines(updated);
  if (exceedsLineBudget(before, after)) return { kind: "tooLarge" };

  const withEol = (text: string) => (text === "" || text.endsWith("\n") ? text : `${text}\n`);
  const changes = diffLines(withEol(before), withEol(after), {
    maxEditLength: MAX_EDIT_LENGTH,
    timeout: DIFF_TIMEOUT_MS,
  });
  if (!changes) return { kind: "tooLarge" };

  const rows: DiffRow[] = [];
  let oldNumber = 1;
  let newNumber = 1;
  let additions = 0;
  let deletions = 0;
  let removedRun: string[] = [];
  let addedRun: string[] = [];
  const wordBudget = { chars: WORD_DIFF_BUDGET_CHARS };

  const flush = () => {
    if (removedRun.length === 0 && addedRun.length === 0) return;
    pairChangeRun(removedRun, addedRun, oldNumber, newNumber, rows, wordBudget);
    oldNumber += removedRun.length;
    newNumber += addedRun.length;
    removedRun = [];
    addedRun = [];
  };

  for (const change of changes) {
    const lines = splitLines(change.value);
    if (change.added) {
      addedRun.push(...lines);
      additions += lines.length;
    } else if (change.removed) {
      removedRun.push(...lines);
      deletions += lines.length;
    } else {
      flush();
      for (const line of lines) {
        rows.push({ kind: "context", oldNumber, newNumber, oldText: line, newText: line });
        oldNumber += 1;
        newNumber += 1;
      }
    }
  }
  flush();

  return {
    kind: "lines",
    rows,
    sections: buildSections(rows, context),
    additions,
    deletions,
    identical: additions === 0 && deletions === 0,
  };
}

// WebKit before Safari 16.4 rejects the lookbehind regex in remark-gfm (#613).
const SUPPORTS_LOOKBEHIND = (() => {
  try {
    new RegExp("(?<=a)b");
    return true;
  } catch {
    return false;
  }
})();

/** Splits off the leading YAML frontmatter from text with LF line endings. */
export function splitFrontmatter(text: string): { frontmatter: string | null; body: string } {
  const content = text.charCodeAt(0) === 0xfeff ? text.slice(1) : text;
  if (!content.startsWith("---\n")) return { frontmatter: null, body: content };
  const rest = content.slice(4);
  const closing = /(?:^|\n)---(?:\n|$)/.exec(rest);
  if (!closing) return { frontmatter: null, body: content };
  return {
    frontmatter: rest.slice(0, closing.index),
    // Leading spaces can mark an indented code block.
    body: rest.slice(closing.index + closing[0].length).replace(/^\n+/, ""),
  };
}

function parseMarkdown(body: string): Root {
  const processor = SUPPORTS_LOOKBEHIND ? unified().use(remarkParse).use(remarkGfm) : unified().use(remarkParse);
  return processor.parse(body) as Root;
}

function sliceNode(body: string, node: RootContent): string {
  const start = node.position?.start.offset;
  const end = node.position?.end.offset;
  return start == null || end == null ? "" : body.slice(start, end);
}

function splitBlocks(body: string): { blocks: string[]; definitions: string[] } {
  const blocks: string[] = [];
  const definitions: string[] = [];
  for (const node of parseMarkdown(body).children) {
    const source = sliceNode(body, node);
    if (node.type === "definition") definitions.push(source);
    else if (source.trim() !== "") blocks.push(source);
  }
  return { blocks, definitions };
}

/** Compares top-level Markdown blocks and reports frontmatter changes separately. */
export function diffMarkdownBlocks(original: string, updated: string): BlockDiff | TooLarge {
  const before = normalizeNewlines(original);
  const after = normalizeNewlines(updated);
  if (exceedsLineBudget(before, after)) return { kind: "tooLarge" };

  const left = splitFrontmatter(before);
  const right = splitFrontmatter(after);
  const leftBlocks = splitBlocks(left.body);
  const rightBlocks = splitBlocks(right.body);

  const changes = diffArrays(leftBlocks.blocks, rightBlocks.blocks, {
    maxEditLength: MAX_EDIT_LENGTH,
    timeout: DIFF_TIMEOUT_MS,
  });
  if (!changes) return { kind: "tooLarge" };

  const items: BlockDiffItem[] = [];
  let removedRun: string[] = [];
  let addedRun: string[] = [];
  const flush = () => {
    const paired = Math.min(removedRun.length, addedRun.length);
    for (let i = 0; i < paired; i += 1) items.push({ kind: "changed", before: removedRun[i], after: addedRun[i] });
    for (let i = paired; i < removedRun.length; i += 1) items.push({ kind: "removed", before: removedRun[i] });
    for (let i = paired; i < addedRun.length; i += 1) items.push({ kind: "added", after: addedRun[i] });
    removedRun = [];
    addedRun = [];
  };
  for (const change of changes) {
    if (change.added) addedRun.push(...change.value);
    else if (change.removed) removedRun.push(...change.value);
    else {
      flush();
      for (const block of change.value) items.push({ kind: "equal", before: block, after: block });
    }
  }
  flush();

  const definitionsBefore = leftBlocks.definitions.join("\n");
  const definitionsAfter = rightBlocks.definitions.join("\n");
  if (definitionsBefore !== definitionsAfter) {
    const literal = (defs: string) => (defs ? "````text\n" + defs + "\n````" : "");
    items.push(
      !definitionsBefore
        ? { kind: "added", after: literal(definitionsAfter) }
        : !definitionsAfter
          ? { kind: "removed", before: literal(definitionsBefore) }
          : { kind: "changed", before: literal(definitionsBefore), after: literal(definitionsAfter) }
    );
  }

  const frontmatter =
    left.frontmatter == null && right.frontmatter == null
      ? null
      : {
          before: left.frontmatter ?? "",
          after: right.frontmatter ?? "",
          changed: (left.frontmatter ?? null) !== (right.frontmatter ?? null),
        };

  return {
    kind: "blocks",
    frontmatter,
    items,
    definitions: { before: definitionsBefore, after: definitionsAfter },
    identical: !frontmatter?.changed && items.every((item) => item.kind === "equal"),
  };
}

/** Adds reference definitions so links resolve when the block renders alone. */
export function withDefinitions(block: string, definitions: string): string {
  return definitions ? `${block}\n\n${definitions}\n` : block;
}
