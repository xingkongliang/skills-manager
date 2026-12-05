// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { Editor, type JSONContent } from "@tiptap/core";
import { marked } from "marked";
import { RichMarkdownEditor } from "./RichMarkdownEditor";
import type { MarkdownManager } from "@tiptap/markdown";
import { codeFence, createRichExtensions, encodeMarkdownEntities, tidyEntityEscaping } from "./richMarkdown";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

beforeAll(() => {
  (globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
  // ProseMirror needs geometry methods that jsdom does not provide.
  const rect = { x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, toJSON: () => ({}) };
  const rects = () => Object.assign([rect], { item: () => rect }) as unknown as DOMRectList;
  Range.prototype.getClientRects = rects;
  Range.prototype.getBoundingClientRect = () => rect as DOMRect;
  Element.prototype.getClientRects = rects;
  Element.prototype.scrollIntoView = () => {};
  document.elementFromPoint = () => null;
});

const editors: Editor[] = [];

type Encoder = (text: string, node: JSONContent, parentNode?: JSONContent) => string;
afterAll(() => editors.forEach((editor) => editor.destroy()));

function load(markdown: string) {
  const editor = new Editor({ extensions: createRichExtensions(), content: markdown, contentType: "markdown" });
  editors.push(editor);
  return editor;
}

function roundTrip(markdown: string) {
  return load(markdown).getMarkdown();
}

function normalize(markdown: string) {
  return markdown.replace(/[ \t]+$/gm, "").replace(/\n{2,}/g, "\n\n").trim();
}

function texts(json: JSONContent): string[] {
  const out: string[] = [];
  const walk = (node: JSONContent) => {
    if (node.text) out.push(node.text);
    if (node.attrs && Object.keys(node.attrs).length) out.push(JSON.stringify(node.attrs));
    node.marks?.forEach((mark) => out.push(`${mark.type}:${JSON.stringify(mark.attrs ?? {})}`));
    node.content?.forEach(walk);
  };
  walk(json);
  return out;
}

const SAMPLE = [
  "# Title",
  "",
  "Para with **bold**, *italic*, ~~strike~~, `code` and [a link](https://example.com \"Tip\").",
  "Line with a hard break  ",
  "next line.",
  "",
  "## Section",
  "",
  "### Sub",
  "",
  "- one",
  "- two",
  "  - nested",
  "",
  "3. three",
  "4. four",
  "",
  "- [ ] todo",
  "- [x] done",
  "",
  "> quoted **text**",
  "",
  "```ts",
  "const a: number = 1;",
  "```",
  "",
  "---",
  "",
  "| Name | Value |",
  "| --- | --- |",
  "| a \\| b | `2` |",
  "",
  "Press <kbd>Ctrl</kbd>+<kbd>S</kbd>.",
  "",
  "<!-- keep me -->",
  "",
  '<div align="center">',
  '  <img src="logo.png">',
  "</div>",
  "",
  '![Logo](./assets/logo.png "The logo") and [![badge](https://img.example/b.svg)](https://ci.example)',
  "",
  "See [the docs][docs].",
  "",
  '[docs]: https://docs.example "Docs"',
  "",
  "1. Run:",
  "",
  "   ```bash",
  "   npm test",
  "   ```",
  "2. Then",
  "",
  "> Quoted code:",
  ">",
  "> ```js",
  "> x()",
  "> ```",
  "",
  "- Details:",
  "",
  "  <details>",
  "  <summary>More</summary>",
  "  </details>",
  "- Tasks:",
  "  - [ ] sub task",
  "  - [x] sub done",
].join("\n");

describe("rich markdown round trip", () => {
  it("keeps every supported construct", () => {
    const out = roundTrip(SAMPLE);
    for (const fragment of [
      "# Title",
      "**bold**",
      "*italic*",
      "~~strike~~",
      "`code`",
      '[a link](https://example.com "Tip")',
      "## Section",
      "### Sub",
      "- one",
      "  - nested",
      "3. three",
      "4. four",
      "> quoted **text**",
      "```ts\nconst a: number = 1;\n```",
      "---",
      "| a \\| b",
      "`2`",
      "Press <kbd>Ctrl</kbd>+<kbd>S</kbd>.",
      "<!-- keep me -->",
      '<div align="center">\n  <img src="logo.png">\n</div>',
      '![Logo](./assets/logo.png "The logo")',
      "[![badge](https://img.example/b.svg)](https://ci.example)",
      '[the docs](https://docs.example "Docs")',
      '[docs]: https://docs.example "Docs"',
      "   ```bash\n   npm test\n   ```",
      "> ```js\n> x()\n> ```",
      "  <details>\n  <summary>More</summary>\n  </details>",
      "  - [ ] sub task\n  - [x] sub done",
    ]) {
      expect(out).toContain(fragment);
    }
    expect(out).toMatch(/hard break(?: {2}|\\)\nnext line/);
  });

  it("is stable: serializing again changes nothing", () => {
    const once = roundTrip(SAMPLE);
    expect(roundTrip(once)).toBe(once);
    expect(texts(load(once).getJSON())).toEqual(texts(load(SAMPLE).getJSON()));
  });

  it("keeps task list state", () => {
    const out = normalize(roundTrip("- [ ] open\n- [x] closed\n"));
    expect(out).toBe("- [ ] open\n- [x] closed");
  });

  it("keeps the code fence language and nested fences", () => {
    const nested = "````markdown\nExample:\n```bash\necho hi\n```\n````";
    expect(normalize(roundTrip(nested))).toBe(nested);
    expect(normalize(roundTrip("```python\nprint(1)\n```"))).toBe("```python\nprint(1)\n```");
  });

  it("keeps code inside numbered steps byte for byte", () => {
    const steps = "1. Run:\n\n   ```bash\n   npm test\n   ```\n2. Then";
    const editor = load(steps);
    expect(editor.$node("codeBlock")?.textContent).toBe("npm test");
    expect(normalize(editor.getMarkdown())).toBe("1. Run:\n   ```bash\n   npm test\n   ```\n2. Then");
  });

  it("parses inline marks inside tight numbered lists", () => {
    const steps = "1. **Dry run.** `run`\n2. **Triage.** check";
    expect(normalize(roundTrip(steps))).toBe(steps);
    expect(normalize(roundTrip("5. five\n6. six"))).toBe("5. five\n6. six");
  });

  it("keeps inline HTML inside emphasis", () => {
    expect(normalize(roundTrip("The status says *validated for <scope>* now."))).toBe(
      "The status says *validated for <scope>* now."
    );
  });

  it("parses inline Markdown on a line right after a code block in a list item", () => {
    const md = "1. Set:\n   ```bash\n   x\n   ```\n   Then load `~/.env` **first**:";
    const once = roundTrip(md);
    expect(once).toContain("Then load `~/.env` **first**:");
    expect(roundTrip(once)).toBe(once);
  });

  it("escapes soft-wrapped lines that would start a block", () => {
    const text = "does this make the\n#40 mistake? and\n- not a list\n2. not a step\n---";
    const editor = load("");
    editor.commands.setContent({ type: "doc", content: [{ type: "paragraph", content: [{ type: "text", text }] }] });
    const reloaded = load(editor.getMarkdown());
    expect(reloaded.getText()).toBe(text);
    expect(reloaded.getJSON().content).toHaveLength(1);
  });

  it("keeps a GFM table compact without padding columns", () => {
    const table = [
      "| **First Word** | **Meaning** |",
      "| --- | --- |",
      "| Add | Create a new capability |",
      "| Fix | Resolve a bug |",
    ].join("\n");
    expect(roundTrip(table)).toBe(table);
  });

  it("preserves table column alignment markers compactly", () => {
    const aligned = [
      "| Left | Center | Right | Plain |",
      "| :--- | :---: | ---: | --- |",
      "| a | b | c | d |",
    ].join("\n");
    expect(roundTrip(aligned)).toBe(aligned);
  });

  it("keeps a paragraph directly followed by a list without inserting a blank line", () => {
    const tightBullet = "**Good**\n- concise item\n- clear action";
    expect(roundTrip(tightBullet)).toBe(tightBullet);
    expect(roundTrip(roundTrip(tightBullet))).toBe(tightBullet);

    const tightOrdered = "Steps:\n1. first\n2. second";
    expect(roundTrip(tightOrdered)).toBe(tightOrdered);

    const tightTask = "Checklist:\n- [ ] one\n- [x] two";
    expect(roundTrip(tightTask)).toBe(tightTask);

    const loose = "**Good**\n\n- separated item\n- second";
    expect(roundTrip(loose)).toBe(loose);

    const looseTask = "Checklist:\n\n- [ ] one\n- [x] two";
    expect(roundTrip(looseTask)).toBe(looseTask);
  });

  it("writes plain text without needless entities and reads it back unchanged", () => {
    const samples = [
      "a -> b and x < y",
      "A & B, AT&T",
      "literal &amp; entity",
      "<div> typed as text",
      "> not a quote",
      "a <!-- not a comment",
      "1 < 2 > 0",
    ];
    for (const text of samples) {
      const editor = load("");
      editor.commands.setContent({ type: "doc", content: [{ type: "paragraph", content: [{ type: "text", text }] }] });
      const markdown = editor.getMarkdown();
      expect(load(markdown).getText()).toBe(text);
    }
    expect(roundTrip("a -> b, x < y, A & B")).toBe("a -> b, x < y, A & B");
  });

  it("does not add blank lines around a table", () => {
    const table = "| A | B |\n| --- | --- |\n| 1 | 2 |";
    const first = roundTrip(`${table}\n\npara`);
    expect(first.startsWith("|")).toBe(true);
    expect(first).toMatch(/\|\n\npara$/);
    expect(roundTrip(`para\n\n${table}\n\nafter`)).not.toContain("\n\n\n");
  });

  it("leaves text after inline content on the same line unescaped", () => {
    for (const md of [
      "- **Step 1** - run tests",
      "`foo` > `bar`",
      "`item` #1",
      "**a** + **b**",
      "[x](y.md) 2. two",
      "**a** - **b**",
      "**a**-**b**",
      "*x* ===",
    ]) {
      expect(roundTrip(md)).toBe(md);
    }
  });

  it("escapes block markers at the start of a paragraph and after a hard break", () => {
    for (const text of ["-", "+", "- item", "# heading", "> quote", "1. step"]) {
      const editor = load("");
      editor.commands.setContent({ type: "doc", content: [{ type: "paragraph", content: [{ type: "text", text }] }] });
      const reloaded = load(editor.getMarkdown()).getJSON();
      expect(reloaded.content).toHaveLength(1);
      expect(reloaded.content?.[0].type).toBe("paragraph");
      expect(load(editor.getMarkdown()).getText()).toBe(text);
    }

    const editor = load("");
    editor.commands.setContent({
      type: "doc",
      content: [{ type: "paragraph", content: [{ type: "text", text: "a" }, { type: "hardBreak" }, { type: "text", text: "- b" }] }],
    });
    const markdown = editor.getMarkdown();
    expect(markdown).toContain("\\- b");
    const reloaded = load(markdown);
    expect(reloaded.getJSON().content).toHaveLength(1);
    expect(reloaded.getJSON().content?.[0].type).toBe("paragraph");
    expect(reloaded.getText()).toContain("- b");
  });

  it("escapes block markers after leading whitespace-only siblings", () => {
    const editor = load("");
    editor.commands.setContent({
      type: "doc",
      content: [
        {
          type: "paragraph",
          content: [
            { type: "text", text: "  ", marks: [{ type: "bold" }] },
            { type: "text", text: "- item" },
          ],
        },
      ],
    });
    const markdown = editor.getMarkdown();
    expect(markdown).toContain("\\- item");
    const reloaded = load(markdown);
    expect(reloaded.getJSON().content).toHaveLength(1);
    expect(reloaded.getJSON().content?.[0].type).toBe("paragraph");
    expect(reloaded.getText()).toContain("- item");
  });

  it("keeps link destinations with spaces and titles with quotes", () => {
    expect(roundTrip("[guide](<my guide.md>)")).toBe("[guide](<my guide.md>)");
    const titled = '[t](x.md "say \\"hi\\"")';
    expect(roundTrip(titled)).toBe(titled);
    expect(load(titled).getJSON().content?.[0].content?.[0].marks?.[0].attrs).toMatchObject({
      href: "x.md",
      title: 'say "hi"',
    });
  });

  it("keeps an ordered list that starts at 0", () => {
    const editor = load("0. zero\n1. one");
    expect(editor.getJSON().content?.[0].attrs?.start).toBe(0);
    expect(normalize(editor.getMarkdown())).toBe("0. zero\n1. one");
  });
});

describe("helpers", () => {
  it("picks a fence longer than any backtick run", () => {
    expect(codeFence("plain")).toBe("```");
    expect(codeFence("```js\n```")).toBe("````");
    expect(codeFence("`````")).toBe("``````");
  });

  it("encodes only characters that would start markup", () => {
    expect(encodeMarkdownEntities("a -> b & c < 2")).toBe("a -> b & c < 2");
    expect(encodeMarkdownEntities("&amp; <b> x>y\n> quote")).toBe("&amp;amp; &lt;b> x>y\n&gt; quote");
    expect(encodeMarkdownEntities("> mid\n> next", false)).toBe("> mid\n&gt; next");
  });

  it("keeps stock escaping when the probe cannot tell code from text", () => {
    const stock: Encoder = (text) => text;
    const manager = { encodeTextForMarkdown: stock, escapeMarkdownSyntax: (text: string) => text.replace(/\*/g, "\\*") };
    tidyEntityEscaping(manager as unknown as MarkdownManager);
    const node = { type: "text", text: "*x* - y" };
    expect(manager.encodeTextForMarkdown("*x* - y", node, { type: "paragraph", content: [node] })).toBe("*x* - y");
  });

  it("skips escaping in code from the code types alone", () => {
    const escape: Encoder = (text) => text.replace(/\*/g, "\\*");
    const manager = { codeTypes: new Set(["code"]), encodeTextForMarkdown: escape, escapeMarkdownSyntax: escape };
    tidyEntityEscaping(manager as unknown as MarkdownManager);
    const code = { type: "text", text: "*a*", marks: [{ type: "code" }] };
    expect(manager.encodeTextForMarkdown("*a*", code, { type: "paragraph", content: [code] })).toBe("*a*");
    const plain = { type: "text", text: "*a*" };
    expect(manager.encodeTextForMarkdown("*a*", plain, { type: "paragraph", content: [plain] })).toBe("\\*a\\*");
  });
});

describe("RichMarkdownEditor", () => {
  let container: HTMLDivElement;
  let root: Root;

  beforeEach(() => {
    container = document.createElement("div");
    document.body.appendChild(container);
    root = createRoot(container);
  });

  afterEach(() => {
    act(() => root.unmount());
    container.remove();
  });

  function render(props: Partial<Parameters<typeof RichMarkdownEditor>[0]> & { value: string; onChange: (md: string) => void }) {
    act(() => root.render(<RichMarkdownEditor {...props} />));
  }

  function editorOf(): Editor {
    const dom = container.querySelector(".ProseMirror") as (HTMLElement & { editor?: Editor }) | null;
    if (!dom?.editor) throw new Error("editor not mounted");
    return dom.editor;
  }

  it("leaves the shared parser's tokenizers unchanged after opening several editors", () => {
    const tokenizerCounts = () => {
      const extensions = marked.defaults.extensions;
      return [
        extensions?.inline?.length,
        extensions?.block?.length,
        extensions?.startInline?.length,
        extensions?.startBlock?.length,
      ];
    };
    const initial = tokenizerCounts();

    for (let index = 0; index < 3; index += 1) {
      render({ value: "# Title\n\n- [x] Item", onChange: vi.fn() });
      expect(container.querySelector("h1")?.textContent).toBe("Title");
      act(() => root.render(null));
    }

    expect(tokenizerCounts()).toEqual(initial);
  });

  it("does not emit on mount or when value changes from outside", () => {
    const onChange = vi.fn();
    render({ value: "# Hello\n\nWorld", onChange });
    expect(container.querySelector("h1")?.textContent).toBe("Hello");

    render({ value: "## Replaced\n\n- [x] item", onChange });
    expect(container.querySelector("h2")?.textContent).toBe("Replaced");
    expect(container.querySelector("h1")).toBeNull();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("emits the serialized markdown after an edit, and ignores the echo", () => {
    const onChange = vi.fn();
    render({ value: "Hello", onChange });
    const editor = editorOf();

    act(() => {
      editor.commands.insertContentAt(editor.state.doc.content.size - 1, [
        { type: "text", text: " " },
        { type: "text", text: "world", marks: [{ type: "bold" }] },
      ]);
    });
    expect(onChange).toHaveBeenCalledTimes(1);
    const emitted = onChange.mock.calls[0][0] as string;
    expect(emitted.trim()).toBe("Hello **world**");

    const before = editor.state.doc;
    render({ value: emitted, onChange });
    expect(editor.state.doc).toBe(before);
    expect(onChange).toHaveBeenCalledTimes(1);
  });

  it("ignores an echo with blank lines added at either end and keeps undo history", () => {
    const onChange = vi.fn();
    render({ value: "Hello", onChange });
    const editor = editorOf();
    act(() => {
      editor.commands.insertContentAt(editor.state.doc.content.size - 1, " world");
    });
    const emitted = onChange.mock.calls[0][0] as string;
    const before = editor.state.doc;

    render({ value: `${emitted}\n`, onChange });
    render({ value: `\n${emitted}\n\n`, onChange });
    expect(editor.state.doc).toBe(before);
    expect(editor.can().undo()).toBe(true);

    act(() => {
      editor.commands.undo();
    });
    expect(editor.getText()).toBe("Hello");
  });

  function appendText(editor: Editor, text: string, suffix: string) {
    let end = -1;
    editor.state.doc.descendants((node, pos) => {
      if (node.isText && node.text === text) end = pos + node.nodeSize;
    });
    act(() => {
      editor.commands.insertContentAt(end, suffix);
    });
  }

  it("keeps the source text of blocks that were not edited", () => {
    const onChange = vi.fn();
    const source = "Title\n=====\n\n* one\n* two\n\nSome __bold__ text.\n\n|a|b|\n|-|:-:|\n|1|2|\n";
    render({ value: source, onChange });
    appendText(editorOf(), "Some ", "more ");
    expect(onChange).toHaveBeenCalledTimes(1);
    // The edited paragraph is rewritten; everything else is byte for byte.
    expect(onChange.mock.calls[0][0]).toBe(source.replace("Some __bold__", "Some more **bold**"));
  });

  it("maps a value set from outside before the next edit", () => {
    const onChange = vi.fn();
    render({ value: "First\n", onChange });
    render({ value: "Other\n-----\n\n* kept\n\nEdit me\n", onChange });
    appendText(editorOf(), "Edit me", "!");
    expect(onChange.mock.calls[0][0]).toBe("Other\n-----\n\n* kept\n\nEdit me!\n");
  });

  it("emits a body that starts with a table without a leading newline", () => {
    const onChange = vi.fn();
    render({ value: "| A | B |\n| --- | --- |\n| 1 | 2 |\n", onChange });
    const editor = editorOf();
    let cell = -1;
    editor.state.doc.descendants((node, pos) => {
      if (cell < 0 && node.isText && node.text === "1") cell = pos;
    });
    act(() => {
      editor.commands.insertContentAt(cell + 1, "0");
    });
    const emitted = onChange.mock.calls[0][0] as string;
    expect(emitted.startsWith("|")).toBe(true);
    expect(emitted).toContain("| 10");
  });

  it("does not emit when a plugin appends the trailing paragraph on a click", () => {
    const onChange = vi.fn();
    render({ value: "- a\n- b", onChange });
    const editor = editorOf();
    act(() => {
      editor.commands.setTextSelection(3);
    });
    expect(editor.state.doc.lastChild?.type.name).toBe("paragraph");
    expect(onChange).not.toHaveBeenCalled();
  });

  it("does not emit when opening or clicking reformattable markdown without editing", () => {
    const onChange = vi.fn();
    render({ value: "* __bold__ item\n* second", onChange });
    const editor = editorOf();
    act(() => {
      editor.commands.setTextSelection(3);
    });
    expect(onChange).not.toHaveBeenCalled();
  });

  it("opens relative links on click when read-only and on Ctrl+click when editable", () => {
    const onRelativeLink = vi.fn();
    render({ value: "[ref](./references/a.md)", onChange: () => {}, onRelativeLink, readOnly: true });
    const anchor = container.querySelector("a")!;
    act(() => {
      anchor.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    });
    expect(onRelativeLink).toHaveBeenCalledWith("references/a.md");

    onRelativeLink.mockClear();
    render({ value: "[ref](./references/a.md)", onChange: () => {}, onRelativeLink, readOnly: false });
    const editableAnchor = container.querySelector("a")!;
    act(() => {
      editableAnchor.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    });
    expect(onRelativeLink).not.toHaveBeenCalled();
    act(() => {
      editableAnchor.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ctrlKey: true }));
    });
    expect(onRelativeLink).toHaveBeenCalledWith("references/a.md");
  });

  it("stops links from navigating, even when read-only", () => {
    render({ value: "[site](https://example.com)", onChange: () => {}, readOnly: true });
    const anchor = container.querySelector("a")!;
    const event = new MouseEvent("click", { bubbles: true, cancelable: true });
    act(() => {
      anchor.dispatchEvent(event);
    });
    expect(event.defaultPrevented).toBe(true);
  });

  it("does not put external replacements on the undo stack", () => {
    const onChange = vi.fn();
    render({ value: "First", onChange });
    render({ value: "Second", onChange });
    expect(editorOf().can().undo()).toBe(false);
  });

  it("calls onSave on Ctrl+S and prevents the default", () => {
    const onSave = vi.fn();
    render({ value: "Text", onChange: () => {}, onSave });
    const event = new KeyboardEvent("keydown", { key: "s", ctrlKey: true, bubbles: true, cancelable: true });
    act(() => {
      container.querySelector(".ProseMirror")!.dispatchEvent(event);
    });
    expect(onSave).toHaveBeenCalledTimes(1);
    expect(event.defaultPrevented).toBe(true);
  });

  it("reflects the selection in toolbar active states", () => {
    render({ value: "**bold** plain", onChange: () => {} });
    const editor = editorOf();
    const boldButton = container.querySelector('button[aria-label="richEditor.bold"]')!;
    act(() => {
      editor.commands.setTextSelection(2);
    });
    expect(boldButton.getAttribute("aria-pressed")).toBe("true");
    act(() => {
      editor.commands.setTextSelection(editor.state.doc.content.size - 1);
    });
    expect(boldButton.getAttribute("aria-pressed")).toBe("false");
  });

  it("toggles bold from the toolbar and emits", () => {
    const onChange = vi.fn();
    render({ value: "word", onChange });
    const editor = editorOf();
    act(() => {
      editor.commands.setTextSelection({ from: 1, to: 5 });
    });
    act(() => {
      (container.querySelector('button[aria-label="richEditor.bold"]') as HTMLButtonElement).click();
    });
    expect(onChange).toHaveBeenLastCalledWith("**word**");
  });

  it("applies a link from the inline popover", () => {
    const onChange = vi.fn();
    render({ value: "docs", onChange });
    const editor = editorOf();
    act(() => {
      editor.commands.setTextSelection({ from: 1, to: 5 });
    });
    act(() => {
      (container.querySelector('button[aria-label="richEditor.link"]') as HTMLButtonElement).click();
    });
    const input = container.querySelector('input[type="url"]') as HTMLInputElement;
    expect(input).not.toBeNull();
    act(() => {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
      setter.call(input, "https://example.com");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    act(() => {
      input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    });
    expect(onChange).toHaveBeenLastCalledWith("[docs](https://example.com)");
    expect(container.querySelector('input[type="url"]')).toBeNull();
  });

  it("disables editing and the toolbar when read-only", () => {
    render({ value: "Text", onChange: () => {}, readOnly: true });
    expect(editorOf().isEditable).toBe(false);
    expect((container.querySelector('button[aria-label="richEditor.bold"]') as HTMLButtonElement).disabled).toBe(true);
    render({ value: "Text", onChange: () => {}, readOnly: false });
    expect(editorOf().isEditable).toBe(true);
  });
});
