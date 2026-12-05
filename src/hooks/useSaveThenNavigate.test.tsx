// @vitest-environment jsdom
import { act, useLayoutEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useSaveThenNavigate } from "./useSaveThenNavigate";

let container: HTMLDivElement;
let root: Root;
let run: (then: () => void) => Promise<void>;
let finishSave: (saved: boolean) => void;
let saveCalls = 0;

const save = () => {
  saveCalls += 1;
  return new Promise<boolean>((resolve) => {
    finishSave = resolve;
  });
};

function Harness() {
  const value = useSaveThenNavigate(save);
  useLayoutEffect(() => {
    run = value;
  });
  return null;
}

beforeEach(async () => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  saveCalls = 0;
  window.history.replaceState({ idx: 0, key: "start" }, "", "/my-skills/a");
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () => root.render(<Harness />));
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});

async function settle(saved: boolean, pending: Promise<void>) {
  await act(async () => {
    finishSave(saved);
    await pending;
  });
}

describe("useSaveThenNavigate", () => {
  it("navigates once the save succeeds", async () => {
    const then = vi.fn();
    const pending = run(then);
    await settle(true, pending);
    expect(then).toHaveBeenCalledTimes(1);
  });

  it("stays put when the save fails", async () => {
    const then = vi.fn();
    const pending = run(then);
    await settle(false, pending);
    expect(then).not.toHaveBeenCalled();
  });

  it("drops the navigation after Back and Forward land on the same entry", async () => {
    const then = vi.fn();
    const pending = run(then);
    window.dispatchEvent(new PopStateEvent("popstate"));
    window.dispatchEvent(new PopStateEvent("popstate"));
    await settle(true, pending);
    expect(then).not.toHaveBeenCalled();
  });

  it("drops the navigation after another one pushed an entry", async () => {
    const then = vi.fn();
    const pending = run(then);
    window.history.pushState({ idx: 1, key: "sidebar" }, "", "/global-workspace");
    await settle(true, pending);
    expect(then).not.toHaveBeenCalled();
  });

  it("drops the navigation when the view unmounts", async () => {
    const then = vi.fn();
    const pending = run(then);
    await act(async () => root.unmount());
    root = createRoot(container);
    await settle(true, pending);
    expect(then).not.toHaveBeenCalled();
  });

  it("ignores a second request while one is saving", async () => {
    const first = vi.fn();
    const second = vi.fn();
    const pending = run(first);
    await run(second);
    await settle(true, pending);
    expect(saveCalls).toBe(1);
    expect(first).toHaveBeenCalledTimes(1);
    expect(second).not.toHaveBeenCalled();
  });
});
