// @vitest-environment jsdom
import { act, StrictMode, useLayoutEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { saveDrafts, useDocumentDraft, type DocumentDraft, type DocumentSaveFn } from "./useDocumentDraft";

let container: HTMLDivElement;
let root: Root;
const current: { draft?: DocumentDraft } = {};
const draftOf = () => current.draft!;

function Harness(props: { content: string; save?: DocumentSaveFn; documentKey?: string; saveOnClose?: boolean }) {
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

  it("saves an open draft for its key prefix and reports none failed", async () => {
    const save = savingFn();
    await render({ content: "a\r\n", save, documentKey: "lib:one:SKILL.md" });
    await act(async () => draftOf().setText("b\n"));
    let failed: string[] = [];
    await act(async () => {
      failed = await saveDrafts("lib:one:");
    });
    expect(failed).toEqual([]);
    expect(save).toHaveBeenCalledWith("a\r\n", "b\r\n");
    expect(draftOf().dirty).toBe(false);
  });

  it("leaves drafts under other prefixes alone", async () => {
    const save = savingFn();
    await render({ content: "a", save, documentKey: "lib:two:SKILL.md" });
    await act(async () => draftOf().setText("b"));
    await act(async () => {
      await saveDrafts("lib:twenty:");
    });
    expect(save).not.toHaveBeenCalled();
  });

  it("reports an open draft in conflict as not saved", async () => {
    const save = savingFn();
    await render({ content: "a", save, documentKey: "lib:three:SKILL.md" });
    await act(async () => draftOf().setText("mine"));
    await render({ content: "theirs", save, documentKey: "lib:three:SKILL.md" });
    expect(draftOf().conflict).toBe("theirs");
    let failed: string[] = [];
    await act(async () => {
      failed = await saveDrafts("lib:three:");
    });
    expect(failed).toEqual(["lib:three:SKILL.md"]);
    expect(save).not.toHaveBeenCalled();
  });

  it("saves a closed draft in its original line endings and clears it", async () => {
    const save = savingFn();
    await render({ content: "x\r\n", save, documentKey: "lib:four:notes.md" });
    await act(async () => draftOf().setText("y\n"));
    await act(async () => root.unmount());
    let failed: string[] = [];
    await act(async () => {
      failed = await saveDrafts("lib:four:");
    });
    expect(failed).toEqual([]);
    expect(save).toHaveBeenCalledWith("x\r\n", "y\r\n");
    root = createRoot(container);
    await render({ content: "y\r\n", save, documentKey: "lib:four:notes.md" });
    expect(draftOf().restoredFromStash).toBe(false);
  });

  it("keeps a closed draft whose save fails", async () => {
    const failing = vi.fn<DocumentSaveFn>(async () => {
      throw new Error("read-only");
    });
    await render({ content: "x", save: failing, documentKey: "lib:five:SKILL.md" });
    await act(async () => draftOf().setText("y"));
    await act(async () => root.unmount());
    let failed: string[] = [];
    await act(async () => {
      failed = await saveDrafts("lib:five:");
    });
    expect(failed).toEqual(["lib:five:SKILL.md"]);
    root = createRoot(container);
    await render({ content: "x", save: failing, documentKey: "lib:five:SKILL.md" });
    expect(draftOf().text).toBe("y");
  });

  it("writes pending edits on close when asked to", async () => {
    const save = savingFn();
    await render({ content: "x", save, documentKey: "save-on-close", saveOnClose: true });
    await act(async () => draftOf().setText("y"));
    await act(async () => root.unmount());
    expect(save).toHaveBeenCalledWith("x", "y");
    root = createRoot(container);
    await render({ content: "y", save, documentKey: "save-on-close", saveOnClose: true });
    expect(draftOf().restoredFromStash).toBe(false);
    expect(draftOf().text).toBe("y");
  });

  it("restores the draft when the save on close fails", async () => {
    const failing = vi.fn<DocumentSaveFn>(async () => {
      throw new Error("read-only");
    });
    await render({ content: "x", save: failing, documentKey: "save-on-close-fails", saveOnClose: true });
    await act(async () => draftOf().setText("y"));
    await act(async () => root.unmount());
    expect(failing).toHaveBeenCalledTimes(1);
    root = createRoot(container);
    await render({ content: "x", save: failing, documentKey: "save-on-close-fails", saveOnClose: true });
    expect(draftOf().text).toBe("y");
    expect(draftOf().restoredFromStash).toBe(true);
  });

  it("never auto-saves a restored draft over the newer file it conflicts with", async () => {
    const save = savingFn();
    const key = "lib:six:SKILL.md";
    await render({ content: "base", save, documentKey: key });
    await act(async () => draftOf().setText("mine"));
    await act(async () => root.unmount());

    // Reopened after an outside change, then closed again unresolved.
    root = createRoot(container);
    await render({ content: "theirs", save, documentKey: key });
    expect(draftOf().conflict).toBe("theirs");
    await act(async () => root.unmount());

    let failed: string[] = [];
    await act(async () => {
      failed = await saveDrafts("lib:six:");
    });
    expect(failed).toEqual([key]);
    expect(save).not.toHaveBeenCalled();

    root = createRoot(container);
    await render({ content: "theirs", save, documentKey: key });
    expect(draftOf().text).toBe("mine");
    expect(draftOf().conflict).toBe("theirs");
  });

  it("waits for the save started on close instead of writing the file twice", async () => {
    const key = "lib:seven:notes.md";
    let finish!: () => void;
    const save = vi.fn<DocumentSaveFn>((_expected, contents) => new Promise((resolve) => {
      finish = () => resolve({ status: "saved", contents });
    }));
    await render({ content: "x", save, documentKey: key, saveOnClose: true });
    await act(async () => draftOf().setText("y"));
    await act(async () => root.unmount());
    expect(save).toHaveBeenCalledTimes(1);

    let failed: string[] | null = null;
    let batch!: Promise<void>;
    await act(async () => {
      batch = saveDrafts("lib:seven:").then((result) => { failed = result; });
    });
    expect(failed).toBeNull();
    await act(async () => {
      finish();
      await batch;
    });
    expect(failed).toEqual([]);
    expect(save).toHaveBeenCalledTimes(1);
  });

  it("saves edits made in the open document while a closed one was saving", async () => {
    let finishClosed!: () => void;
    const closedSave = vi.fn<DocumentSaveFn>((_expected, contents) => new Promise((resolve) => {
      finishClosed = () => resolve({ status: "saved", contents });
    }));
    await render({ content: "a", save: closedSave, documentKey: "lib:eight:notes.md" });
    await act(async () => draftOf().setText("a2"));
    await act(async () => root.unmount());

    const openSave = savingFn();
    root = createRoot(container);
    await render({ content: "b", save: openSave, documentKey: "lib:eight:SKILL.md" });

    let batch!: Promise<string[]>;
    await act(async () => {
      batch = saveDrafts("lib:eight:");
    });
    await act(async () => draftOf().setText("b2"));
    let failed: string[] = [];
    await act(async () => {
      finishClosed();
      failed = await batch;
    });
    expect(failed).toEqual([]);
    expect(closedSave).toHaveBeenCalledWith("a", "a2");
    expect(openSave).toHaveBeenCalledWith("b", "b2");
    expect(draftOf().dirty).toBe(false);
  });
});
