// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { MemoryRouter } from "react-router-dom";
import { cleanup, mount } from "../test-utils/mount";
import type { AiTaskSnapshot } from "../lib/tauri";

const state = vi.hoisted(() => ({ task: null as AiTaskSnapshot | null }));

vi.mock("../context/AiTaskContext", () => ({
  useAiTask: () => ({
    task: state.task,
    loading: false,
    actionError: null,
    refresh: vi.fn(),
    start: vi.fn(),
    cancel: vi.fn(),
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

import { AiTaskLink } from "./AiTaskLink";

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

function render(path = "/") {
  return mount(
    <MemoryRouter initialEntries={[path]}>
      <AiTaskLink />
    </MemoryRouter>
  );
}

afterEach(cleanup);

describe("AiTaskLink", () => {
  it("shows the running percentage, progressbar, link target, and active state on /tasks", () => {
    state.task = snap({ status: "running", percent: 40 });
    let node = render("/");

    let link = node.querySelector("a");
    expect(link).toBeTruthy();
    expect(link!.getAttribute("href")).toBe("/tasks");
    expect(link!.getAttribute("aria-current")).toBeNull();
    expect(link!.textContent).toContain("AI 任务");
    expect(link!.textContent).toContain("40%");

    const bar = node.querySelector('[role="progressbar"]');
    expect(bar).toBeTruthy();
    expect(bar!.getAttribute("aria-label")).toBe("AI 任务");
    expect(bar!.getAttribute("aria-valuemin")).toBe("0");
    expect(bar!.getAttribute("aria-valuemax")).toBe("100");
    expect(bar!.getAttribute("aria-valuenow")).toBe("40");
    const fill = bar!.firstElementChild as HTMLElement;
    expect(fill.style.width).toBe("40%");

    cleanup();
    node = render("/tasks");
    link = node.querySelector("a");
    expect(link!.getAttribute("aria-current")).toBe("page");
  });

  it("shows a distinct badge and icon for each task state without a progressbar when not running", () => {
    const expected: Record<string, string | null> = {
      idle: null,
      completed: "100%",
      failed: "失败",
      cancelled: "已停止",
    };
    const icons = new Map<string, string>();
    for (const status of ["idle", "completed", "failed", "cancelled"] as const) {
      state.task = snap({ status, percent: status === "completed" ? 100 : 40 });
      const node = render("/");
      const link = node.querySelector("a");
      expect(link, status).toBeTruthy();
      expect(link!.getAttribute("href")).toBe("/tasks");
      const badge = expected[status];
      expect(link!.textContent, status).toContain("AI 任务");
      if (badge) {
        expect(link!.textContent, status).toContain(badge);
        expect(link!.textContent!.slice(link!.textContent!.indexOf("AI 任务") + "AI 任务".length).trim(), status).toBe(badge);
      } else {
        expect(link!.textContent, status).toBe("AI 任务");
      }
      if (status !== "completed") expect(link!.textContent, status).not.toContain("%");
      expect(node.querySelector('[role="progressbar"]'), status).toBeNull();
      const svg = link!.querySelector("svg");
      expect(svg, status).toBeTruthy();
      icons.set(status, svg!.outerHTML);
      cleanup();
    }
    expect(new Set(icons.values()).size).toBe(4);
  });

  it("keeps the entry visible even before a snapshot has loaded", () => {
    state.task = null;
    const node = render("/");
    const link = node.querySelector("a");
    expect(link).toBeTruthy();
    expect(link!.getAttribute("href")).toBe("/tasks");
    expect(link!.textContent).toContain("AI 任务");
    expect(link!.textContent).not.toContain("%");
    expect(node.querySelector('[role="progressbar"]')).toBeNull();
  });
});
