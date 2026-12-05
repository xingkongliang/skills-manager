// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { EditorView } from "@codemirror/view";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { MarkdownWorkbench } from "./MarkdownWorkbench";
import { setMarkdownPreferences } from "../../hooks/useMarkdownPreferences";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

beforeAll(async () => {
  // ProseMirror needs geometry methods that jsdom does not provide.
  const rect = { x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0, toJSON: () => ({}) };
  const rects = () => Object.assign([rect], { item: () => rect }) as unknown as DOMRectList;
  Range.prototype.getClientRects = rects;
  Range.prototype.getBoundingClientRect = () => rect as DOMRect;
  Element.prototype.getClientRects = rects;
  Element.prototype.scrollIntoView = () => {};
  document.elementFromPoint = () => null;
  // Preload lazy editor chunks so React.lazy resolves immediately in tests.
  await import("./RichMarkdownEditor");
  await import("./SourceEditor");
});

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  setMarkdownPreferences({ viewMode: "editor", panelCollapsed: false });
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});

const tabs = () => [...container.querySelectorAll('[role="tab"]')].map((tab) => tab.textContent);
const clickTab = async (label: string) => {
  const target = [...container.querySelectorAll<HTMLButtonElement>('[role="tab"]')].find((t) => t.textContent === label);
  expect(target, label).toBeDefined();
  await act(async () => target!.click());
};

async function waitForSelector(selector: string) {
  await vi.waitFor(() => {
    expect(container.querySelector(selector)).not.toBeNull();
  });
}

describe("MarkdownWorkbench", () => {
  it("shows Editor, Source, and Changes for an editable Markdown document without comparison", async () => {
    const save = vi.fn(async (_expected: string, contents: string) => ({ status: "saved" as const, contents }));
    await act(async () =>
      root.render(<MarkdownWorkbench documentKey="wb-1" content={"---\nname: demo\n---\n\n# Title\n"} save={save} />)
    );
    await waitForSelector(".ProseMirror");
    expect(tabs()).toEqual([
      "markdown.modes.editor",
      "markdown.modes.source",
      "markdown.modes.changes",
    ]);
    expect(container.querySelector(".ProseMirror h1")?.textContent).toBe("Title");
    expect(container.querySelector(".ProseMirror")?.getAttribute("contenteditable")).toBe("true");
    expect(container.textContent).not.toContain("markdown.readOnly");
  });

  it("shows Editor, Source, Changes, and Diff in order when a comparison document is provided", async () => {
    const save = vi.fn(async (_expected: string, contents: string) => ({ status: "saved" as const, contents }));
    const onActiveChange = vi.fn();
    await act(async () =>
      root.render(
        <MarkdownWorkbench
          documentKey="wb-diff"
          content={"# Local\n"}
          save={save}
          comparison={{
            label: "vs Library",
            otherLabel: "Library copy",
            currentLabel: "This copy",
            content: "# Library\n",
            onActiveChange,
          }}
        />
      )
    );
    await waitForSelector(".ProseMirror");
    expect(tabs()).toEqual([
      "markdown.modes.editor",
      "markdown.modes.source",
      "markdown.modes.changes",
      "vs Library",
    ]);
    expect(onActiveChange).toHaveBeenLastCalledWith(false);

    await clickTab("vs Library");
    expect(onActiveChange).toHaveBeenLastCalledWith(true);
    expect(container.textContent).toContain("Library copy");
    expect(container.textContent).toContain("This copy");
  });

  it("limits a read-only Markdown document to Editor (non-editable) and Source", async () => {
    await act(async () =>
      root.render(
        <MarkdownWorkbench documentKey="wb-2" content="# Title\n" readOnlyReason="Linked outside" />
      )
    );
    await waitForSelector(".ProseMirror");
    expect(tabs()).toEqual(["markdown.modes.editor", "markdown.modes.source"]);
    expect(container.querySelector(".ProseMirror")?.getAttribute("contenteditable")).toBe("false");
    expect(container.textContent).toContain("markdown.readOnly");
    expect(container.textContent).toContain("Linked outside");
  });

  it("keeps Diff available on a read-only Markdown document that has a comparison", async () => {
    await act(async () =>
      root.render(
        <MarkdownWorkbench
          documentKey="wb-ro-diff"
          content="# Title\n"
          readOnlyReason="Linked outside"
          comparison={{
            label: "vs Library",
            otherLabel: "Library copy",
            content: "# Other\n",
          }}
        />
      )
    );
    await waitForSelector(".ProseMirror");
    expect(tabs()).toEqual(["markdown.modes.editor", "markdown.modes.source", "vs Library"]);
  });

  it("limits non-Markdown files to Source and Changes when editable, and Source when read-only", async () => {
    const save = vi.fn(async (_expected: string, contents: string) => ({ status: "saved" as const, contents }));
    await act(async () =>
      root.render(
        <MarkdownWorkbench
          documentKey="wb-sh"
          filename="scripts/run.sh"
          content="echo hi\n"
          save={save}
          comparison={{ label: "vs Library", otherLabel: "Library copy", content: "echo old\n" }}
        />
      )
    );
    await waitForSelector(".cm-editor");
    expect(tabs()).toEqual(["markdown.modes.source", "markdown.modes.changes"]);

    await act(async () =>
      root.render(<MarkdownWorkbench documentKey="wb-sh-ro" filename="scripts/run.sh" content="echo hi\n" />)
    );
    await waitForSelector(".cm-editor");
    expect(tabs()).toEqual(["markdown.modes.source"]);
  });

  it("never marks dirty or saves when opening reformattable Markdown in Editor mode", async () => {
    const save = vi.fn(async (_expected: string, contents: string) => ({ status: "saved" as const, contents }));
    await act(async () =>
      root.render(
        <MarkdownWorkbench
          documentKey="wb-reformat"
          content={"---\nname: demo\n---\n\n* __bold__ item\n* second\n"}
          save={save}
        />
      )
    );
    await waitForSelector(".ProseMirror");

    vi.useFakeTimers();
    try {
      await act(async () => {
        vi.advanceTimersByTime(1500);
      });
      expect(save).not.toHaveBeenCalled();
      expect(container.textContent).not.toContain("markdown.save.unsaved");
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows Save and Discard controls and disables them when the document is clean", async () => {
    const save = vi.fn(async (_expected: string, contents: string) => ({ status: "saved" as const, contents }));
    await act(async () =>
      root.render(<MarkdownWorkbench documentKey="wb-discard" content={"---\nname: demo\n---\n\n# Title\n"} save={save} />)
    );
    await waitForSelector(".ProseMirror");

    const discardBtn = container.querySelector<HTMLButtonElement>('button[aria-label="markdown.save.discard"]');
    const saveBtn = container.querySelector<HTMLButtonElement>('button[title="markdown.save.shortcut"]');
    expect(discardBtn?.disabled).toBe(true);
    expect(saveBtn?.disabled).toBe(true);
    expect(container.textContent).not.toContain("markdown.editor.reformatNote");
    expect(container.querySelector('input[type="checkbox"]')).toBeNull();
  });

  it("discards unsaved edits from the Changes tab and keeps the last save", async () => {
    const save = vi.fn(async (_expected: string, contents: string) => ({ status: "saved" as const, contents }));
    await act(async () => root.render(
      <MarkdownWorkbench documentKey="wb-changes-discard" filename="notes.txt" content="Original" save={save} />
    ));
    await waitForSelector(".cm-editor");
    const source = () => EditorView.findFromDOM(container.querySelector<HTMLElement>(".cm-editor")!)!;
    const edit = async (insert: string) => {
      const view = source();
      await act(async () => view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert } }));
    };

    await edit("Saved edit");
    const saveButton = container.querySelector<HTMLButtonElement>('button[title="markdown.save.shortcut"]')!;
    await act(async () => saveButton.click());
    await edit("Unsaved edit");
    await clickTab("markdown.modes.changes");

    const discard = [...container.querySelectorAll("button")].find(
      (button) => button.textContent === "markdown.save.discard"
    )!;
    expect(discard.disabled).toBe(false);
    await act(async () => discard.click());
    expect(discard.disabled).toBe(true);
    expect(save).toHaveBeenCalledExactlyOnceWith("Original", "Saved edit");

    await clickTab("markdown.modes.source");
    await waitForSelector(".cm-editor");
    expect(source().state.doc.toString()).toBe("Saved edit");
  });

  it("edits frontmatter properties through the draft and shows the name-changed warning", async () => {
    const save = vi.fn(async (_expected: string, contents: string) => ({ status: "saved" as const, contents }));
    await act(async () =>
      root.render(
        <MarkdownWorkbench
          documentKey="wb-props"
          filename="SKILL.md"
          content={"---\nname: demo\ndescription: Original\n---\n\n# Title\n"}
          save={save}
        />
      )
    );
    await waitForSelector(".ProseMirror");

    const toggle = [...container.querySelectorAll<HTMLButtonElement>("button")].find((b) =>
      b.textContent?.includes("markdown.properties.title")
    )!;
    await act(async () => toggle.click());

    const nameTextarea = container.querySelector<HTMLTextAreaElement>('textarea[aria-label="markdown.properties.valueLabel"]')!;
    expect(nameTextarea.value).toBe("demo");

    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!;
      setter.call(nameTextarea, "renamed");
      nameTextarea.dispatchEvent(new Event("input", { bubbles: true }));
    });

    expect(container.textContent).toContain("markdown.nameChanged.renamed");
    const discardBtn = container.querySelector<HTMLButtonElement>('button[aria-label="markdown.save.discard"]')!;
    expect(discardBtn.disabled).toBe(false);
    const saveBtn = container.querySelector<HTMLButtonElement>('button[title="markdown.save.shortcut"]')!;
    expect(saveBtn.disabled).toBe(false);
    expect(save).not.toHaveBeenCalled();
    await act(async () => saveBtn.click());
    expect(save).toHaveBeenCalledTimes(1);
    expect(save.mock.calls[0][1]).toContain("name: renamed");
    expect(saveBtn.disabled).toBe(true);
    expect(container.querySelector('[role="status"]')?.textContent).toBe("");
  });
});
