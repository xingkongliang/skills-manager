// @vitest-environment jsdom
import { act } from "react";
import { toast } from "sonner";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import type { ManagedSkill } from "../lib/tauri";
import { LIBRARY_FILTERS, useSessionState } from "../hooks/useSessionState";
import { AppProvider, useApp } from "./AppContext";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listeners: new Map<string, () => void>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (event: string, handler: () => void) => {
    mocks.listeners.set(event, handler);
    return () => {};
  },
}));
vi.mock("../i18n", () => ({ default: { t: (key: string) => key } }));

const gitSkill = {
  id: "alpha", name: "alpha", source_type: "git", update_status: "update_available",
  targets: [], preset_ids: [], tags: [],
} as unknown as ManagedSkill;

beforeEach(() => {
  vi.useFakeTimers();
  mocks.listeners.clear();
  mocks.invoke.mockImplementation(async (cmd: string) => {
    if (cmd === "get_managed_skills") return [gitSkill];
    if (cmd === "check_app_update") return { has_update: false };
    if (cmd === "batch_update_skills") return { refreshed: 0, held_back_ids: ["alpha"], kept_copies: [], failed: [] };
    if (cmd === "get_settings" || cmd === "get_active_preset") return null;
    // Slow like the real one (~200 ms), so `loading` actually renders as true
    // between refreshes instead of being batched away.
    if (cmd === "get_projects") await new Promise((resolve) => setTimeout(resolve, 200));
    return [];
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const calls = (cmd: string) => mocks.invoke.mock.calls.filter(([c]) => c === cmd).length;

async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

// Every file-change event re-runs refreshAppData, which flips `loading`. The
// startup check must not come back with it: in-flight-only guarding re-ran the
// whole check-and-update round back to back for as long as files kept moving.
it("runs the startup skill update round once, not again after each file change", async () => {
  mount(
    <AppProvider>
      <div />
    </AppProvider>
  );
  await advance(300); // initial refresh settles, `loading` goes false
  await advance(3500);
  expect(calls("check_all_skill_updates")).toBe(1);
  expect(calls("batch_update_skills")).toBe(0); // auto_update_apply is off here

  // The first round has finished; now let the watcher fire a few times.
  for (let i = 0; i < 3; i++) {
    act(() => mocks.listeners.get("app-files-changed")?.());
    await advance(600); // the listener's debounce: refresh starts, `loading` true
    await advance(300); // refresh done, `loading` false
    await advance(3500);
  }
  expect(calls("get_projects")).toBeGreaterThan(3); // the refreshes did happen
  expect(calls("check_all_skill_updates")).toBe(1);
});

// They load side by side. One that worked used to clear the error of one that
// had failed just before, and the empty library was then taken for a new user's.
it("keeps a load error until that load works", async () => {
  const respond = mocks.invoke.getMockImplementation()!;
  let broken = true;
  mocks.invoke.mockImplementation(async (cmd: string) => {
    if (cmd === "get_managed_skills" && broken) throw new Error("locked");
    if (cmd === "get_tool_status") await new Promise((resolve) => setTimeout(resolve, 100));
    return respond(cmd);
  });
  const Probe = () => <p>{useApp().appError}</p>;
  const node = mount(
    <AppProvider>
      <Probe />
    </AppProvider>
  );
  await advance(300);
  expect(node.querySelector("p")!.textContent).toBe("common.loadFailed");

  broken = false;
  act(() => mocks.listeners.get("app-files-changed")?.());
  await advance(900);
  expect(node.querySelector("p")!.textContent).toBe("");
});

// #765: a scan of several projects can take minutes. Each file change used to
// start two more beside it, until twenty ran at once.
it("asks for the projects once per refresh, and never while they are still loading", async () => {
  const respond = mocks.invoke.getMockImplementation()!;
  let running = 0;
  let most = 0;
  mocks.invoke.mockImplementation(async (cmd: string) => {
    if (cmd !== "get_projects") return respond(cmd);
    most = Math.max(most, ++running);
    await new Promise((resolve) => setTimeout(resolve, 5000));
    running--;
    return [];
  });
  mocks.invoke.mockClear();
  mount(
    <AppProvider>
      <div />
    </AppProvider>
  );
  await advance(4000);
  expect(calls("get_projects")).toBe(1);

  for (let i = 0; i < 4; i++) {
    act(() => mocks.listeners.get("app-files-changed")?.());
    await advance(600);
  }
  await advance(20000);
  expect(most).toBe(1);
  // The one that was running, and one more for all that changed meanwhile.
  expect(calls("get_projects")).toBeLessThanOrEqual(3);
  expect(calls("get_projects")).toBeGreaterThanOrEqual(2);
});

// #787: nobody is there to ask at startup, so the notice has to lead to the list.
it("opens the library on what an automatic update left alone", async () => {
  const respond = mocks.invoke.getMockImplementation()!;
  mocks.invoke.mockImplementation(async (cmd: string, args?: { key: string }) =>
    cmd === "get_settings" && args?.key === "auto_update_apply" ? "on" : respond(cmd)
  );
  const warning = vi.spyOn(toast, "warning");
  const Probe = () => <p>{useApp().heldBack.ids.join()}</p>;
  const node = mount(
    <AppProvider>
      <Probe />
    </AppProvider>
  );
  await advance(300);
  await advance(3500);
  expect(warning).toHaveBeenCalledTimes(1);
  expect(node.querySelector("p")!.textContent).toBe("");

  const { action } = warning.mock.calls[0][1] as unknown as { action: { onClick: () => void } };
  act(() => action.onClick());
  expect(node.querySelector("p")!.textContent).toBe("alpha");
  expect(window.location.pathname).toBe("/my-skills");
});

it("shows the library unfiltered from the tray, also when it is already open", async () => {
  window.history.replaceState(null, "", "/my-skills");
  const Library = () => {
    const [search, setSearch] = useSessionState(`${LIBRARY_FILTERS}search`, "");
    const [other, setOther] = useSessionState("filters:some-preset:search", "");
    return <button onClick={() => { setSearch("a"); setOther("b"); }}>{`[${search}][${other}]`}</button>;
  };
  const node = mount(
    <AppProvider>
      <Library />
    </AppProvider>
  );
  await advance(300);
  act(() => node.querySelector("button")!.click());
  expect(node.textContent).toBe("[a][b]");
  act(() => mocks.listeners.get("tray-open-updates")!());
  expect(node.textContent).toBe("[][b]");
});
