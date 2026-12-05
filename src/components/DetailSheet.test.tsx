// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DetailSheet } from "./DetailSheet";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock("./markdown/markdownEditorModules", () => ({ preloadMarkdownEditor: vi.fn() }));

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  // jsdom has no layout; report the sheet itself as the topmost element.
  document.elementFromPoint = () => document.querySelector("header");
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});

async function renderSheet(props: { onStep?: (delta: -1 | 1) => void; onClose?: () => void; backLabel?: string }) {
  await act(async () =>
    root.render(
      <DetailSheet open title="demo" backLabel={props.backLabel} onStep={props.onStep} onClose={props.onClose ?? (() => {})}>
        <input data-testid="field" />
        <div data-testid="rich" contentEditable suppressContentEditableWarning />
        <div className="cm-editor"><div data-testid="code" tabIndex={0} /></div>
        <button type="button" data-testid="plain" />
      </DetailSheet>
    )
  );
}

function press(target: Element, init: KeyboardEventInit) {
  act(() => {
    target.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init }));
  });
}

const byTestId = (id: string) => document.querySelector(`[data-testid="${id}"]`)!;

describe("DetailSheet", () => {
  it("steps with J and K outside text fields only", async () => {
    const onStep = vi.fn();
    await renderSheet({ onStep });
    press(byTestId("plain"), { key: "j" });
    press(byTestId("plain"), { key: "k" });
    press(byTestId("field"), { key: "j" });
    press(byTestId("code"), { key: "j" });
    const rich = byTestId("rich") as HTMLElement;
    Object.defineProperty(rich, "isContentEditable", { value: true });
    press(rich, { key: "j" });
    expect(onStep.mock.calls).toEqual([[1], [-1]]);
  });

  it("steps with Ctrl+PageDown and Ctrl+PageUp from inside the editor", async () => {
    const onStep = vi.fn();
    await renderSheet({ onStep });
    press(byTestId("code"), { key: "PageDown", ctrlKey: true });
    press(byTestId("field"), { key: "PageUp", ctrlKey: true });
    expect(onStep.mock.calls).toEqual([[1], [-1]]);
  });

  it("shows a back link and no backdrop as a page, and Escape still closes", async () => {
    const onClose = vi.fn();
    await renderSheet({ onClose, backLabel: "Library" });
    expect(document.querySelector('[aria-label="whatsNew.close"]')).toBeNull();
    expect(document.querySelector(".bg-black\\/40, .bg-black\\/65")).toBeNull();
    const back = [...document.querySelectorAll("button")].find((b) => b.textContent === "Library");
    expect(back).toBeDefined();
    press(byTestId("plain"), { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
