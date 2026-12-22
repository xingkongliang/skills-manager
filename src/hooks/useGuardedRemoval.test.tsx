// @vitest-environment jsdom
import { act, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { undeployFailureMessage, useGuardedRemoval } from "./useGuardedRemoval";

const messages = vi.hoisted(() => ({ success: vi.fn(), info: vi.fn(), error: vi.fn() }));
const translate = vi.hoisted(() => (key: string, vars?: { agents?: string }) =>
  vars?.agents ? `${key} ${vars.agents}` : key);
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: translate }) }));
vi.mock("sonner", () => ({ toast: messages }));

const refused = {
  kind: "target_conflict",
  message: "Refusing to undeploy",
  details: { conflicts: [{ path: "/agent/skills/demo", reason: "has content not in the library" }] },
};

let container: HTMLDivElement;
let root: Root;
type Removal = ReturnType<typeof useGuardedRemoval>;
let removal: Removal;

function Harness({ onRender }: { onRender: (removal: Removal) => void }) {
  const current = useGuardedRemoval();
  useEffect(() => onRender(current));
  return current.dialog;
}

beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() => root.render(<Harness onRender={(current) => { removal = current; }} />));
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

const button = (label: string) =>
  [...container.querySelectorAll("button")].find((b) => b.textContent === label);

describe("useGuardedRemoval", () => {
  it("finishes a removal that goes through without asking", async () => {
    const remove = vi.fn().mockResolvedValue(undefined);
    const done = vi.fn().mockResolvedValue(undefined);
    await act(() => removal.attempt(remove, done, []));
    expect(remove.mock.calls).toEqual([[false]]);
    expect(done).toHaveBeenCalledOnce();
    expect(container.textContent).toBe("");
  });

  it("shows the refused copy and deletes it only once confirmed", async () => {
    const remove = vi.fn().mockRejectedValueOnce(refused).mockResolvedValue(undefined);
    const done = vi.fn().mockResolvedValue(undefined);
    await act(() => removal.attempt(remove, done, []));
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
    await act(() => removal.attempt(remove, vi.fn(), []));
    await act(async () => button("common.cancel")!.click());
    expect(remove.mock.calls).toEqual([[false]]);
    expect(container.textContent).toBe("");
  });

  it("names the other readers of the folder first, and stops when cancelled", async () => {
    const remove = vi.fn();
    await act(() => removal.attempt(remove, vi.fn(), ["Cline", "Warp"]));
    expect(container.textContent).toContain("sharedFolder.message Cline, Warp");
    await act(async () => button("common.cancel")!.click());
    expect(remove).not.toHaveBeenCalled();
    expect(container.textContent).toBe("");
  });

  it("still asks about an edited copy after that", async () => {
    const remove = vi.fn().mockRejectedValueOnce(refused).mockResolvedValue(undefined);
    const done = vi.fn().mockResolvedValue(undefined);
    await act(() => removal.attempt(remove, done, ["Cline"]));
    await act(async () => button("sharedFolder.confirm")!.click());
    expect(container.textContent).toContain("/agent/skills/demo");
    expect(done).not.toHaveBeenCalled();
    await act(async () => button("editedCopy.confirm")!.click());
    expect(remove.mock.calls).toEqual([[false], [true]]);
    expect(done).toHaveBeenCalledOnce();
    expect(container.textContent).toBe("");
  });

  it("throws any other error to the caller", async () => {
    const remove = vi.fn().mockRejectedValue({ kind: "io", message: "disk full" });
    await expect(removal.attempt(remove, vi.fn(), [])).rejects.toEqual({ kind: "io", message: "disk full" });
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
