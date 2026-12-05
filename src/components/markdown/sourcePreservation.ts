import type { Editor } from "@tiptap/core";
import type { Node as ProseMirrorNode } from "@tiptap/pm/model";

/**
 * Ties the rich editor's top-level nodes to the Markdown text they came from,
 * so saving an edit rewrites only the blocks that changed. Without it, one
 * keystroke would re-serialize the whole file: `*` bullets become `-`, `__`
 * becomes `**`, setext headings become `#`, tables get padded, and so on.
 */

interface SourceEntry {
  kind: "block" | "gap";
  /** Exact source text; a gap holds the line breaks between two blocks. */
  raw: string;
  /** The document nodes parsed from `raw`; a gap may hold empty paragraphs. */
  nodes: ProseMirrorNode[];
}

export interface SourceMap {
  entries: SourceEntry[];
  owner: Map<ProseMirrorNode, number>;
}

type Piece = { kind: "entry"; index: number; text: string } | { kind: "new"; text: string; nodes: ProseMirrorNode[] };

function topLevelNodes(editor: Editor): ProseMirrorNode[] {
  const nodes: ProseMirrorNode[] = [];
  editor.state.doc.forEach((node) => {
    nodes.push(node);
  });
  return nodes;
}

function isEmptyParagraph(node: ProseMirrorNode | undefined): boolean {
  return !!node && node.type.name === "paragraph" && node.childCount === 0;
}

/**
 * Maps the editor's current document to `source`, the Markdown it was loaded
 * from. Returns null when the two cannot be matched block for block, such as
 * when reference-style links need the rest of the file; the editor then falls
 * back to serializing the whole document.
 */
export function mapSource(editor: Editor, source: string): SourceMap | null {
  const manager = editor.markdown;
  if (!manager) return null;
  try {
    const marked = manager.instance;
    const tokens = new marked.Lexer(marked.defaults).lex(source);
    if (tokens.map((token) => token.raw).join("") !== source) return null;

    const entries: SourceEntry[] = [];
    let gap = "";
    for (const token of tokens) {
      if (token.type === "space") {
        gap += token.raw;
        continue;
      }
      const block = token.raw.replace(/\n+$/, "");
      if (!block) return null;
      entries.push({ kind: "gap", raw: gap, nodes: [] });
      entries.push({ kind: "block", raw: block, nodes: [] });
      gap = token.raw.slice(block.length);
    }
    entries.push({ kind: "gap", raw: gap, nodes: [] });

    const children = topLevelNodes(editor);
    let next = 0;
    for (const entry of entries) {
      if (entry.kind === "gap") {
        while (isEmptyParagraph(children[next])) entry.nodes.push(children[next++]);
        continue;
      }
      const parsed = manager.parse(entry.raw).content ?? [];
      if (parsed.length === 0) return null;
      for (const json of parsed) {
        const node = children[next];
        // The whole-file parse marks a paragraph that runs straight into a list.
        if (node?.type.name === "paragraph" && "tightListAfter" in node.attrs) {
          json.attrs = { ...json.attrs, tightListAfter: node.attrs.tightListAfter };
        }
        if (!node || !editor.schema.nodeFromJSON(json).eq(node)) return null;
        entry.nodes.push(node);
        next += 1;
      }
    }
    if (next !== children.length) return null;

    const owner = new Map<ProseMirrorNode, number>();
    entries.forEach((entry, index) => {
      for (const node of entry.nodes) owner.set(node, index);
    });
    return { entries, owner };
  } catch {
    return null;
  }
}

/**
 * Serializes the editor's document, reusing the source text of every block
 * left untouched since `map` was made. Blocks that changed are serialized.
 */
export function serializePreservingSource(editor: Editor, map: SourceMap): string {
  const manager = editor.markdown;
  if (!manager) return editor.getMarkdown();
  const { entries, owner } = map;
  const children = topLevelNodes(editor);
  // The editor adds an empty paragraph after a final list or code block so the
  // caret can get below it; it is not content.
  while (children.length > 1 && isEmptyParagraph(children[children.length - 1]) && !owner.has(children[children.length - 1])) {
    children.pop();
  }
  const pieces: Piece[] = [];
  let changed: ProseMirrorNode[] = [];

  const flushChanged = () => {
    if (changed.length === 0) return;
    pieces.push({ kind: "new", text: manager.serialize({ type: "doc", content: changed.map((node) => node.toJSON()) }), nodes: changed });
    changed = [];
  };

  const matchesAt = (entry: SourceEntry, i: number, same: (a: ProseMirrorNode, b: ProseMirrorNode) => boolean) =>
    entry.nodes.length > 0 && entry.nodes.every((node, k) => !!children[i + k] && same(children[i + k], node));

  // Undo and paste rebuild nodes, so an unchanged block may be a new object.
  // Look for an equal one in source order, after the last block kept.
  let nextEntry = 0;
  const findEqual = (i: number): number | undefined => {
    for (let index = nextEntry; index < entries.length; index += 1) {
      const entry = entries[index];
      // Empty paragraphs are too common to match anywhere but the very next gap.
      if (entry.kind === "gap" && index !== nextEntry) continue;
      if (matchesAt(entry, i, (a, b) => a.eq(b))) return index;
    }
    return undefined;
  };

  for (let i = 0; i < children.length; ) {
    const owned = owner.get(children[i]);
    const index =
      owned !== undefined && entries[owned].nodes[0] === children[i] && matchesAt(entries[owned], i, (a, b) => a === b)
        ? owned
        : findEqual(i);
    if (index !== undefined) {
      flushChanged();
      pieces.push({ kind: "entry", index, text: entries[index].raw });
      i += entries[index].nodes.length;
      nextEntry = Math.max(nextEntry, index + 1);
    } else {
      changed.push(children[i]);
      i += 1;
    }
  }
  flushChanged();

  const isGap = (piece: Piece) => piece.kind === "entry" && entries[piece.index].kind === "gap";
  // The original spacing beside an edited block, when it is still safe: a blank
  // line or more, or a single line break where the block kept its type.
  const keptGap = (gap: SourceEntry | undefined, original: SourceEntry | undefined, edited: ProseMirrorNode) => {
    if (!gap || gap.kind !== "gap" || gap.nodes.length > 0 || !gap.raw) return null;
    if (gap.raw.includes("\n\n")) return gap.raw;
    return original?.nodes.length === 1 && original.nodes[0].type === edited.type ? gap.raw : null;
  };

  const separator = (prev: Piece, next: Piece): string => {
    // A kept gap already holds the line breaks on both of its sides.
    if (isGap(prev) || isGap(next)) return "";
    if (prev.kind === "entry" && next.kind === "entry") {
      if (next.index <= prev.index) return "\n\n";
      const between = entries.slice(prev.index + 1, next.index);
      return between.every((entry) => entry.kind === "gap" && entry.nodes.length === 0)
        ? between.map((entry) => entry.raw).join("")
        : "\n\n";
    }
    if (prev.kind === "entry" && next.kind === "new") {
      return keptGap(entries[prev.index + 1], entries[prev.index + 2], next.nodes[0]) ?? "\n\n";
    }
    if (prev.kind === "new" && next.kind === "entry") {
      return keptGap(entries[next.index - 1], entries[next.index - 2], prev.nodes[prev.nodes.length - 1]) ?? "\n\n";
    }
    return "\n\n";
  };

  // Line breaks at the start and end of the file have no node, so carry them over.
  const edge = (entry: SourceEntry) => (entry.nodes.length === 0 ? entry.raw : "");
  let out = edge(entries[0]);
  pieces.forEach((piece, i) => {
    if (i > 0) out += separator(pieces[i - 1], piece);
    out += piece.text;
  });
  return entries.length > 1 ? out + edge(entries[entries.length - 1]) : out;
}
