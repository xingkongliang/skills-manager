// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SkillNoteEditor } from "./SkillNoteEditor";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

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

function renderEditing(onCommit = vi.fn(), onStopEditing = vi.fn()) {
  act(() => {
    root.render(
      <SkillNoteEditor
        note=""
        placeholder="Add a note…"
        editing
        value="for PDFs"
        onValueChange={() => {}}
        onStartEditing={() => {}}
        onStopEditing={onStopEditing}
        onCommit={onCommit}
      />,
    );
  });
  return { input: container.querySelector("input")!, onCommit, onStopEditing };
}

function press(input: HTMLInputElement, key: string, isComposing = false) {
  act(() => {
    input.dispatchEvent(new KeyboardEvent("keydown", { key, isComposing, bubbles: true }));
  });
}

describe("SkillNoteEditor", () => {
  it("commits the value once on Enter", () => {
    const { input, onCommit } = renderEditing();
    press(input, "Enter");
    expect(onCommit).toHaveBeenCalledTimes(1);
    expect(onCommit).toHaveBeenCalledWith("for PDFs");
  });

  it("cancels on Escape without committing", () => {
    const { input, onCommit, onStopEditing } = renderEditing();
    press(input, "Escape");
    expect(onStopEditing).toHaveBeenCalledTimes(1);
    expect(onCommit).not.toHaveBeenCalled();
  });

  it("ignores Enter and Escape while an IME is composing", () => {
    const { input, onCommit, onStopEditing } = renderEditing();
    press(input, "Enter", true);
    press(input, "Escape", true);
    expect(onCommit).not.toHaveBeenCalled();
    expect(onStopEditing).not.toHaveBeenCalled();
  });
});

describe("SkillNoteEditor (not editing)", () => {
  it("opens an existing note from the keyboard and saves on blur", () => {
    const onStartEditing = vi.fn();
    act(() => {
      root.render(
        <SkillNoteEditor
          note="for PDFs"
          placeholder="Add a note…"
          editing={false}
          value=""
          onValueChange={() => {}}
          onStartEditing={onStartEditing}
          onStopEditing={() => {}}
          onCommit={() => {}}
        />,
      );
    });
    const button = container.querySelector("button")!;
    expect(button.textContent).toBe("for PDFs");
    act(() => button.click());
    expect(onStartEditing).toHaveBeenCalledTimes(1);

    const { input, onCommit } = renderEditing();
    act(() => input.focus());
    act(() => input.blur());
    expect(onCommit).toHaveBeenCalledTimes(1);
    expect(onCommit).toHaveBeenCalledWith("for PDFs");
  });
});
