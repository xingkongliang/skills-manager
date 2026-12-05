import { Extension, Mark, Node, mergeAttributes, type AnyExtension, type Editor, type JSONContent } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import CodeBlock from "@tiptap/extension-code-block";
import { Markdown, type MarkdownManager } from "@tiptap/markdown";
import { Table, TableKit } from "@tiptap/extension-table";
import { ListItem, OrderedList, TaskItem, TaskList } from "@tiptap/extension-list";
import Link from "@tiptap/extension-link";
import { Marked, type marked } from "marked";

export function codeFence(code: string): string {
  const longestRun = Math.max(0, ...(code.match(/`+/g) ?? []).map((run) => run.length));
  return "`".repeat(Math.max(3, longestRun + 1));
}

const FencedCodeBlock = CodeBlock.extend({
  renderHTML({ node, HTMLAttributes }) {
    const language = (node.attrs.language as string | null) || null;
    return [
      "pre",
      mergeAttributes(this.options.HTMLAttributes, HTMLAttributes, { "data-language": language }),
      ["code", { class: language ? this.options.languageClassPrefix + language : null }, 0],
    ];
  },
  renderMarkdown(node: JSONContent) {
    const language = (node.attrs?.language as string | null) || "";
    const code = (node.content ?? []).map((child) => child.text ?? "").join("");
    const fence = codeFence(code);
    return `${fence}${language}\n${code}\n${fence}`;
  },
});

// Tiptap's ordered-list tokenizer leaves an extra space in fenced code inside numbered items.
const CommonMarkOrderedList = OrderedList.extend({
  // Tiptap inherits the parent tokenizer when this field is undefined.
  markdownTokenizer: null as unknown as undefined,
  // Tiptap's default handler reads Marked's tight-list tokens as literal text.
  parseMarkdown(token, helpers) {
    if (token.type !== "list" || !token.ordered) return [];
    const parsed = token.start === "" || token.start == null ? Number.NaN : Number(token.start);
    const start = Number.isFinite(parsed) && parsed >= 0 ? parsed : 1;
    return {
      type: "orderedList",
      ...(start !== 1 ? { attrs: { start } } : {}),
      content: token.items ? helpers.parseChildren(token.items) : [],
    };
  },
});

// Tiptap's list item reads `start || 1`, which numbers a list that starts at 0 from 1.
const ZeroStartListItem = ListItem.extend({
  renderMarkdown(node, helpers, context) {
    const start = (context?.meta?.parentAttrs as { start?: unknown } | undefined)?.start;
    const shifted = context?.parentType === "orderedList" && start === 0 ? { ...context, index: (context.index ?? 0) - 1 } : context;
    return this.parent?.(node, helpers, shifted) ?? "";
  },
});

type TableAlign = "left" | "right" | "center" | null;

function normalizeTableAlign(value: unknown): TableAlign {
  return value === "left" || value === "right" || value === "center" ? value : null;
}

function formatTableCell(
  cellNode: JSONContent,
  helpers: { renderChildren: (nodes: JSONContent | JSONContent[], separator?: string) => string },
): string {
  const content = cellNode.content ?? [];
  const raw =
    content.length > 1
      ? content.map((child) => helpers.renderChildren(child)).join("\n")
      : content.length === 1
        ? helpers.renderChildren(content)
        : "";
  return raw
    .replace(/[ \t]*\r?\n[ \t]*/g, "<br>")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/\\.|\|/g, (match) => (match === "|" ? "\\|" : match));
}

function tableSeparatorForAlign(align: TableAlign): string {
  if (align === "left") return ":---";
  if (align === "right") return "---:";
  if (align === "center") return ":---:";
  return "---";
}

// Writes compact GFM tables without padding columns or adding surrounding blank lines.
const CompactTable = Table.extend({
  renderMarkdown(node, helpers) {
    const rowNodes = node.content ?? [];
    if (rowNodes.length === 0) return "";
    const rows = rowNodes.map((rowNode) =>
      (rowNode.content ?? []).map((cellNode) => ({
        text: formatTableCell(cellNode, helpers),
        isHeader: cellNode.type === "tableHeader",
        align: normalizeTableAlign(cellNode.attrs?.align),
      })),
    );
    const columnCount = rows.reduce((max, row) => Math.max(max, row.length), 0);
    if (columnCount === 0) return "";

    const hasHeader = rows[0].some((cell) => cell.isHeader);
    const colAlignments: TableAlign[] = Array.from({ length: columnCount }, () => null);
    for (const row of rows) {
      for (let i = 0; i < columnCount; i += 1) {
        if (!colAlignments[i] && row[i]?.align) colAlignments[i] = row[i].align;
      }
    }

    const formatRow = (cells: string[]) => `| ${cells.join(" | ")} |`;
    const headerCells = Array.from({ length: columnCount }, (_, i) => (hasHeader ? (rows[0][i]?.text ?? "") : ""));
    const separatorCells = colAlignments.map(tableSeparatorForAlign);
    const bodyRows = (hasHeader ? rows.slice(1) : rows).map((row) =>
      formatRow(Array.from({ length: columnCount }, (_, i) => row[i]?.text ?? "")),
    );

    return [formatRow(headerCells), formatRow(separatorCells), ...bodyRows].join("\n");
  },
});

type BlockToken = {
  type?: string;
  raw?: string;
  ordered?: boolean;
  start?: string | number | null;
};

type TightListManager = {
  parseTokens?: (tokens: BlockToken[], parseImplicitEmptyParagraphs?: boolean) => JSONContent[];
  parseToken?: (token: BlockToken, parseImplicitEmptyParagraphs?: boolean) => JSONContent | JSONContent[] | null;
};

const tightListInstalled = new WeakSet<object>();

function canListInterruptParagraph(token: BlockToken | undefined): boolean {
  if (!token) return false;
  if (token.type === "taskList") return true;
  if (token.type !== "list") return false;
  if (!token.ordered) return true;
  return token.start === "" || token.start == null || Number(token.start) === 1;
}

function countBoundaryNewlines(prevRaw: string | undefined, nextRaw: string | undefined): number {
  const tail = (prevRaw ?? "").replace(/\r\n/g, "\n").match(/[ \t]*\n(?:[ \t]*\n)*$/)?.[0] ?? "";
  const head = (nextRaw ?? "").replace(/\r\n/g, "\n").match(/^(?:[ \t]*\n)+/)?.[0] ?? "";
  return ((tail + head).match(/\n/g) ?? []).length;
}

function installTightParagraphList(manager: MarkdownManager | undefined) {
  const target = manager as unknown as TightListManager | undefined;
  const originalParseTokens = target?.parseTokens;
  const originalParseToken = target?.parseToken;
  if (
    !target ||
    tightListInstalled.has(target) ||
    typeof originalParseTokens !== "function" ||
    typeof originalParseToken !== "function"
  ) {
    return;
  }
  tightListInstalled.add(target);
  const tightParagraphTokens = new WeakSet<object>();
  let depth = 0;

  target.parseTokens = function (tokens, parseImplicitEmptyParagraphs = false) {
    const isTopLevel = depth === 0 && parseImplicitEmptyParagraphs;
    if (isTopLevel && Array.isArray(tokens)) {
      for (let i = 0; i < tokens.length - 1; i += 1) {
        const current = tokens[i];
        const next = tokens[i + 1];
        if (
          current?.type === "paragraph" &&
          canListInterruptParagraph(next) &&
          countBoundaryNewlines(current.raw, next.raw) === 1
        ) {
          tightParagraphTokens.add(current);
        }
      }
    }
    depth += 1;
    try {
      return originalParseTokens.call(this, tokens, parseImplicitEmptyParagraphs);
    } finally {
      depth -= 1;
    }
  };

  target.parseToken = function (token, parseImplicitEmptyParagraphs = false) {
    const parsed = originalParseToken.call(this, token, parseImplicitEmptyParagraphs);
    if (
      depth === 1 &&
      parseImplicitEmptyParagraphs &&
      token &&
      tightParagraphTokens.has(token) &&
      parsed &&
      !Array.isArray(parsed) &&
      parsed.type === "paragraph" &&
      (parsed.content?.length ?? 0) > 0
    ) {
      return { ...parsed, attrs: { ...parsed.attrs, tightListAfter: true } };
    }
    return parsed;
  };
}

function isTightParagraphBeforeList(prev: JSONContent, curr: JSONContent): boolean {
  if (prev.type !== "paragraph" || prev.attrs?.tightListAfter !== true || !(prev.content?.length)) {
    return false;
  }
  if (curr.type === "bulletList" || curr.type === "taskList") return true;
  return curr.type === "orderedList" && (curr.attrs?.start ?? 1) === 1;
}

// Preserves a paragraph directly followed by a list without inserting a blank line.
const TightDocument = Node.create({
  name: "doc",
  topNode: true,
  content: "block+",
  renderMarkdown(node, helpers) {
    const children = node.content ?? [];
    if (children.length === 0) return "";
    let out = "";
    for (let i = 0; i < children.length; i += 1) {
      if (i > 0) {
        out += isTightParagraphBeforeList(children[i - 1], children[i]) ? "\n" : "\n\n";
      }
      out += helpers.renderChild?.(children[i], i) ?? helpers.renderChildren([children[i]]);
    }
    return out;
  },
});

const TightMarkdown = Markdown.extend({
  onBeforeCreate(props) {
    // Tiptap declares the callable singleton type for the parser's instance methods.
    this.options.marked = new Marked() as unknown as typeof marked;
    const rawContent =
      this.editor.options.contentType === "markdown" && typeof this.editor.options.content === "string"
        ? this.editor.options.content
        : null;
    if (rawContent === null) {
      this.parent?.(props);
      installTightParagraphList(this.editor.markdown);
      return;
    }
    const savedType = this.editor.options.contentType;
    this.editor.options.content = null;
    this.editor.options.contentType = undefined;
    this.parent?.(props);
    installTightParagraphList(this.editor.markdown);
    this.editor.options.contentType = savedType;
    const json = this.editor.markdown?.parse(rawContent);
    this.editor.options.content = json?.content?.length ? json : rawContent;
  },
});

const TightParagraphList = Extension.create({
  name: "tightParagraphList",
  addGlobalAttributes() {
    return [
      {
        types: ["paragraph"],
        attributes: {
          tightListAfter: {
            default: false,
            rendered: false,
          },
        },
      },
    ];
  },
});

// Tiptap drops this source syntax unless the editor stores it as text.
const RawBlock = Node.create({
  name: "rawBlock",
  group: "block",
  content: "text*",
  marks: "",
  code: true,
  defining: true,
  markdownTokenName: "html",
  parseHTML() {
    return [{ tag: "pre[data-raw-block]", preserveWhitespace: "full" }];
  },
  renderHTML({ HTMLAttributes }) {
    return ["pre", mergeAttributes(HTMLAttributes, { "data-raw-block": "", class: "md-raw-block" }), 0];
  },
  parseMarkdown(token) {
    const raw = String(token.raw ?? token.text ?? "").replace(/\s+$/, "");
    if (!raw) return [];
    return { type: "rawBlock", content: [{ type: "text", text: raw }] };
  },
  renderMarkdown(node: JSONContent) {
    return (node.content ?? []).map((child) => child.text ?? "").join("");
  },
});

// Marked emits link reference definitions as `def` tokens.
const ReferenceDefinition = Extension.create({
  name: "referenceDefinition",
  markdownTokenName: "def",
  parseMarkdown(token) {
    const raw = String(token.raw ?? "").replace(/\s+$/, "");
    if (!raw) return [];
    return { type: "rawBlock", content: [{ type: "text", text: raw }] };
  },
});

const INLINE_HTML =
  /^(?:<[A-Za-z][A-Za-z0-9-]*(?:\s+[A-Za-z_:][\w.:-]*(?:\s*=\s*(?:[^\s"'=<>`]+|'[^']*'|"[^"]*"))?)*\s*\/?>|<\/[A-Za-z][A-Za-z0-9-]*\s*>|<!--[\s\S]*?-->)/;

// A mark keeps raw HTML intact inside bold, italic, and link text.
const RawInline = Mark.create({
  name: "rawInline",
  code: true,
  inclusive: false,
  markdownTokenName: "rawInline",
  markdownTokenizer: {
    name: "rawInline",
    level: "inline",
    start: (src: string) => src.search(/<[A-Za-z/!]/),
    tokenize(src: string) {
      const match = INLINE_HTML.exec(src);
      if (!match) return undefined;
      return { type: "rawInline", raw: match[0], text: match[0] };
    },
  },
  parseHTML() {
    return [{ tag: "span[data-raw-inline]" }];
  },
  renderHTML() {
    return ["span", { "data-raw-inline": "", class: "md-raw-inline" }, 0];
  },
  parseMarkdown(token, helpers) {
    return helpers.applyMark("rawInline", [{ type: "text", text: String(token.raw ?? "") }]);
  },
  renderMarkdown(node, helpers) {
    return helpers.renderChildren(node.content ?? []);
  },
});

// Tiptap's fallback escapes inline Markdown in block-level text tokens.
const BlockText = Extension.create({
  name: "blockText",
  priority: 1000,
  markdownTokenName: "text",
  parseMarkdown(token, helpers) {
    if (token.tokens?.length) return { type: "paragraph", content: helpers.parseInline(token.tokens) };
    const text = String(token.text ?? "");
    return text ? { type: "paragraph", content: [{ type: "text", text }] } : [];
  },
});

function imageDestination(src: string): string {
  return /[\s()<>]/.test(src) ? `<${src.replace(/[<>]/g, encodeURIComponent)}>` : src;
}

function imageTitle(title: string | null | undefined): string {
  return title ? ` "${title.replace(/(["\\])/g, "\\$1")}"` : "";
}

export function imageMarkdown(attrs: { src?: string; alt?: string; title?: string | null; href?: string | null; hrefTitle?: string | null }): string {
  const alt = (attrs.alt ?? "").replace(/([\\[\]])/g, "\\$1");
  const image = `![${alt}](${imageDestination(attrs.src ?? "")}${imageTitle(attrs.title)})`;
  return attrs.href ? `[${image}](${imageDestination(attrs.href)}${imageTitle(attrs.hrefTitle)})` : image;
}

// Tiptap's link renderer writes destinations with spaces and titles with quotes unescaped.
const MarkdownLink = Link.extend({
  renderMarkdown(node: JSONContent, helpers) {
    const href = (node.attrs?.href as string | null | undefined) ?? "";
    const title = node.attrs?.title as string | null | undefined;
    return `[${helpers.renderChildren(node)}](${imageDestination(href)}${imageTitle(title)})`;
  },
});

// Relative image paths cannot load in the editor, so these nodes display alt text.
const MarkdownImage = Node.create({
  name: "markdownImage",
  group: "inline",
  inline: true,
  atom: true,
  selectable: true,
  draggable: true,
  addAttributes() {
    return {
      src: { default: "" },
      alt: { default: "" },
      title: { default: null },
      href: { default: null },
      hrefTitle: { default: null },
    };
  },
  markdownTokenName: "image",
  parseHTML() {
    return [
      {
        tag: "span[data-md-image]",
        getAttrs: (el) => {
          const element = el as HTMLElement;
          return {
            src: element.getAttribute("data-src") ?? "",
            alt: element.getAttribute("data-alt") ?? "",
            title: element.getAttribute("data-title"),
            href: element.getAttribute("data-href"),
            hrefTitle: element.getAttribute("data-href-title"),
          };
        },
      },
    ];
  },
  renderHTML({ node }) {
    const { src, alt, title, href, hrefTitle } = node.attrs as Record<string, string | null>;
    return [
      "span",
      {
        "data-md-image": "",
        "data-src": src,
        "data-alt": alt,
        "data-title": title,
        "data-href": href,
        "data-href-title": hrefTitle,
        class: href ? "md-image md-image-linked" : "md-image",
        title: href ? `${src} → ${href}` : src,
      },
      alt || src || "",
    ];
  },
  renderText({ node }) {
    return imageMarkdown(node.attrs);
  },
  parseMarkdown(token) {
    return {
      type: "markdownImage",
      attrs: { src: token.href ?? "", alt: token.text ?? "", title: token.title ?? null },
    };
  },
  renderMarkdown(node: JSONContent) {
    return imageMarkdown(node.attrs ?? {});
  },
});

const DESTINATION = String.raw`(<[^<>\n]*>|[^\s()<>]+)`;
const TITLE = String.raw`(?:\s+("(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'))?`;
const LINKED_IMAGE = new RegExp(
  String.raw`^\[!\[((?:\\.|[^\]\\])*)\]\(\s*${DESTINATION}${TITLE}\s*\)\]\(\s*${DESTINATION}${TITLE}\s*\)`,
);

function unwrapDestination(value: string): string {
  return value.startsWith("<") && value.endsWith(">") ? value.slice(1, -1) : value;
}

function unwrapTitle(value: string | undefined): string | null {
  if (!value) return null;
  return value.slice(1, -1).replace(/\\(["'\\])/g, "$1");
}

// Tiptap drops the outer link when a link mark wraps an atom node during parsing.
const LinkedImage = Extension.create({
  name: "linkedImage",
  markdownTokenName: "linkedImage",
  markdownTokenizer: {
    name: "linkedImage",
    level: "inline",
    start: (src: string) => src.indexOf("[!["),
    tokenize(src: string) {
      const match = LINKED_IMAGE.exec(src);
      if (!match) return undefined;
      return {
        type: "linkedImage",
        raw: match[0],
        text: match[1].replace(/\\([\\[\]])/g, "$1"),
        src: unwrapDestination(match[2]),
        title: unwrapTitle(match[3]),
        href: unwrapDestination(match[4]),
        hrefTitle: unwrapTitle(match[5]),
      };
    },
  },
  parseMarkdown(token) {
    return {
      type: "markdownImage",
      attrs: {
        src: token.src,
        alt: token.text,
        title: token.title,
        href: token.href,
        hrefTitle: token.hrefTitle,
      },
    };
  },
});

/** Escapes HTML characters where Markdown would parse them as markup. */
export function encodeMarkdownEntities(text: string, atLineStart = true): string {
  return text
    .replace(/&(?=#?[A-Za-z0-9]+;)/g, "&amp;")
    .replace(/<(?=[A-Za-z/!?])/g, "&lt;")
    .replace(/(^|\n)([ \t]*)>/g, (match: string, lineStart: string, indent: string) =>
      lineStart || atLineStart ? `${lineStart}${indent}&gt;` : match,
    );
}

/** Escapes line prefixes that would parse as new Markdown blocks. */
export function escapeBlockStarts(text: string, atLineStart = true): string {
  return text.replace(
    /(^|\n)([ \t]{0,3})(#+|[-+](?=[ \t]|$|\n)|\d{1,9}(?=[.)](?:[ \t]|$|\n))|=+[ \t]*(?=$|\n)|-{2,}[ \t]*(?=$|\n))/g,
    (match: string, lineStart: string, indent: string, marker: string) => {
      if (!lineStart && !atLineStart) return match;
      const digits = /^\d+/.exec(marker);
      if (digits) return `${lineStart}${indent}${digits[0]}\\`;
      return `${lineStart}${indent}\\${marker}`;
    },
  );
}

type EscapingManager = {
  encodeTextForMarkdown?: (text: string, node: JSONContent, parentNode?: JSONContent) => string;
  escapeMarkdownSyntax?: (text: string) => string;
  codeTypes?: unknown;
};

const ESCAPE_PROBE = "*_`[<&";

const tidied = new WeakSet<object>();

function inCodeContext(manager: EscapingManager, node: JSONContent, parentNode?: JSONContent): boolean {
  const codeTypes = manager.codeTypes;
  if (!(codeTypes instanceof Set)) return false;
  if (parentNode?.type && codeTypes.has(parentNode.type)) return true;
  return (node.marks ?? []).some((mark) => codeTypes.has(typeof mark === "string" ? mark : mark.type));
}

function startsLine(node: JSONContent, parentNode?: JSONContent): boolean {
  const siblings = parentNode?.content;
  const index = siblings ? siblings.indexOf(node) : -1;
  // Tiptap can pass a copy of the node when it splits off whitespace.
  if (!siblings || index <= 0) return true;
  for (let i = index - 1; i >= 0; i -= 1) {
    const previous = siblings[i];
    if (previous.type === "hardBreak") return true;
    if (previous.type !== "text") return false;
    const text = previous.text ?? "";
    if (/\n[ \t]*$/.test(text)) return true;
    if (/^[ \t]*$/.test(text)) continue;
    return false;
  }
  return true;
}

export function tidyEntityEscaping(manager: MarkdownManager | undefined) {
  const target = manager as unknown as EscapingManager | undefined;
  const original = target?.encodeTextForMarkdown;
  const escapeSyntax = target?.escapeMarkdownSyntax;
  if (!target || tidied.has(target) || typeof original !== "function" || typeof escapeSyntax !== "function") return;
  tidied.add(target);
  target.encodeTextForMarkdown = function (text, node, parentNode) {
    if (inCodeContext(this, node, parentNode)) return text;
    // Tiptap leaves the probe unchanged in code contexts.
    if (original.call(this, ESCAPE_PROBE, node, parentNode) === ESCAPE_PROBE) return original.call(this, text, node, parentNode);
    const atLineStart = startsLine(node, parentNode);
    return escapeBlockStarts(escapeSyntax.call(this, encodeMarkdownEntities(text, atLineStart)), atLineStart);
  };
}

const TidyEscaping = Extension.create({
  name: "tidyMarkdownEscaping",
  // Tiptap's Markdown extension creates the manager in its earlier onBeforeCreate hook.
  onBeforeCreate() {
    tidyEntityEscaping(this.editor.markdown);
  },
  onCreate() {
    tidyEntityEscaping(this.editor.markdown);
  },
});

export interface RichShortcutHandlers {
  /** Return false to let other handlers process the save shortcut. */
  onSave?: () => boolean;
  onLinkShortcut?: () => boolean;
}

const SHORTCUTS = "richEditorShortcuts";

const Shortcuts = Extension.create<Record<string, never>, RichShortcutHandlers>({
  name: SHORTCUTS,
  addStorage() {
    return {};
  },
  addKeyboardShortcuts() {
    return {
      "Mod-s": () => this.storage.onSave?.() ?? false,
      "Mod-k": () => this.storage.onLinkShortcut?.() ?? false,
    };
  },
});

export function setRichShortcutHandlers(editor: Editor, handlers: RichShortcutHandlers) {
  const storage = (editor.storage as unknown as Record<string, RichShortcutHandlers | undefined>)[SHORTCUTS];
  if (storage) Object.assign(storage, handlers);
}

export function createRichExtensions(): AnyExtension[] {
  return [
    StarterKit.configure({
      document: false,
      codeBlock: false,
      orderedList: false,
      listItem: false,
      // Markdown has no underline syntax.
      underline: false,
      link: false,
    }),
    TightDocument,
    MarkdownLink.configure({
      openOnClick: false,
      enableClickSelection: true,
      autolink: true,
      linkOnPaste: true,
    }),
    FencedCodeBlock,
    CommonMarkOrderedList,
    ZeroStartListItem,
    CompactTable.configure({ resizable: false }),
    TableKit.configure({ table: false }),
    TaskList,
    TaskItem.configure({ nested: true }),
    RawBlock,
    ReferenceDefinition,
    RawInline,
    BlockText,
    MarkdownImage,
    LinkedImage,
    TightMarkdown.configure({ indentation: { style: "space", size: 2 } }),
    TightParagraphList,
    TidyEscaping,
    Shortcuts,
  ];
}
