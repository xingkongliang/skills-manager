// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import type { AiTaskSnapshot } from "../lib/tauri";

const mocks = vi.hoisted(() => ({
  getAiTask: vi.fn(),
  startAiOrganization: vi.fn(),
  cancelAiTask: vi.fn(),
  unlisten: vi.fn(),
  handlers: new Map<string, (event: { payload: AiTaskSnapshot }) => void>(),
}));

vi.mock("../lib/tauri", () => ({
  AI_TASK_UPDATED_EVENT: "ai-task-updated",
  getAiTask: mocks.getAiTask,
  startAiOrganization: mocks.startAiOrganization,
  cancelAiTask: mocks.cancelAiTask,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: async (event: string, handler: (event: { payload: AiTaskSnapshot }) => void) => {
    mocks.handlers.set(event, handler);
    return mocks.unlisten;
  },
}));

import { AiTaskProvider, useAiTask } from "./AiTaskContext";

const base: AiTaskSnapshot = {
  taskId: null,
  status: "idle",
  cancelRequested: false,
  totalSkills: 0,
  analyzedSkills: 0,
  totalItems: 0,
  processedItems: 0,
  totalBatches: 0,
  completedBatches: 0,
  percent: 0,
  startedAt: null,
  finishedAt: null,
  error: null,
};

const snap = (overrides: Partial<AiTaskSnapshot> = {}): AiTaskSnapshot => ({ ...base, ...overrides });

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function flush() {
  await act(async () => {
    for (let i = 0; i < 6; i += 1) await Promise.resolve();
  });
}

function Probe() {
  const { task, loading, actionError, refresh, start, cancel } = useAiTask();
  return (
    <div>
      <span data-testid="status">{task?.status ?? "none"}</span>
      <span data-testid="percent">{task ? String(task.percent) : "-"}</span>
      <span data-testid="cancel-requested">{task ? String(task.cancelRequested) : "-"}</span>
      <span data-testid="loading">{loading ? "loading" : "ready"}</span>
      <span data-testid="error">{actionError ?? ""}</span>
      <button type="button" onClick={() => void start(true)}>
        start
      </button>
      <button type="button" onClick={() => void cancel()}>
        cancel
      </button>
      <button type="button" onClick={() => void refresh()}>
        refresh
      </button>
    </div>
  );
}

function providerTree() {
  return (
    <AiTaskProvider>
      <Probe />
    </AiTaskProvider>
  );
}

async function clickButton(node: HTMLElement, label: string) {
  const button = Array.from(node.querySelectorAll("button")).find(
    (candidate) => candidate.textContent === label
  );
  expect(button, `button "${label}"`).toBeTruthy();
  await act(async () => {
    button!.click();
    for (let i = 0; i < 4; i += 1) await Promise.resolve();
  });
}

const text = (node: HTMLElement, testId: string) =>
  node.querySelector(`[data-testid="${testId}"]`)?.textContent ?? "";

beforeEach(() => {
  mocks.getAiTask.mockReset();
  mocks.startAiOrganization.mockReset();
  mocks.cancelAiTask.mockReset();
  mocks.unlisten.mockReset();
  mocks.handlers.clear();
});

afterEach(() => {
  cleanup();
});

it("subscribes to ai-task-updated before loading the initial snapshot and unsubscribes on unmount", async () => {
  mocks.getAiTask.mockImplementation(async () => {
    // The listener must already be registered when the initial read is fired.
    expect(mocks.handlers.has("ai-task-updated")).toBe(true);
    return snap({ status: "running", percent: 25 });
  });

  const node = mount(providerTree());
  await flush();

  expect(mocks.getAiTask).toHaveBeenCalledTimes(1);
  expect(Array.from(mocks.handlers.keys())).toEqual(["ai-task-updated"]);
  expect(text(node, "status")).toBe("running");
  expect(text(node, "percent")).toBe("25");
  expect(text(node, "loading")).toBe("ready");

  cleanup();
  expect(mocks.unlisten).toHaveBeenCalledTimes(1);
});

it("applies pushed ai-task-updated events without refetching", async () => {
  mocks.getAiTask.mockResolvedValue(snap({ status: "running", percent: 10 }));
  const node = mount(providerTree());
  await flush();

  act(() => {
    mocks.handlers.get("ai-task-updated")!({
      payload: snap({ status: "running", percent: 40 }),
    });
  });

  expect(text(node, "status")).toBe("running");
  expect(text(node, "percent")).toBe("40");
  expect(mocks.getAiTask).toHaveBeenCalledTimes(1);
});

it("keeps a newer pushed event when the initial getAiTask resolves late", async () => {
  const initial = deferred<AiTaskSnapshot>();
  mocks.getAiTask.mockReturnValue(initial.promise);
  const node = mount(providerTree());
  await flush();

  act(() => {
    mocks.handlers.get("ai-task-updated")!({
      payload: snap({ status: "running", percent: 60 }),
    });
  });
  expect(text(node, "percent")).toBe("60");

  initial.resolve(snap({ status: "running", percent: 10 }));
  await flush();

  expect(text(node, "status")).toBe("running");
  expect(text(node, "percent")).toBe("60");
  expect(text(node, "loading")).toBe("ready");
});

it("does not regress when a start response resolves after a newer event", async () => {
  mocks.getAiTask.mockResolvedValue(snap());
  const started = deferred<AiTaskSnapshot>();
  mocks.startAiOrganization.mockReturnValue(started.promise);
  const node = mount(providerTree());
  await flush();

  await clickButton(node, "start");
  expect(mocks.startAiOrganization).toHaveBeenCalledWith(true);

  // A newer event arrives while the start request is still in flight.
  act(() => {
    mocks.handlers.get("ai-task-updated")!({
      payload: snap({ status: "running", percent: 60 }),
    });
  });

  started.resolve(snap({ status: "running", percent: 20 }));
  await flush();

  expect(text(node, "status")).toBe("running");
  expect(text(node, "percent")).toBe("60");
});

it("passes force to startAiOrganization, surfaces rejection, clears it on retry, and applies an eventless response", async () => {
  mocks.getAiTask.mockResolvedValue(snap());
  mocks.startAiOrganization.mockRejectedValueOnce(new Error("AI 技能整理未启用"));
  const node = mount(providerTree());
  await flush();

  await clickButton(node, "start");
  await flush();
  expect(text(node, "error")).toBe("AI 技能整理未启用");

  const started = deferred<AiTaskSnapshot>();
  mocks.startAiOrganization.mockReturnValueOnce(started.promise);
  await clickButton(node, "start");
  await flush();
  expect(text(node, "error")).toBe("");
  expect(mocks.startAiOrganization).toHaveBeenCalledTimes(2);
  expect(mocks.startAiOrganization).toHaveBeenNthCalledWith(1, true);
  expect(mocks.startAiOrganization).toHaveBeenNthCalledWith(2, true);

  started.resolve(snap({ status: "running", percent: 30 }));
  await flush();
  expect(text(node, "status")).toBe("running");
  expect(text(node, "percent")).toBe("30");
});

it("calls cancelAiTask and surfaces a non-Error rejection as an action error", async () => {
  mocks.getAiTask.mockResolvedValue(snap({ status: "running", percent: 40 }));
  mocks.cancelAiTask.mockResolvedValueOnce(
    snap({ status: "running", percent: 40, cancelRequested: true })
  );
  const node = mount(providerTree());
  await flush();

  await clickButton(node, "cancel");
  await flush();
  expect(mocks.cancelAiTask).toHaveBeenCalledTimes(1);
  expect(text(node, "cancel-requested")).toBe("true");

  mocks.cancelAiTask.mockRejectedValueOnce("停止服务不可用");
  await clickButton(node, "cancel");
  await flush();
  expect(text(node, "error")).toBe("停止服务不可用");
});

it("protects refresh responses with the same event version and toggles loading safely", async () => {
  mocks.getAiTask.mockResolvedValueOnce(snap({ status: "idle", percent: 0 }));
  const refreshed = deferred<AiTaskSnapshot>();
  mocks.getAiTask.mockReturnValueOnce(refreshed.promise);
  const node = mount(providerTree());
  await flush();

  await clickButton(node, "refresh");
  expect(text(node, "loading")).toBe("loading");

  act(() => {
    mocks.handlers.get("ai-task-updated")!({
      payload: snap({ status: "running", percent: 70 }),
    });
  });
  refreshed.resolve(snap({ status: "running", percent: 5 }));
  await flush();

  expect(text(node, "percent")).toBe("70");
  expect(text(node, "loading")).toBe("ready");
});

it("throws a clear error when useAiTask is used without a provider", () => {
  const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
  try {
    expect(() => mount(<Probe />)).toThrow("useAiTask must be used within an AiTaskProvider");
  } finally {
    consoleError.mockRestore();
  }
});
