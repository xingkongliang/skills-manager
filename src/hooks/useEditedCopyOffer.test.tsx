// @vitest-environment jsdom
import { act, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { undeployFailureMessage, useEditedCopyOffer } from "./useEditedCopyOffer";

const messages = vi.hoisted(() => ({ success: vi.fn(), info: vi.fn(), error: vi.fn() }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("sonner", () => ({ toast: messages }));

const refused = {
  kind: "target_conflict",
  message: "Refusing to undeploy",
  details: { conflicts: [{ path: "/agent/skills/demo", reason: "has content not in the library" }] },
};

let container: HTMLDivElement;
let root: Root;
type Offer = ReturnType<typeof useEditedCopyOffer>;
let offer: Offer;

function Harness({ onRender }: { onRender: (offer: Offer) => void }) {
  const current = useEditedCopyOffer();
  useEffect(() => onRender(current));
  return current.dialog;
}

beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() => root.render(<Harness onRender={(current) => { offer = current; }} />));
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

const button = (label: string) =>
  [...container.querySelectorAll("button")].find((b) => b.textContent === label);

describe("useEditedCopyOffer", () => {
  it("finishes a removal that goes through without asking", async () => {
    const remove = vi.fn().mockResolvedValue(undefined);
    const done = vi.fn().mockResolvedValue(undefined);
    await act(() => offer.attempt(remove, done));
    expect(remove.mock.calls).toEqual([[false]]);
    expect(done).toHaveBeenCalledOnce();
    expect(container.textContent).toBe("");
  });

  it("shows the refused copy and deletes it only once confirmed", async () => {
    const remove = vi.fn().mockRejectedValueOnce(refused).mockResolvedValue(undefined);
    const done = vi.fn().mockResolvedValue(undefined);
    await act(() => offer.attempt(remove, done));
    expect(container.textContent).toContain("/agent/skills/demo");
    expect(remove.mock.calls).toEqual([[false]]);
    expect(done).not.toHaveBeenCalled();

    await act(async () => button("editedCopy.confirm")!.click());
    expect(remove.mock.calls).toEqual([[false], [true]]);
    expect(done).toHaveBeenCalledOnce();
    expect(container.textContent).toBe("");
  });

  it("deletes nothing when the dialog is cancelled", async () => {
    const remove = vi.fn().mockRejectedValue(refused);
    await act(() => offer.attempt(remove, vi.fn()));
    await act(async () => button("common.cancel")!.click());
    expect(remove.mock.calls).toEqual([[false]]);
    expect(container.textContent).toBe("");
  });

  it("throws any other error to the caller", async () => {
    const remove = vi.fn().mockRejectedValue({ kind: "io", message: "disk full" });
    await expect(offer.attempt(remove, vi.fn())).rejects.toEqual({ kind: "io", message: "disk full" });
    expect(container.textContent).toBe("");
  });
});

describe("undeployFailureMessage", () => {
  it("says a batch kept the edited copy, and passes other errors through", () => {
    const t = ((key: string, values?: { path: string }) => `${key}:${values?.path}`) as never;
    expect(undeployFailureMessage(refused, t)).toBe("editedCopy.kept:/agent/skills/demo");
    expect(undeployFailureMessage(new Error("disk full"), t)).toBe("disk full");
  });
});
