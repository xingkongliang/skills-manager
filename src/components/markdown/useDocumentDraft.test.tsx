// @vitest-environment jsdom
import { act, useLayoutEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useDocumentDraft, type DocumentDraft, type DocumentSaveFn } from "./useDocumentDraft";
import type { MarkdownSaveMode } from "../../hooks/useMarkdownPreferences";

let container: HTMLDivElement;
let root: Root;
const current: { draft?: DocumentDraft } = {};
const draftOf = () => current.draft!;

function Harness(props: { content: string; save?: DocumentSaveFn; saveMode: MarkdownSaveMode; documentKey?: string }) {
  const value = useDocumentDraft({ documentKey: props.documentKey ?? `doc-${testIndex}`, ...props });
  useLayoutEffect(() => {
    current.draft = value;
  });
  return null;
}

async function render(props: Parameters<typeof Harness>[0]) {
  await act(async () => root.render(<Harness {...props} />));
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
  it("autosaves after typing pauses, in the file's own line endings", async () => {
    const save = savingFn();
    await render({ content: "a\r\nb\r\n", save, saveMode: "auto" });
    expect(draftOf().text).toBe("a\nb\n");

    await act(async () => draftOf().setText("a\nb\nc\n"));
    expect(draftOf().dirty).toBe(true);
    expect(save).not.toHaveBeenCalled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(900);
    });
    expect(save).toHaveBeenCalledWith("a\r\nb\r\n", "a\r\nb\r\nc\r\n");
    expect(draftOf().dirty).toBe(false);
    expect(draftOf().status).toBe("saved");
  });

  it("waits for an explicit save in manual mode", async () => {
    const save = savingFn();
    await render({ content: "x", save, saveMode: "manual" });
    await act(async () => draftOf().setText("y"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(save).not.toHaveBeenCalled();
    await act(async () => draftOf().saveNow());
    expect(save).toHaveBeenCalledWith("x", "y");
  });

  it("keeps the editor when the refetch returns what was just saved", async () => {
    const save = savingFn();
    await render({ content: "x", save, saveMode: "manual" });
    await act(async () => draftOf().setText("y"));
    await act(async () => draftOf().saveNow());
    await act(async () => draftOf().setText("yz"));
    await render({ content: "y", save, saveMode: "manual" });
    expect(draftOf().text).toBe("yz");
    expect(draftOf().conflict).toBeNull();
  });

  it("takes an outside change when there are no unsaved edits", async () => {
    await render({ content: "x", save: savingFn(), saveMode: "auto" });
    await render({ content: "outside", save: savingFn(), saveMode: "auto" });
    expect(draftOf().text).toBe("outside");
    expect(draftOf().dirty).toBe(false);
  });

  it("raises a conflict when the file changes under unsaved edits", async () => {
    const save = savingFn();
    await render({ content: "x", save, saveMode: "manual" });
    await act(async () => draftOf().setText("mine"));
    await render({ content: "theirs", save, saveMode: "manual" });
    expect(draftOf().conflict).toBe("theirs");
    expect(draftOf().text).toBe("mine");

    await act(async () => draftOf().overwrite());
    expect(save).toHaveBeenLastCalledWith("theirs", "mine");
    expect(draftOf().conflict).toBeNull();
  });

  it("clears the conflict status when overwrite finds the draft already matches disk", async () => {
    const save = vi.fn<DocumentSaveFn>(async () => ({ status: "conflict", current: "mine" }));
    await render({ content: "x", save, saveMode: "manual" });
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
    await render({ content: "x", save, saveMode: "manual" });
    await act(async () => draftOf().setText("mine"));
    await act(async () => draftOf().saveNow());
    expect(draftOf().status).toBe("conflict");
    await act(async () => draftOf().reloadFromDisk());
    expect(draftOf().text).toBe("disk");
    expect(draftOf().dirty).toBe(false);
  });

  it("keeps the draft when the save made on closing fails, and restores it", async () => {
    const failing = vi.fn<DocumentSaveFn>(async () => {
      throw new Error("read-only");
    });
    await render({ content: "x", save: failing, saveMode: "auto", documentKey: "closing-fails" });
    await act(async () => draftOf().setText("edit"));
    await act(async () => root.unmount());
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(failing).toHaveBeenCalledTimes(1);
    root = createRoot(container);
    await render({ content: "x", save: savingFn(), saveMode: "auto", documentKey: "closing-fails" });
    expect(draftOf().text).toBe("edit");
    expect(draftOf().restoredFromStash).toBe(true);
  });

  it("restores a closed draft as a conflict when the file changed since", async () => {
    await render({ content: "x", save: savingFn(), saveMode: "manual", documentKey: "stale-stash" });
    await act(async () => draftOf().setText("mine"));
    await act(async () => root.unmount());
    root = createRoot(container);
    await render({ content: "theirs", save: savingFn(), saveMode: "manual", documentKey: "stale-stash" });
    expect(draftOf().text).toBe("mine");
    expect(draftOf().conflict).toBe("theirs");
  });

  it("does not retry a failed autosave until the next edit", async () => {
    const failing = vi.fn<DocumentSaveFn>(async () => {
      throw new Error("read-only");
    });
    await render({ content: "x", save: failing, saveMode: "auto" });
    await act(async () => draftOf().setText("y"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(900);
    });
    expect(draftOf().status).toBe("error");
    await render({ content: "x", save: vi.fn<DocumentSaveFn>(failing), saveMode: "auto" });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5000);
    });
    expect(failing).toHaveBeenCalledTimes(1);
  });

  it("keeps a closed manual-mode draft and restores it on reopen", async () => {
    await render({ content: "x", save: savingFn(), saveMode: "manual", documentKey: "stash" });
    await act(async () => draftOf().setText("unsaved"));
    await act(async () => root.unmount());
    root = createRoot(container);
    await render({ content: "x", save: savingFn(), saveMode: "manual", documentKey: "stash" });
    expect(draftOf().text).toBe("unsaved");
    expect(draftOf().restoredFromStash).toBe(true);
  });
});
