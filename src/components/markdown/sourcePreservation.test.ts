// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { Editor } from "@tiptap/core";
import { createRichExtensions } from "./richMarkdown";
import { mapSource, serializePreservingSource } from "./sourcePreservation";

const SOURCE = [
  "Title",
  "=====",
  "",
  "* one",
  "* two",
  "",
  "Some __bold__ and *em* text",
  "wrapped on a second line.",
  "",
  "",
  "1) first",
  "2) second",
  "",
  "| a | b |",
  "|---|:-:|",
  "| 1 | 2 |",
  "",
  "~~~js",
  "x()",
  "~~~",
  "",
  "Last paragraph.",
  "",
].join("\n");

let editor: Editor | null = null;

afterEach(() => {
  editor?.destroy();
  editor = null;
});

function load(source: string) {
  editor = new Editor({ extensions: createRichExtensions(), content: source, contentType: "markdown" });
  const map = mapSource(editor, source);
  return { editor, map };
}

function appendTo(current: Editor, text: string, suffix: string) {
  let end = -1;
  current.state.doc.descendants((node, pos) => {
    if (node.isText && node.text === text) end = pos + node.nodeSize;
  });
  expect(end).toBeGreaterThan(-1);
  current.view.dispatch(current.state.tr.insertText(suffix, end));
}

describe("source preservation", () => {
  it("returns the source unchanged when nothing was edited", () => {
    const { editor: current, map } = load(SOURCE);
    expect(map).not.toBeNull();
    expect(serializePreservingSource(current, map!)).toBe(SOURCE);
  });

  it("rewrites only the edited block", () => {
    const { editor: current, map } = load(SOURCE);
    appendTo(current, "Last paragraph.", " More.");
    expect(serializePreservingSource(current, map!)).toBe(SOURCE.replace("Last paragraph.", "Last paragraph. More."));
  });

  it("keeps the spacing around an edited block in the middle", () => {
    const { editor: current, map } = load(SOURCE);
    appendTo(current, "second", "!");
    const out = serializePreservingSource(current, map!);
    expect(out).toContain("Title\n=====\n\n* one\n* two\n\nSome __bold__ and *em* text\nwrapped on a second line.\n\n\n");
    expect(out).toContain("| a | b |\n|---|:-:|\n| 1 | 2 |\n\n~~~js\nx()\n~~~\n\nLast paragraph.\n");
    expect(out).toContain("2. second!");
  });

  it("keeps blocks around a deleted block", () => {
    const { editor: current, map } = load("* one\n\nmiddle\n\n__end__\n");
    let from = -1;
    let to = -1;
    current.state.doc.forEach((node, offset) => {
      if (node.textContent === "middle") {
        from = offset;
        to = offset + node.nodeSize;
      }
    });
    current.view.dispatch(current.state.tr.delete(from, to));
    expect(serializePreservingSource(current, map!)).toBe("* one\n\n__end__\n");
  });

  it("returns the source unchanged after an edit is undone", () => {
    const { editor: current, map } = load(SOURCE);
    appendTo(current, "Title", " edited");
    appendTo(current, "second", "!");
    while (current.can().undo()) current.commands.undo();
    expect(serializePreservingSource(current, map!)).toBe(SOURCE);
  });

  it("writes plain blank lines after one of several is deleted", () => {
    const { editor: current, map } = load("First\n\n\n\n\nSecond\n");
    let from = -1;
    current.state.doc.forEach((node, offset) => {
      if (from === -1 && node.childCount === 0) from = offset;
    });
    current.view.dispatch(current.state.tr.delete(from, from + 2));
    const out = serializePreservingSource(current, map!);
    expect(out).not.toContain("&nbsp;");
    expect(out).not.toContain(String.fromCharCode(0xa0));
    expect(out.startsWith("First\n\n")).toBe(true);
    expect(out.endsWith("\n\nSecond\n")).toBe(true);
  });

  it("ignores the empty paragraph the editor adds after a final list", () => {
    const { editor: current, map } = load("Intro\n\n- one\n- two\n");
    appendTo(current, "two", "!");
    expect(current.state.doc.lastChild?.type.name).toBe("paragraph");
    expect(serializePreservingSource(current, map!)).toBe("Intro\n\n- one\n- two!\n");
  });

  it("keeps a paragraph tight against the list after it", () => {
    const { editor: current, map } = load("Steps:\n* one\n* two\n\nEnd\n");
    expect(map).not.toBeNull();
    appendTo(current, "Steps:", " now");
    expect(serializePreservingSource(current, map!)).toBe("Steps: now\n* one\n* two\n\nEnd\n");
  });

  it("keeps empty paragraphs made from extra blank lines", () => {
    const source = "First\n\n\n\n\nSecond\n";
    const { editor: current, map } = load(source);
    expect(map).not.toBeNull();
    expect(serializePreservingSource(current, map!)).toBe(source);
  });

  it("gives up on reference-style links, which depend on the whole file", () => {
    const { map } = load("See [docs][1].\n\n[1]: https://example.com\n");
    if (map) {
      expect(serializePreservingSource(editor!, map)).toBe("See [docs][1].\n\n[1]: https://example.com\n");
    }
  });
});
