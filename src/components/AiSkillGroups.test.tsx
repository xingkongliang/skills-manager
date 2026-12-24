// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, mount } from "../test-utils/mount";
import * as api from "../lib/tauri";
import type {
  AiOrganizationFile,
  AiOrganizationView,
  AiSkillAnalysis,
  AiTaskSnapshot,
  ManagedSkill,
} from "../lib/tauri";
import { AiSkillGroups } from "./AiSkillGroups";

const taskMock = vi.hoisted(() => ({
  task: null as AiTaskSnapshot | null,
  actionError: null as string | null,
  start: vi.fn(),
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) => {
      const formats: Record<string, string> = {
        "ai.score": "{{score}} 分",
        "ai.total": "总计 {{count}}",
        "ai.analyzed": "已分析 {{count}}",
        "ai.tokens": "估算 {{count}} tokens",
        "ai.batches": "{{count}} 个批次",
        "ai.taskRunningHint": "后台运行中 {{percent}}%",
      };
      const template = formats[key] ?? key;
      if (!opts) return template;
      return template.replace(/\{\{(\w+)\}\}/g, (_, name: string) => String(opts[name] ?? ""));
    },
  }),
}));

vi.mock("react-router-dom", () => ({
  Link: ({ to, children, ...rest }: { to: string; children?: ReactNode }) => (
    <a href={to} {...rest}>
      {children}
    </a>
  ),
}));

vi.mock("../context/AiTaskContext", () => ({
  useAiTask: () => ({
    task: taskMock.task,
    actionError: taskMock.actionError,
    start: taskMock.start,
    cancel: vi.fn(),
    refresh: vi.fn(),
    loading: false,
  }),
}));

vi.mock("../lib/tauri", () => ({
  getAiOrganization: vi.fn(),
}));

function idleSnapshot(overrides: Partial<AiTaskSnapshot> = {}): AiTaskSnapshot {
  return {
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
    ...overrides,
  };
}

function skill(id: string, name = id): ManagedSkill {
  return {
    id,
    name,
    description: `${name} description`,
    source_type: "git",
    source_ref: null,
    source_ref_resolved: null,
    source_subpath: null,
    source_branch: null,
    source_revision: null,
    remote_revision: null,
    update_status: "up_to_date",
    last_checked_at: null,
    last_check_error: null,
    central_path: `/skills/${id}`,
    enabled: true,
    created_at: 0,
    updated_at: 0,
    status: "ok",
    targets: [],
    preset_ids: [],
    tags: [],
    note: "",
  };
}

function analysis(
  category: string,
  score: number,
  summary = `${category} 摘要`,
  reason = `${category} 理由`,
): AiSkillAnalysis {
  return {
    category,
    score,
    summary,
    reason,
    model: "test-model",
    analyzedAt: 1_700_000_000_000,
  };
}

function organizationFile(skills: Record<string, AiSkillAnalysis>): AiOrganizationFile {
  return { schemaVersion: 1, customPrompt: "", updatedAt: 1_700_000_000_000, skills };
}

function view(overrides: Partial<AiOrganizationView> = {}): AiOrganizationView {
  return {
    file: organizationFile({}),
    totalSkills: 0,
    analyzedSkills: 0,
    estimatedTokens: 0,
    estimatedBatches: 0,
    enabled: true,
    ...overrides,
  };
}

function buttons(node: HTMLElement): HTMLButtonElement[] {
  return Array.from(node.querySelectorAll<HTMLButtonElement>("button"));
}

function button(node: HTMLElement, text: string): HTMLButtonElement {
  const found = buttons(node).find((candidate) => candidate.textContent === text);
  if (!found) throw new Error(`button not found: ${text}`);
  return found;
}

function hasButton(node: HTMLElement, text: string): boolean {
  return buttons(node).some((candidate) => candidate.textContent === text);
}

function skillButton(node: HTMLElement, name: string): HTMLButtonElement {
  const found = buttons(node).find((candidate) => {
    const labelledBy = candidate.getAttribute("aria-labelledby");
    if (!labelledBy) return false;
    return node.querySelector(`[id="${labelledBy}"]`)?.textContent === name;
  });
  if (!found) throw new Error(`skill button not found: ${name}`);
  return found;
}

async function renderGroups(skills: ManagedSkill[], onOpenSkill = vi.fn()) {
  const node = mount(<AiSkillGroups skills={skills} onOpenSkill={onOpenSkill} />);
  await act(async () => {});
  return node;
}

beforeEach(() => {
  vi.clearAllMocks();
  taskMock.task = idleSnapshot();
  taskMock.actionError = null;
  taskMock.start.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("AiSkillGroups", () => {
  it("starts_analysis_and_renders_groups_after_terminal_task", async () => {
    const initial = view({ totalSkills: 2, analyzedSkills: 0, estimatedTokens: 240, estimatedBatches: 1 });
    const organized = view({
      file: organizationFile({
        a: analysis("Writing", 95, "写发布说明", "几乎每次发版都要用"),
        b: analysis("Writing", 80, "写规范", "团队约定常查"),
      }),
      totalSkills: 2,
      analyzedSkills: 2,
      estimatedTokens: 240,
      estimatedBatches: 1,
    });
    vi.mocked(api.getAiOrganization).mockResolvedValue(initial);

    const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")]);

    expect(api.getAiOrganization).toHaveBeenCalledTimes(1);
    expect(node.textContent).toContain("总计 2");
    expect(node.textContent).toContain("已分析 0");
    expect(node.textContent).toContain("估算 240 tokens");
    expect(node.textContent).toContain("1 个批次");
    expect(node.textContent).toContain("ai.pending");
    expect(node.textContent).not.toContain("ai.disabledHint");

    await act(async () => {
      button(node, "ai.start").click();
    });
    expect(taskMock.start).toHaveBeenCalledTimes(1);
    expect(taskMock.start).toHaveBeenCalledWith(false);

    // The task runs in the background and then completes; its terminal
    // snapshot makes the page re-read the newly saved analysis.
    vi.mocked(api.getAiOrganization).mockResolvedValue(organized);
    taskMock.task = idleSnapshot({
      taskId: "task-1",
      status: "completed",
      totalItems: 2,
      processedItems: 2,
      percent: 100,
      finishedAt: 2_000,
    });
    await act(async () => {
      mount(<AiSkillGroups skills={[skill("a", "Alpha"), skill("b", "Beta")]} onOpenSkill={vi.fn()} />);
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(api.getAiOrganization).toHaveBeenCalledTimes(2);
    expect(node.textContent).toContain("Writing");
    expect(node.textContent).toContain("Alpha");
    expect(node.textContent).toContain("Beta");
    expect(node.textContent).toContain("95 分");
    expect(node.textContent).toContain("80 分");
    expect(node.textContent).toContain("88 分");
    expect(node.textContent).toContain("写发布说明");
    expect(node.textContent).toContain("几乎每次发版都要用");
    expect(node.textContent).not.toContain("ai.pending");
    expect(node.textContent).toContain("已分析 2");
    expect(button(node, "ai.reanalyze")).toBeTruthy();
  });

  it("shows_disabled_hint_and_no_analyze_button_when_disabled", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(view({ enabled: false, totalSkills: 2 }));

    const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")]);

    expect(node.textContent).toContain("ai.disabledHint");
    expect(hasButton(node, "ai.start")).toBe(false);
    expect(hasButton(node, "ai.continue")).toBe(false);
    expect(hasButton(node, "ai.reanalyze")).toBe(false);
    expect(taskMock.start).not.toHaveBeenCalled();
    expect(node.textContent).toContain("ai.unclassified");
    expect(node.textContent).toContain("ai.pending");
  });

  it("keeps_old_view_and_shows_action_error_when_start_fails", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({
        file: organizationFile({ a: analysis("Writing", 90, "旧摘要", "旧理由") }),
        totalSkills: 2,
        analyzedSkills: 1,
      }),
    );
    taskMock.actionError = "已有 AI 分析任务正在运行";

    const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")]);
    expect(node.textContent).toContain("旧摘要");

    await act(async () => {
      button(node, "ai.continue").click();
    });

    expect(taskMock.start).toHaveBeenCalledWith(false);
    expect(node.querySelectorAll('[role="alert"]')).toHaveLength(1);
    expect(node.textContent).toContain("已有 AI 分析任务正在运行");
    expect(node.textContent).not.toContain("ai.analyzeFailed");
    expect(node.textContent).toContain("Writing");
    expect(node.textContent).toContain("旧摘要");
    expect(node.textContent).toContain("旧理由");
    expect(node.textContent).toContain("ai.pending");
    expect(button(node, "ai.continue").disabled).toBe(false);
  });

  it("shows_failed_task_error_and_prefers_action_error", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(view({ totalSkills: 2, analyzedSkills: 0 }));
    taskMock.task = idleSnapshot({
      taskId: "task-failed",
      status: "failed",
      totalItems: 2,
      processedItems: 0,
      percent: 0,
      finishedAt: 2_000,
      error: "provider timeout",
    });

    const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")]);
    expect(node.querySelectorAll('[role="alert"]')).toHaveLength(1);
    expect(node.textContent).toContain("provider timeout");

    taskMock.actionError = "已有 AI 分析任务正在运行";
    mount(<AiSkillGroups skills={[skill("a", "Alpha"), skill("b", "Beta")]} onOpenSkill={vi.fn()} />);
    expect(node.querySelectorAll('[role="alert"]')).toHaveLength(1);
    expect(node.textContent).toContain("已有 AI 分析任务正在运行");
    expect(node.textContent).not.toContain("provider timeout");

    expect(button(node, "ai.start").disabled).toBe(false);
    await act(async () => {
      button(node, "ai.start").click();
    });
    expect(taskMock.start).toHaveBeenCalledWith(false);
  });

  it("clears_the_action_error_after_a_successful_retry", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({ totalSkills: 2, analyzedSkills: 0 }),
    );
    taskMock.actionError = "timeout";

    const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")]);
    await act(async () => {
      button(node, "ai.start").click();
    });
    expect(node.textContent).toContain("timeout");

    // Retry starts a real background task: running, then completed with the
    // newly saved groups and the action error cleared by the context.
    taskMock.actionError = null;
    taskMock.task = idleSnapshot({
      taskId: "task-1",
      status: "running",
      totalItems: 2,
      processedItems: 0,
      percent: 0,
      startedAt: 1_000,
    });
    await act(async () => {
      mount(<AiSkillGroups skills={[skill("a", "Alpha"), skill("b", "Beta")]} onOpenSkill={vi.fn()} />);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(node.textContent).not.toContain("timeout");
    expect(button(node, "ai.analyzing").disabled).toBe(true);

    taskMock.task = idleSnapshot({
      taskId: "task-1",
      status: "completed",
      totalItems: 2,
      processedItems: 2,
      percent: 100,
      startedAt: 1_000,
      finishedAt: 2_000,
    });
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({
        file: organizationFile({
          a: analysis("Writing", 90, "新摘要", "新理由"),
          b: analysis("Writing", 80, "第二摘要", "第二理由"),
        }),
        totalSkills: 2,
        analyzedSkills: 2,
      }),
    );
    await act(async () => {
      mount(<AiSkillGroups skills={[skill("a", "Alpha"), skill("b", "Beta")]} onOpenSkill={vi.fn()} />);
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(taskMock.start).toHaveBeenCalledTimes(1);
    expect(node.textContent).not.toContain("timeout");
    expect(node.querySelector('[role="alert"]')).toBeNull();
    expect(node.textContent).toContain("新摘要");
    expect(node.textContent).toContain("第二摘要");
    expect(node.textContent).toContain("已分析 2");
    expect(button(node, "ai.reanalyze").disabled).toBe(false);
  });

  it("shows_load_error_and_retries_when_button_clicked", async () => {
    vi.mocked(api.getAiOrganization)
      .mockRejectedValueOnce(new Error("disk busy"))
      .mockResolvedValueOnce(view({ totalSkills: 1, analyzedSkills: 0 }));

    const node = await renderGroups([skill("a", "Alpha")]);

    expect(node.textContent).toContain("ai.loadFailed");
    expect(node.textContent).toContain("disk busy");
    expect(hasButton(node, "ai.start")).toBe(false);

    await act(async () => {
      button(node, "ai.retry").click();
    });

    expect(api.getAiOrganization).toHaveBeenCalledTimes(2);
    expect(node.textContent).not.toContain("ai.loadFailed");
    expect(button(node, "ai.start")).toBeTruthy();
  });

  it.each([
    { analyzed: 0, total: 2, label: "ai.start", force: false },
    { analyzed: 1, total: 2, label: "ai.continue", force: false },
    { analyzed: 2, total: 2, label: "ai.reanalyze", force: true },
  ])("picks $label for $analyzed of $total", async ({ analyzed, total, label, force }) => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({ totalSkills: total, analyzedSkills: analyzed }),
    );

    const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")]);
    await act(async () => {
      button(node, label).click();
    });

    expect(taskMock.start).toHaveBeenCalledWith(force);
  });

  it("shows_empty_hint_without_analyze_button_when_no_skills", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(view({ totalSkills: 0, analyzedSkills: 0 }));

    const node = await renderGroups([]);

    expect(node.textContent).toContain("ai.empty");
    expect(hasButton(node, "ai.start")).toBe(false);
    expect(hasButton(node, "ai.continue")).toBe(false);
    expect(hasButton(node, "ai.reanalyze")).toBe(false);
  });

  it("disables_the_button_and_shows_progress_with_task_link_while_running", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({ totalSkills: 1, analyzedSkills: 0 }),
    );
    taskMock.task = idleSnapshot({
      taskId: "task-1",
      status: "running",
      totalItems: 1,
      processedItems: 0,
      percent: 40,
      startedAt: 1_000,
    });

    const node = await renderGroups([skill("a", "Alpha")]);

    const running = button(node, "ai.analyzing");
    expect(running.disabled).toBe(true);
    expect(node.textContent).toContain("后台运行中 40%");
    const link = node.querySelector<HTMLAnchorElement>('a[href="/tasks"]');
    expect(link).toBeTruthy();
    expect(link?.textContent).toBe("ai.openTask");

    await act(async () => {
      running.click();
    });
    expect(taskMock.start).not.toHaveBeenCalled();

    taskMock.task = idleSnapshot({
      taskId: "task-1",
      status: "completed",
      totalItems: 1,
      processedItems: 1,
      percent: 100,
      startedAt: 1_000,
      finishedAt: 2_000,
    });
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({
        file: organizationFile({ a: analysis("Writing", 91, "摘要内容", "理由内容") }),
        totalSkills: 1,
        analyzedSkills: 1,
      }),
    );
    await act(async () => {
      mount(<AiSkillGroups skills={[skill("a", "Alpha")]} onOpenSkill={vi.fn()} />);
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(button(node, "ai.reanalyze").disabled).toBe(false);
    expect(node.textContent).toContain("Writing");
    expect(node.textContent).toContain("摘要内容");
  });

  it("ignores_a_second_start_click_before_the_button_rerenders_as_disabled", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({ totalSkills: 1, analyzedSkills: 0 }),
    );

    const node = await renderGroups([skill("a", "Alpha")]);
    act(() => {
      const start = button(node, "ai.start");
      start.click();
      start.click();
    });

    expect(taskMock.start).toHaveBeenCalledTimes(1);
  });

  it("keeps_start_disabled_after_start_resolves_until_task_state_is_observed", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({ totalSkills: 1, analyzedSkills: 0 }),
    );
    let resolveStart!: () => void;
    taskMock.start.mockImplementation(
      () => new Promise<void>((resolve) => { resolveStart = resolve; }),
    );

    const node = await renderGroups([skill("a", "Alpha")]);
    await act(async () => {
      button(node, "ai.start").click();
    });
    expect(button(node, "ai.analyzing").disabled).toBe(true);

    // The invoke resolves before the task snapshot has rendered as running.
    await act(async () => {
      resolveStart();
      await Promise.resolve();
    });
    const pending = button(node, "ai.analyzing");
    expect(pending.disabled).toBe(true);
    act(() => pending.click());
    expect(taskMock.start).toHaveBeenCalledTimes(1);

    taskMock.task = idleSnapshot({
      taskId: "task-1",
      status: "running",
      totalItems: 1,
      processedItems: 0,
      percent: 0,
      startedAt: 1_000,
    });
    await act(async () => {
      mount(<AiSkillGroups skills={[skill("a", "Alpha")]} onOpenSkill={vi.fn()} />);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(button(node, "ai.analyzing").disabled).toBe(true);

    taskMock.task = idleSnapshot({
      taskId: "task-1",
      status: "completed",
      totalItems: 1,
      processedItems: 1,
      percent: 100,
      startedAt: 1_000,
      finishedAt: 2_000,
    });
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({
        file: organizationFile({ a: analysis("Writing", 91) }),
        totalSkills: 1,
        analyzedSkills: 1,
      }),
    );
    await act(async () => {
      mount(<AiSkillGroups skills={[skill("a", "Alpha")]} onOpenSkill={vi.fn()} />);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(button(node, "ai.reanalyze").disabled).toBe(false);
    expect(taskMock.start).toHaveBeenCalledTimes(1);
  });

  it.each([
    {
      label: "completed",
      status: "completed",
      analyzed: 2,
      buttonLabel: "ai.reanalyze",
      force: true,
      task: idleSnapshot({
        taskId: "task-old",
        status: "completed",
        totalItems: 2,
        processedItems: 2,
        percent: 100,
        startedAt: 1_000,
        finishedAt: 2_000,
      }),
    },
    {
      label: "failed",
      status: "failed",
      analyzed: 0,
      buttonLabel: "ai.start",
      force: false,
      task: idleSnapshot({
        taskId: "task-old",
        status: "failed",
        totalItems: 2,
        processedItems: 0,
        percent: 0,
        startedAt: 1_000,
        finishedAt: 2_000,
        error: "provider timeout",
      }),
    },
    {
      label: "failed-resume",
      status: "failed",
      analyzed: 1,
      buttonLabel: "ai.continue",
      force: false,
      task: idleSnapshot({
        taskId: "task-old",
        status: "failed",
        totalItems: 2,
        processedItems: 1,
        percent: 50,
        startedAt: 1_000,
        finishedAt: 2_000,
        error: "partial",
      }),
    },
  ])(
    "immediately shows analyzing and disables the button when starting from a $label snapshot",
    async ({ analyzed, buttonLabel, force, task }) => {
      taskMock.task = task;
      taskMock.actionError = null;
      vi.mocked(api.getAiOrganization).mockResolvedValue(
        view({ totalSkills: 2, analyzedSkills: analyzed }),
      );
      let resolveStart!: () => void;
      taskMock.start.mockImplementation(
        () => new Promise<void>((resolve) => { resolveStart = resolve; }),
      );

      const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")]);
      await act(async () => {
        button(node, buttonLabel).click();
      });

      expect(taskMock.start).toHaveBeenCalledTimes(1);
      expect(taskMock.start).toHaveBeenCalledWith(force);
      const pending = button(node, "ai.analyzing");
      expect(pending.disabled).toBe(true);
      act(() => pending.click());
      expect(taskMock.start).toHaveBeenCalledTimes(1);

      await act(async () => {
        resolveStart();
        await Promise.resolve();
      });
      expect(button(node, "ai.analyzing").disabled).toBe(true);
    },
  );

  it("does_not_refetch_when_initial_hydration_resolves_to_a_terminal_task", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({
        file: organizationFile({ a: analysis("Writing", 90) }),
        totalSkills: 1,
        analyzedSkills: 1,
      }),
    );
    taskMock.task = null;

    const node = await renderGroups([skill("a", "Alpha")]);
    expect(api.getAiOrganization).toHaveBeenCalledTimes(1);
    expect(node.textContent).toContain("Writing");

    // getAiTask resolves after the page already loaded its first snapshot.
    taskMock.task = idleSnapshot({
      taskId: "task-old",
      status: "completed",
      totalItems: 1,
      processedItems: 1,
      percent: 100,
      startedAt: 1_000,
      finishedAt: 2_000,
    });
    await act(async () => {
      mount(<AiSkillGroups skills={[skill("a", "Alpha")]} onOpenSkill={vi.fn()} />);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(api.getAiOrganization).toHaveBeenCalledTimes(1);

    // A later terminal transition is still a real refresh signal.
    taskMock.task = idleSnapshot({
      taskId: "task-new",
      status: "completed",
      totalItems: 1,
      processedItems: 1,
      percent: 100,
      startedAt: 1_000,
      finishedAt: 3_000,
    });
    await act(async () => {
      mount(<AiSkillGroups skills={[skill("a", "Alpha")]} onOpenSkill={vi.fn()} />);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(api.getAiOrganization).toHaveBeenCalledTimes(2);
  });

  it("refreshes_analysis_when_a_running_task_fails", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(view({ totalSkills: 2, analyzedSkills: 0 }));
    taskMock.task = idleSnapshot({
      taskId: "task-1",
      status: "running",
      totalItems: 2,
      processedItems: 0,
      percent: 0,
      startedAt: 1_000,
    });

    const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")]);
    expect(api.getAiOrganization).toHaveBeenCalledTimes(1);

    taskMock.task = idleSnapshot({
      taskId: "task-1",
      status: "failed",
      totalItems: 2,
      processedItems: 1,
      percent: 50,
      startedAt: 1_000,
      finishedAt: 2_000,
      error: "provider timeout",
    });
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({
        file: organizationFile({ a: analysis("Writing", 90, "部分摘要", "部分理由") }),
        totalSkills: 2,
        analyzedSkills: 1,
      }),
    );
    await act(async () => {
      mount(<AiSkillGroups skills={[skill("a", "Alpha"), skill("b", "Beta")]} onOpenSkill={vi.fn()} />);
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(api.getAiOrganization).toHaveBeenCalledTimes(2);
    expect(node.textContent).toContain("部分摘要");
    expect(node.textContent).toContain("provider timeout");
    expect(button(node, "ai.continue").disabled).toBe(false);
  });

  it("does_not_refetch_when_mounted_with_an_already_terminal_task", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({ totalSkills: 1, analyzedSkills: 1, file: organizationFile({ a: analysis("Writing", 90) }) }),
    );
    taskMock.task = idleSnapshot({
      taskId: "task-old",
      status: "completed",
      totalItems: 1,
      processedItems: 1,
      percent: 100,
      startedAt: 1_000,
      finishedAt: 2_000,
    });

    const node = await renderGroups([skill("a", "Alpha")]);
    await act(async () => {
      await Promise.resolve();
    });

    expect(api.getAiOrganization).toHaveBeenCalledTimes(1);
    expect(node.textContent).toContain("Writing");
  });

  it("ignores_a_pending_load_that_resolves_after_unmount", async () => {
    let resolveLoad!: (value: AiOrganizationView) => void;
    vi.mocked(api.getAiOrganization).mockImplementation(
      () => new Promise<AiOrganizationView>((res) => { resolveLoad = res; }),
    );

    const node = mount(<AiSkillGroups skills={[skill("a", "Alpha")]} onOpenSkill={vi.fn()} />);
    await act(async () => {});
    expect(node.textContent).toContain("ai.loading");
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    cleanup();
    expect(node.isConnected).toBe(false);

    await act(async () => {
      resolveLoad(view({ totalSkills: 1, analyzedSkills: 0 }));
    });

    expect(api.getAiOrganization).toHaveBeenCalledTimes(1);
    expect(errorSpy).not.toHaveBeenCalled();
  });

  it("renders_each_card_as_a_semantic_container_with_an_overlay_action_button", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({
        file: organizationFile({ a: analysis("Writing", 87, "摘要一", "理由一") }),
        totalSkills: 2,
        analyzedSkills: 1,
      }),
    );

    const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")]);
    const cases = [
      { action: skillButton(node, "Alpha"), name: "Alpha", visible: ["87 分", "摘要一", "理由一"] },
      { action: skillButton(node, "Beta"), name: "Beta", visible: ["ai.pending"] },
    ];

    for (const { action, name, visible } of cases) {
      expect(action.tagName).toBe("BUTTON");
      expect(action.getAttribute("type")).toBe("button");
      expect(action.querySelector("div, h3, p, button")).toBeNull();
      expect(action.textContent).toBe("");

      const labelId = action.getAttribute("aria-labelledby");
      expect(labelId).toBeTruthy();
      const heading = node.querySelector(`[id="${labelId}"]`);
      expect(heading).toBeTruthy();
      expect(heading?.tagName).toBe("H3");
      expect(heading?.textContent).toBe(name);

      const card = action.closest("article");
      expect(card).toBeTruthy();
      expect(card?.contains(heading!)).toBe(true);
      expect(card?.querySelectorAll("button")).toHaveLength(1);
      for (const text of visible) expect(card?.textContent).toContain(text);

      expect(action.className).toContain("absolute inset-0");
      expect(action.className).toContain("focus-visible:ring-2");
      expect(action.className).toContain("focus-visible:ring-accent");
      action.focus();
      expect(document.activeElement).toBe(action);
    }
  });

  it("opens_a_skill_when_its_card_is_clicked_and_marks_unanalyzed_skills_pending", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({
        file: organizationFile({ a: analysis("Writing", 87, "摘要一", "理由一") }),
        totalSkills: 2,
        analyzedSkills: 1,
      }),
    );
    const onOpenSkill = vi.fn();

    const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")], onOpenSkill);

    expect(node.textContent).not.toContain("__unclassified__");
    expect(node.textContent).toContain("ai.unclassified");
    expect(node.textContent).toContain("87 分");
    expect(node.textContent).toContain("ai.pending");
    expect(node.textContent).toContain("摘要一");
    expect(node.textContent).toContain("理由一");

    const alphaCard = skillButton(node, "Alpha");
    const betaCard = skillButton(node, "Beta");
    act(() => alphaCard.click());
    expect(onOpenSkill).toHaveBeenCalledWith("a");
    act(() => betaCard.click());
    expect(onOpenSkill).toHaveBeenLastCalledWith("b");
  });
});
