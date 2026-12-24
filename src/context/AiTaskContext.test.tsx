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
  listen: vi.fn(),
  handlers: new Map<string, (event: { payload: AiTaskSnapshot }) => void>(),
}));

vi.mock("../lib/tauri", () => ({
  AI_TASK_UPDATED_EVENT: "ai-task-updated",
  getAiTask: mocks.getAiTask,
  startAiOrganization: mocks.startAiOrganization,
  cancelAiTask: mocks.cancelAiTask,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: (event: string, handler: (event: { payload: AiTaskSnapshot }) => void) =>
    mocks.listen(event, handler),
}));

import { AiTaskProvider, useAiTask } from "./AiTaskContext";

const base: AiTaskSnapshot = {
  revision: 0,
  force: false,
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
  const { task, loading, loadError, subscribeError, actionError, refresh, retry, start, cancel } =
    useAiTask();
  return (
    <div>
      <span data-testid="status">{task?.status ?? "none"}</span>
      <span data-testid="percent">{task ? String(task.percent) : "-"}</span>
      <span data-testid="cancel-requested">{task ? String(task.cancelRequested) : "-"}</span>
      <span data-testid="loading">{loading ? "loading" : "ready"}</span>
      <span data-testid="load-error">{loadError ?? ""}</span>
      <span data-testid="subscribe-error">{subscribeError ?? ""}</span>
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
      <button type="button" onClick={() => retry()}>
        retry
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
  mocks.listen.mockReset();
  mocks.handlers.clear();
  mocks.listen.mockImplementation(
    async (event: string, handler: (event: { payload: AiTaskSnapshot }) => void) => {
      mocks.handlers.set(event, handler);
      return mocks.unlisten;
    }
  );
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

it("ignores an older start rejection after a newer start succeeds", async () => {
  mocks.getAiTask.mockResolvedValue(snap());
  const older = deferred<AiTaskSnapshot>();
  const newer = deferred<AiTaskSnapshot>();
  mocks.startAiOrganization.mockReturnValueOnce(older.promise).mockReturnValueOnce(newer.promise);
  const node = mount(providerTree());
  await flush();

  await clickButton(node, "start");
  await clickButton(node, "start");
  expect(mocks.startAiOrganization).toHaveBeenCalledTimes(2);

  newer.resolve(snap({ revision: 2, status: "running", percent: 30 }));
  await flush();
  expect(text(node, "percent")).toBe("30");
  expect(text(node, "error")).toBe("");

  older.reject(new Error("old start failed"));
  await flush();
  expect(text(node, "error")).toBe("");
  expect(text(node, "status")).toBe("running");
  expect(text(node, "percent")).toBe("30");
});

it("ignores a stale start rejection after a newer event", async () => {
  mocks.getAiTask.mockResolvedValue(snap());
  const started = deferred<AiTaskSnapshot>();
  mocks.startAiOrganization.mockReturnValue(started.promise);
  const node = mount(providerTree());
  await flush();
  await clickButton(node, "start");

  act(() => {
    mocks.handlers.get("ai-task-updated")!({
      payload: snap({ revision: 2, status: "running", percent: 60 }),
    });
  });
  started.reject(new Error("old start failed"));
  await flush();

  expect(text(node, "error")).toBe("");
  expect(text(node, "status")).toBe("running");
  expect(text(node, "percent")).toBe("60");
});

it("ignores a stale cancel rejection after a newer event", async () => {
  mocks.getAiTask.mockResolvedValue(snap({ status: "running", percent: 40 }));
  const cancelling = deferred<AiTaskSnapshot>();
  mocks.cancelAiTask.mockReturnValue(cancelling.promise);
  const node = mount(providerTree());
  await flush();
  await clickButton(node, "cancel");

  act(() => {
    mocks.handlers.get("ai-task-updated")!({
      payload: snap({
        revision: 3,
        status: "running",
        percent: 70,
        cancelRequested: true,
      }),
    });
  });
  cancelling.reject(new Error("old cancel failed"));
  await flush();

  expect(text(node, "error")).toBe("");
  expect(text(node, "percent")).toBe("70");
  expect(text(node, "cancel-requested")).toBe("true");
});

it("ignores an older-revision event after a newer command response", async () => {
  mocks.getAiTask.mockResolvedValue(snap());
  mocks.startAiOrganization.mockResolvedValue(
    snap({
      revision: 3,
      taskId: "ai-1",
      status: "completed",
      percent: 100,
      processedItems: 2,
      totalItems: 2,
      finishedAt: 5_000,
    })
  );
  const node = mount(providerTree());
  await flush();
  await clickButton(node, "start");
  expect(text(node, "status")).toBe("completed");
  expect(text(node, "percent")).toBe("100");

  act(() => {
    mocks.handlers.get("ai-task-updated")!({
      payload: snap({
        revision: 2,
        taskId: "ai-1",
        status: "running",
        percent: 60,
        processedItems: 1,
        totalItems: 2,
      }),
    });
  });

  expect(text(node, "status")).toBe("completed");
  expect(text(node, "percent")).toBe("100");
});

it("ignores an older-revision refresh response after a newer event", async () => {
  mocks.getAiTask.mockResolvedValueOnce(snap({ revision: 0 }));
  const refreshed = deferred<AiTaskSnapshot>();
  mocks.getAiTask.mockReturnValueOnce(refreshed.promise);
  const node = mount(providerTree());
  await flush();

  act(() => {
    mocks.handlers.get("ai-task-updated")!({
      payload: snap({ revision: 5, status: "running", percent: 70 }),
    });
  });
  await clickButton(node, "refresh");
  refreshed.resolve(snap({ revision: 4, status: "running", percent: 10 }));
  await flush();

  expect(text(node, "status")).toBe("running");
  expect(text(node, "percent")).toBe("70");
  expect(text(node, "loading")).toBe("ready");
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

it("surfaces an initial getAiTask failure and recovers on retry", async () => {
  mocks.getAiTask
    .mockRejectedValueOnce(new Error("get_ai_task failed"))
    .mockResolvedValueOnce(snap({ status: "running", percent: 30 }));
  const node = mount(providerTree());
  await flush();

  expect(text(node, "loading")).toBe("ready");
  expect(text(node, "status")).toBe("none");
  expect(text(node, "load-error")).toBe("get_ai_task failed");

  await clickButton(node, "retry");
  await flush();

  expect(text(node, "load-error")).toBe("");
  expect(text(node, "loading")).toBe("ready");
  expect(text(node, "status")).toBe("running");
  expect(text(node, "percent")).toBe("30");
  expect(mocks.getAiTask).toHaveBeenCalledTimes(2);
});

it("surfaces a listener failure and resubscribes on retry", async () => {
  mocks.listen.mockRejectedValueOnce(new Error("event bridge unavailable"));
  mocks.getAiTask.mockResolvedValueOnce(snap({ status: "idle", percent: 0 }));
  const node = mount(providerTree());
  await flush();

  expect(text(node, "subscribe-error")).toBe("event bridge unavailable");
  expect(text(node, "status")).toBe("idle");
  expect(mocks.handlers.size).toBe(0);

  mocks.getAiTask.mockResolvedValueOnce(snap({ status: "running", percent: 55 }));
  await clickButton(node, "retry");
  await flush();

  expect(text(node, "subscribe-error")).toBe("");
  expect(mocks.handlers.has("ai-task-updated")).toBe(true);
  expect(mocks.getAiTask).toHaveBeenCalledTimes(2);
  expect(text(node, "percent")).toBe("55");

  act(() => {
    mocks.handlers.get("ai-task-updated")!({
      payload: snap({ status: "running", percent: 75 }),
    });
  });
  expect(text(node, "percent")).toBe("75");
});

it("ignores an older concurrent refresh response that resolves after a newer one", async () => {
  mocks.getAiTask.mockResolvedValueOnce(snap({ status: "idle", percent: 0 }));
  const older = deferred<AiTaskSnapshot>();
  const newer = deferred<AiTaskSnapshot>();
  mocks.getAiTask.mockReturnValueOnce(older.promise).mockReturnValueOnce(newer.promise);
  const node = mount(providerTree());
  await flush();

  await clickButton(node, "refresh");
  await clickButton(node, "refresh");
  expect(mocks.getAiTask).toHaveBeenCalledTimes(3);
  expect(text(node, "loading")).toBe("loading");

  newer.resolve(snap({ status: "running", percent: 80 }));
  await flush();
  expect(text(node, "percent")).toBe("80");
  expect(text(node, "loading")).toBe("ready");

  older.resolve(snap({ status: "running", percent: 10 }));
  await flush();
  expect(text(node, "percent")).toBe("80");
  expect(text(node, "loading")).toBe("ready");
});

it("keeps loading while the newer concurrent refresh is pending after the older resolves", async () => {
  mocks.getAiTask.mockResolvedValueOnce(snap({ status: "idle", percent: 0 }));
  const older = deferred<AiTaskSnapshot>();
  const newer = deferred<AiTaskSnapshot>();
  mocks.getAiTask.mockReturnValueOnce(older.promise).mockReturnValueOnce(newer.promise);
  const node = mount(providerTree());
  await flush();

  await clickButton(node, "refresh");
  await clickButton(node, "refresh");

  older.resolve(snap({ status: "running", percent: 30 }));
  await flush();
  expect(text(node, "percent")).toBe("30");
  expect(text(node, "loading")).toBe("loading");

  newer.resolve(snap({ status: "running", percent: 90 }));
  await flush();
  expect(text(node, "percent")).toBe("90");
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
