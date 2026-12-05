// @vitest-environment jsdom
import { act, StrictMode, useLayoutEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useDocumentDraft, type DocumentDraft, type DocumentSaveFn } from "./useDocumentDraft";

let container: HTMLDivElement;
let root: Root;
const current: { draft?: DocumentDraft } = {};
const draftOf = () => current.draft!;

function Harness(props: { content: string; save?: DocumentSaveFn; documentKey?: string }) {
  const value = useDocumentDraft({ documentKey: props.documentKey ?? `doc-${testIndex}`, ...props });
  useLayoutEffect(() => {
    current.draft = value;
  });
  return null;
}

async function render(props: Parameters<typeof Harness>[0]) {
  await act(async () => root.render(<StrictMode><Harness {...props} /></StrictMode>));
}

// Use a new key per test because closed drafts persist for the session.
let testIndex = 0;

beforeEach(() => {
  testIndex += 1;
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.useFakeTimers();
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const savingFn = () =>
  vi.fn<DocumentSaveFn>(async (_expected, contents) => ({ status: "saved", contents }));

describe("useDocumentDraft", () => {
  it("waits for an explicit save and preserves the file's line endings", async () => {
    const save = savingFn();
    await render({ content: "a\r\nb\r\n", save });
    expect(draftOf().text).toBe("a\nb\n");

    await act(async () => draftOf().setText("a\nb\nc\n"));
    expect(draftOf().dirty).toBe(true);
    expect(save).not.toHaveBeenCalled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(save).not.toHaveBeenCalled();
    await act(async () => draftOf().saveNow());
    expect(save).toHaveBeenCalledWith("a\r\nb\r\n", "a\r\nb\r\nc\r\n");
    expect(draftOf().dirty).toBe(false);
    expect(draftOf().status).toBe("saved");
  });

  it("writes the text from each save request and keeps later edits in the draft", async () => {
    const save = savingFn();
    let finishSave!: () => void;
    save.mockImplementationOnce((_expected, contents) => new Promise((resolve) => {
      finishSave = () => resolve({ status: "saved", contents });
    }));
    await render({ content: "x", save });
    await act(async () => {
      draftOf().setText("first");
      draftOf().saveNow();
      draftOf().setText("second");
      draftOf().saveNow();
      draftOf().setText("third");
    });
    expect(save).toHaveBeenCalledTimes(1);
    await act(async () => finishSave());
    expect(save.mock.calls).toEqual([["x", "first"], ["first", "second"]]);
    expect(draftOf().text).toBe("third");
    expect(draftOf().dirty).toBe(true);
  });

  it("keeps the editor when the refetch returns what was just saved", async () => {
    const save = savingFn();
    await render({ content: "x", save });
    await act(async () => draftOf().setText("y"));
    await act(async () => draftOf().saveNow());
    await act(async () => draftOf().setText("yz"));
    await render({ content: "y", save });
    expect(draftOf().text).toBe("yz");
    expect(draftOf().conflict).toBeNull();
  });

  it("takes an outside change when there are no unsaved edits", async () => {
    await render({ content: "x", save: savingFn() });
    await render({ content: "outside", save: savingFn() });
    expect(draftOf().text).toBe("outside");
    expect(draftOf().dirty).toBe(false);
  });

  it("raises a conflict when the file changes under unsaved edits", async () => {
    const save = savingFn();
    await render({ content: "x", save });
    await act(async () => draftOf().setText("mine"));
    await render({ content: "theirs", save });
    expect(draftOf().conflict).toBe("theirs");
    expect(draftOf().text).toBe("mine");

    await act(async () => draftOf().overwrite());
    expect(save).toHaveBeenLastCalledWith("theirs", "mine");
    expect(draftOf().conflict).toBeNull();
  });

  it("clears the conflict status when overwrite finds the draft already matches disk", async () => {
    const save = vi.fn<DocumentSaveFn>(async () => ({ status: "conflict", current: "mine" }));
    await render({ content: "x", save });
    await act(async () => draftOf().setText("mine"));
    await act(async () => draftOf().saveNow());
    expect(draftOf().status).toBe("conflict");

    await act(async () => draftOf().overwrite());
    expect(save).toHaveBeenCalledTimes(1);
    expect(draftOf().conflict).toBeNull();
    expect(draftOf().status).toBe("idle");
    expect(draftOf().dirty).toBe(false);
  });

  it("reports a conflict found by the backend and can reload the disk version", async () => {
    const save = vi.fn<DocumentSaveFn>(async () => ({ status: "conflict", current: "disk" }));
    await render({ content: "x", save });
    await act(async () => draftOf().setText("mine"));
    await act(async () => draftOf().saveNow());
    expect(draftOf().status).toBe("conflict");
    await act(async () => draftOf().reloadFromDisk());
    expect(draftOf().text).toBe("disk");
    expect(draftOf().dirty).toBe(false);
  });

  it("restores edits made during a save when the document closes before the save finishes", async () => {
    const save = savingFn();
    let finishSave!: () => void;
    save.mockImplementationOnce((_expected, contents) => new Promise((resolve) => {
      finishSave = () => resolve({ status: "saved", contents });
    }));
    await render({ content: "x", save, documentKey: "closing-during-save" });
    await act(async () => {
      draftOf().setText("edit");
      draftOf().saveNow();
      draftOf().setText("x");
    });
    await act(async () => root.unmount());
    await act(async () => finishSave());
    expect(save.mock.calls).toEqual([["x", "edit"]]);
    root = createRoot(container);
    await render({ content: "edit", save, documentKey: "closing-during-save" });
    expect(draftOf().text).toBe("x");
    expect(draftOf().restoredFromStash).toBe(true);
    expect(draftOf().conflict).toBeNull();
  });

  it("restores a closed draft as a conflict when the file changed since", async () => {
    await render({ content: "x", save: savingFn(), documentKey: "stale-stash" });
    await act(async () => draftOf().setText("mine"));
    await act(async () => root.unmount());
    root = createRoot(container);
    await render({ content: "theirs", save: savingFn(), documentKey: "stale-stash" });
    expect(draftOf().text).toBe("mine");
    expect(draftOf().conflict).toBe("theirs");
  });

  it("waits for another explicit save after a failure", async () => {
    const failing = vi.fn<DocumentSaveFn>(async () => {
      throw new Error("read-only");
    });
    await render({ content: "x", save: failing });
    await act(async () => draftOf().setText("y"));
    await act(async () => draftOf().saveNow());
    expect(draftOf().status).toBe("error");
    await act(async () => draftOf().setText("z"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(failing).toHaveBeenCalledTimes(1);
    await act(async () => draftOf().saveNow());
    expect(failing.mock.calls).toEqual([["x", "y"], ["x", "z"]]);
  });

  it("restores the draft on reopen without writing the file on close", async () => {
    const save = savingFn();
    await render({ content: "x", save, documentKey: "stash" });
    await act(async () => draftOf().setText("unsaved"));
    await act(async () => root.unmount());
    expect(save).not.toHaveBeenCalled();
    root = createRoot(container);
    await render({ content: "x", save, documentKey: "stash" });
    expect(draftOf().text).toBe("unsaved");
    expect(draftOf().restoredFromStash).toBe(true);
  });
});
