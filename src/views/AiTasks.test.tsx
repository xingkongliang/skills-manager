// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { cleanup, mount } from "../test-utils/mount";
import type { AiTaskSnapshot } from "../lib/tauri";

const ctx = vi.hoisted(() => ({
  task: null as AiTaskSnapshot | null,
  loading: false,
  loadError: null as string | null,
  subscribeError: null as string | null,
  actionError: null as string | null,
  cancel: vi.fn(),
  start: vi.fn(),
  refresh: vi.fn(),
  retry: vi.fn(),
}));

vi.mock("../context/AiTaskContext", () => ({
  useAiTask: () => ({
    task: ctx.task,
    loading: ctx.loading,
    loadError: ctx.loadError,
    subscribeError: ctx.subscribeError,
    actionError: ctx.actionError,
    refresh: ctx.refresh,
    retry: ctx.retry,
    start: ctx.start,
    cancel: ctx.cancel,
  }),
}));

vi.mock("react-i18next", async () => {
  const zh = (await import("../i18n/zh.json")).default as Record<string, unknown>;
  const lookup = (key: string) =>
    key.split(".").reduce<unknown>((acc, part) => {
      if (acc && typeof acc === "object") return (acc as Record<string, unknown>)[part];
      return undefined;
    }, zh);
  return {
    useTranslation: () => ({
      t: (key: string, opts?: Record<string, unknown>) => {
        const found = lookup(key);
        let text = typeof found === "string" ? found : key;
        if (opts) {
          text = text.replace(/\{\{(\w+)\}\}/g, (_, name: string) =>
            String(opts[name] ?? "")
          );
        }
        return text;
      },
    }),
  };
});

import { AiTasks } from "./AiTasks";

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

function SearchProbe() {
  const location = useLocation();
  return <div data-testid="search">{location.search}</div>;
}

function renderView() {
  return mount(
    <MemoryRouter initialEntries={["/tasks"]}>
      <Routes>
        <Route path="/tasks" element={<AiTasks />} />
        <Route path="/my-skills" element={<SearchProbe />} />
      </Routes>
    </MemoryRouter>
  );
}

function findButton(node: HTMLElement, label: string) {
  return Array.from(node.querySelectorAll("button")).find(
    (button) => button.textContent?.trim() === label
  );
}

async function clickButton(node: HTMLElement, label: string) {
  const button = findButton(node, label);
  expect(button, `button "${label}"`).toBeTruthy();
  await act(async () => {
    button!.click();
    for (let i = 0; i < 4; i += 1) await Promise.resolve();
  });
}

beforeEach(() => {
  ctx.task = null;
  ctx.loading = false;
  ctx.loadError = null;
  ctx.subscribeError = null;
  ctx.actionError = null;
  ctx.cancel.mockReset();
  ctx.start.mockReset();
  ctx.refresh.mockReset();
  ctx.retry.mockReset();
  ctx.cancel.mockResolvedValue(undefined);
});

afterEach(cleanup);

describe("AiTasks", () => {
  it("shows progress, statistics, timestamps and an enabled stop button while running", async () => {
    ctx.task = snap({
      taskId: "ai-1",
      status: "running",
      percent: 40,
      processedItems: 8,
      totalItems: 20,
      completedBatches: 2,
      totalBatches: 4,
      analyzedSkills: 8,
      totalSkills: 20,
      startedAt: 1700000000000,
    });
    const node = renderView();
    const text = node.textContent ?? "";

    expect(text).toContain("AI 分类任务");
    expect(text).toContain("运行中");
    expect(text).toContain("40%");
    expect(text).toContain("已处理 8 / 20 个技能");
    expect(text).toContain("已完成 2 / 4 批");
    expect(text).toContain("已分析 8 / 20 个技能");
    expect(text).toContain("开始时间");

    const bar = node.querySelector('[role="progressbar"]');
    expect(bar).toBeTruthy();
    expect(bar!.getAttribute("aria-valuemin")).toBe("0");
    expect(bar!.getAttribute("aria-valuemax")).toBe("100");
    expect(bar!.getAttribute("aria-valuenow")).toBe("40");
    expect((bar!.firstElementChild as HTMLElement).style.width).toBe("40%");

    const stop = findButton(node, "停止任务") as HTMLButtonElement | undefined;
    expect(stop).toBeTruthy();
    expect(stop!.disabled).toBe(false);
    await clickButton(node, "停止任务");
    expect(ctx.cancel).toHaveBeenCalledTimes(1);
    expect(node.querySelector('[role="alert"]')).toBeNull();
  });

  it("disables the stop button and explains it is stopping when cancellation was requested", async () => {
    ctx.task = snap({
      taskId: "ai-1",
      status: "running",
      cancelRequested: true,
      percent: 40,
      processedItems: 8,
      totalItems: 20,
      totalBatches: 2,
      completedBatches: 1,
    });
    const node = renderView();
    expect(node.textContent).toContain("正在停止");
    const stop = findButton(node, "停止任务") as HTMLButtonElement | undefined;
    expect(stop).toBeTruthy();
    expect(stop!.disabled).toBe(true);
    await clickButton(node, "停止任务");
    expect(ctx.cancel).not.toHaveBeenCalled();
  });

  it("shows completed state at 100% without a stop button and navigates to the AI group", async () => {
    ctx.task = snap({
      taskId: "ai-1",
      status: "completed",
      percent: 100,
      processedItems: 20,
      totalItems: 20,
      completedBatches: 4,
      totalBatches: 4,
      analyzedSkills: 20,
      totalSkills: 20,
      finishedAt: 1700000005000,
    });
    const node = renderView();
    const text = node.textContent ?? "";

    expect(text).toContain("已完成");
    expect(text).toContain("100%");
    expect(text).toContain("AI 分类已完成，结果已保存。");
    expect(text).toContain("结束时间");
    expect(node.querySelector('[role="progressbar"]')!.getAttribute("aria-valuenow")).toBe("100");
    expect(findButton(node, "停止任务")).toBeUndefined();

    await clickButton(node, "前往 AI 分类");
    expect(node.querySelector('[data-testid="search"]')?.textContent).toBe("?group=ai");
  });

  it("shows a failed task's error and hint", () => {
    ctx.task = snap({
      taskId: "ai-1",
      status: "failed",
      percent: 60,
      processedItems: 12,
      totalItems: 20,
      completedBatches: 1,
      totalBatches: 2,
      analyzedSkills: 12,
      totalSkills: 20,
      error: "有 8 个技能未返回有效的分析结果，已完成的结果已保存，可重试未完成项",
    });
    const node = renderView();
    const text = node.textContent ?? "";

    expect(text).toContain("失败");
    expect(text).toContain("有 8 个技能未返回有效的分析结果，已完成的结果已保存，可重试未完成项");
    expect(text).toContain("任务未能完成，已保存的结果仍然有效，可重试未完成项。");
    expect(text).toContain("已处理 12 / 20 个技能");
    expect(node.querySelector('[role="alert"]')?.textContent).toContain(
      "有 8 个技能未返回有效的分析结果"
    );
    expect(findButton(node, "停止任务")).toBeUndefined();
  });

  it("retries unfinished items from a failed task with start(false)", async () => {
    ctx.task = snap({
      taskId: "ai-1",
      status: "failed",
      percent: 60,
      processedItems: 12,
      totalItems: 20,
      completedBatches: 1,
      totalBatches: 2,
      analyzedSkills: 12,
      totalSkills: 20,
      error: "有 8 个技能未返回有效的分析结果",
    });
    const node = renderView();
    const retry = findButton(node, "重试未完成项") as HTMLButtonElement | undefined;

    expect(retry).toBeTruthy();
    expect(retry!.disabled).toBe(false);
    await clickButton(node, "重试未完成项");
    expect(ctx.start).toHaveBeenCalledTimes(1);
    expect(ctx.start).toHaveBeenCalledWith(false);
  });

  it("continues unfinished items from a cancelled task with start(false)", async () => {
    ctx.task = snap({
      taskId: "ai-1",
      status: "cancelled",
      percent: 40,
      processedItems: 8,
      totalItems: 20,
      completedBatches: 1,
      totalBatches: 2,
      analyzedSkills: 8,
      totalSkills: 20,
    });
    const node = renderView();
    const resume = findButton(node, "继续未完成项") as HTMLButtonElement | undefined;

    expect(resume).toBeTruthy();
    expect(resume!.disabled).toBe(false);
    await clickButton(node, "继续未完成项");
    expect(ctx.start).toHaveBeenCalledTimes(1);
    expect(ctx.start).toHaveBeenCalledWith(false);
  });

  it("hides resume actions when failed or cancelled has no remaining items", () => {
    for (const status of ["failed", "cancelled"] as const) {
      ctx.task = snap({
        taskId: "ai-1",
        status,
        percent: 100,
        processedItems: 20,
        totalItems: 20,
        completedBatches: 4,
        totalBatches: 4,
      });
      const node = renderView();
      expect(findButton(node, "重试未完成项"), status).toBeUndefined();
      expect(findButton(node, "继续未完成项"), status).toBeUndefined();
      expect(findButton(node, "前往 AI 分类"), status).toBeTruthy();
      cleanup();
    }
  });

  it("disables the resume button with an analyzing label while start is pending", async () => {
    ctx.task = snap({
      taskId: "ai-1",
      status: "failed",
      percent: 50,
      processedItems: 1,
      totalItems: 2,
      error: "partial",
    });
    ctx.start.mockImplementation(() => new Promise<void>(() => {}));
    const node = renderView();

    await clickButton(node, "重试未完成项");
    const pending = findButton(node, "AI 分析中…") as HTMLButtonElement | undefined;
    expect(pending).toBeTruthy();
    expect(pending!.disabled).toBe(true);
    await clickButton(node, "AI 分析中…");
    expect(ctx.start).toHaveBeenCalledTimes(1);

    // A new failed snapshot (e.g. the resumed task fails immediately without
    // an intermediate running render) releases the pending button again.
    ctx.task = snap({
      revision: 1,
      taskId: "ai-2",
      status: "failed",
      percent: 0,
      processedItems: 0,
      totalItems: 2,
      error: "provider unavailable",
    });
    const next = renderView();
    const retryAgain = findButton(next, "重试未完成项") as HTMLButtonElement | undefined;
    expect(retryAgain).toBeTruthy();
    expect(retryAgain!.disabled).toBe(false);
  });

  it("shows the cancelled state and hint while keeping saved progress", () => {
    ctx.task = snap({
      taskId: "ai-1",
      status: "cancelled",
      percent: 40,
      processedItems: 8,
      totalItems: 20,
      completedBatches: 1,
      totalBatches: 2,
      analyzedSkills: 8,
      totalSkills: 20,
    });
    const node = renderView();
    const text = node.textContent ?? "";

    expect(text).toContain("已停止");
    expect(text).toContain("任务已停止，已保存的结果仍然有效，可继续完成剩余技能。");
    expect(text).toContain("40%");
    expect(text).toContain("已处理 8 / 20 个技能");
    expect(findButton(node, "停止任务")).toBeUndefined();
    expect(findButton(node, "前往 AI 分类")).toBeTruthy();
  });

  it("shows the empty-state hint when idle", () => {
    ctx.task = snap({ status: "idle", percent: 0 });
    const node = renderView();
    const text = node.textContent ?? "";

    expect(text).toContain("空闲");
    expect(text).toContain("0%");
    expect(text).toContain("AI 分类可在后台运行，可自由切换页面");
    expect(text).not.toContain("后台分类正在进行");
    expect(text).toContain("暂无 AI 分析任务，可在「技能库 → AI 分类」中开始。");
    expect(findButton(node, "停止任务")).toBeUndefined();
    expect(findButton(node, "前往 AI 分类")).toBeTruthy();
  });

  it("distinguishes the loading placeholder from the no-snapshot state", () => {
    ctx.task = null;
    ctx.loading = true;
    let node = renderView();
    expect(node.textContent).toContain("正在加载 AI 分类…");
    expect(findButton(node, "停止任务")).toBeUndefined();
    expect(node.querySelector('[role="progressbar"]')).toBeNull();
    expect(findButton(node, "重试")).toBeUndefined();

    cleanup();
    ctx.loading = false;
    node = renderView();
    expect(node.textContent).not.toContain("正在加载 AI 分类…");
    expect(node.textContent).toContain("暂时无法获取任务状态，请重试。");
    expect(findButton(node, "重试")).toBeTruthy();
  });

  it("shows a load error alert instead of an endless loading placeholder and retries on demand", async () => {
    ctx.task = null;
    ctx.loading = false;
    ctx.loadError = "get_ai_task failed";
    const node = renderView();

    expect(node.textContent).not.toContain("正在加载 AI 分类…");
    const alert = node.querySelector('[role="alert"]');
    expect(alert).toBeTruthy();
    expect(alert!.textContent).toContain("无法加载任务状态");
    expect(alert!.textContent).toContain("get_ai_task failed");

    await clickButton(node, "重试");
    expect(ctx.retry).toHaveBeenCalledTimes(1);
  });

  it("shows a subscribe error alert with retry while keeping the last snapshot visible", async () => {
    ctx.task = snap({ taskId: "ai-1", status: "running", percent: 40 });
    ctx.subscribeError = "event bridge unavailable";
    const node = renderView();

    const alert = node.querySelector('[role="alert"]');
    expect(alert).toBeTruthy();
    expect(alert!.textContent).toContain("实时任务更新不可用");
    expect(alert!.textContent).toContain("event bridge unavailable");
    expect(node.querySelector('[role="progressbar"]')!.getAttribute("aria-valuenow")).toBe("40");

    await clickButton(node, "重试");
    expect(ctx.retry).toHaveBeenCalledTimes(1);
  });

  it("shows actionError in an alert region", () => {
    ctx.task = snap({ taskId: "ai-1", status: "running", percent: 40 });
    ctx.actionError = "停止失败：后端未响应";
    const node = renderView();
    const alert = node.querySelector('[role="alert"]');
    expect(alert).toBeTruthy();
    expect(alert!.textContent).toContain("停止失败：后端未响应");
  });
});
