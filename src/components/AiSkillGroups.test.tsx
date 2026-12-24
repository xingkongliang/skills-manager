// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cleanup, mount } from "../test-utils/mount";
import * as api from "../lib/tauri";
import type {
  AiOrganizationFile,
  AiOrganizationView,
  AiSkillAnalysis,
  ManagedSkill,
} from "../lib/tauri";
import { AiSkillGroups } from "./AiSkillGroups";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) => {
      const formats: Record<string, string> = {
        "ai.score": "{{score}} 分",
        "ai.total": "总计 {{count}}",
        "ai.analyzed": "已分析 {{count}}",
        "ai.tokens": "估算 {{count}} tokens",
        "ai.batches": "{{count}} 个批次",
      };
      const template = formats[key] ?? key;
      if (!opts) return template;
      return template.replace(/\{\{(\w+)\}\}/g, (_, name: string) => String(opts[name] ?? ""));
    },
  }),
}));

vi.mock("../lib/tauri", () => ({
  getAiOrganization: vi.fn(),
  organizeSkills: vi.fn(),
}));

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
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("AiSkillGroups", () => {
  it("starts_analysis_and_renders_groups_after_organize", async () => {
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
    vi.mocked(api.organizeSkills).mockResolvedValue(organized);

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

    expect(api.organizeSkills).toHaveBeenCalledTimes(1);
    expect(api.organizeSkills).toHaveBeenCalledWith(false);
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
    expect(api.organizeSkills).not.toHaveBeenCalled();
    expect(node.textContent).toContain("ai.unclassified");
    expect(node.textContent).toContain("ai.pending");
  });

  it("keeps_old_view_and_shows_error_when_analysis_fails", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({
        file: organizationFile({ a: analysis("Writing", 90, "旧摘要", "旧理由") }),
        totalSkills: 2,
        analyzedSkills: 1,
      }),
    );
    vi.mocked(api.organizeSkills).mockRejectedValue(new Error("network down"));

    const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")]);
    expect(node.textContent).toContain("旧摘要");

    await act(async () => {
      button(node, "ai.continue").click();
    });

    expect(api.organizeSkills).toHaveBeenCalledWith(false);
    expect(node.textContent).toContain("ai.analyzeFailed");
    expect(node.textContent).toContain("network down");
    expect(node.textContent).toContain("Writing");
    expect(node.textContent).toContain("旧摘要");
    expect(node.textContent).toContain("旧理由");
    expect(node.textContent).toContain("ai.pending");
    expect(button(node, "ai.continue").disabled).toBe(false);
  });

  it("clears_the_analysis_error_after_a_successful_retry", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({ totalSkills: 2, analyzedSkills: 0 }),
    );
    vi.mocked(api.organizeSkills)
      .mockRejectedValueOnce(new Error("timeout"))
      .mockResolvedValueOnce(
        view({
          file: organizationFile({ a: analysis("Writing", 90, "新摘要", "新理由") }),
          totalSkills: 2,
          analyzedSkills: 2,
        }),
      );

    const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")]);
    await act(async () => {
      button(node, "ai.start").click();
    });
    expect(node.textContent).toContain("ai.analyzeFailed");
    expect(node.textContent).toContain("timeout");

    await act(async () => {
      button(node, "ai.start").click();
    });

    expect(api.organizeSkills).toHaveBeenCalledTimes(2);
    expect(node.textContent).not.toContain("ai.analyzeFailed");
    expect(node.textContent).not.toContain("timeout");
    expect(node.textContent).toContain("新摘要");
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
    vi.mocked(api.organizeSkills).mockResolvedValue(
      view({ totalSkills: total, analyzedSkills: total }),
    );

    const node = await renderGroups([skill("a", "Alpha"), skill("b", "Beta")]);
    await act(async () => {
      button(node, label).click();
    });

    expect(api.organizeSkills).toHaveBeenCalledWith(force);
  });

  it("shows_empty_hint_without_analyze_button_when_no_skills", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(view({ totalSkills: 0, analyzedSkills: 0 }));

    const node = await renderGroups([]);

    expect(node.textContent).toContain("ai.empty");
    expect(hasButton(node, "ai.start")).toBe(false);
    expect(hasButton(node, "ai.continue")).toBe(false);
    expect(hasButton(node, "ai.reanalyze")).toBe(false);
  });

  it("disables_the_button_and_shows_analyzing_while_running", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({ totalSkills: 1, analyzedSkills: 0 }),
    );
    let resolve!: (value: AiOrganizationView) => void;
    vi.mocked(api.organizeSkills).mockImplementation(
      () => new Promise<AiOrganizationView>((res) => { resolve = res; }),
    );

    const node = await renderGroups([skill("a", "Alpha")]);
    act(() => {
      button(node, "ai.start").click();
    });

    const running = button(node, "ai.analyzing");
    expect(running.disabled).toBe(true);

    await act(async () => {
      resolve(
        view({
          file: organizationFile({ a: analysis("Writing", 91, "摘要内容", "理由内容") }),
          totalSkills: 1,
          analyzedSkills: 1,
        }),
      );
    });

    expect(button(node, "ai.reanalyze").disabled).toBe(false);
    expect(node.textContent).toContain("Writing");
  });

  it("ignores_a_second_start_click_before_the_button_rerenders_as_disabled", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({ totalSkills: 1, analyzedSkills: 0 }),
    );
    vi.mocked(api.organizeSkills).mockResolvedValue(
      view({
        file: organizationFile({ a: analysis("Writing", 91, "摘要内容", "理由内容") }),
        totalSkills: 1,
        analyzedSkills: 1,
      }),
    );

    const node = await renderGroups([skill("a", "Alpha")]);
    act(() => {
      const start = button(node, "ai.start");
      start.click();
      start.click();
    });

    expect(api.organizeSkills).toHaveBeenCalledTimes(1);
    await act(async () => {});
    expect(node.textContent).toContain("Writing");
  });

  it("ignores_a_pending_analysis_that_resolves_after_unmount", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({ totalSkills: 1, analyzedSkills: 0 }),
    );
    let resolve!: (value: AiOrganizationView) => void;
    vi.mocked(api.organizeSkills).mockImplementation(
      () => new Promise<AiOrganizationView>((res) => { resolve = res; }),
    );

    const node = await renderGroups([skill("a", "Alpha")]);
    act(() => {
      button(node, "ai.start").click();
    });
    expect(node.textContent).toContain("ai.analyzing");
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    cleanup();

    await act(async () => {
      resolve(
        view({
          file: organizationFile({ a: analysis("Writing", 91, "迟到摘要", "迟到理由") }),
          totalSkills: 1,
          analyzedSkills: 1,
        }),
      );
    });

    expect(node.textContent).not.toContain("迟到摘要");
    expect(errorSpy).not.toHaveBeenCalled();
  });

  it("ignores_a_pending_analysis_that_rejects_after_unmount", async () => {
    vi.mocked(api.getAiOrganization).mockResolvedValue(
      view({ totalSkills: 1, analyzedSkills: 0 }),
    );
    let reject!: (reason: unknown) => void;
    vi.mocked(api.organizeSkills).mockImplementation(
      () => new Promise<AiOrganizationView>((_res, rej) => { reject = rej; }),
    );

    const node = await renderGroups([skill("a", "Alpha")]);
    act(() => {
      button(node, "ai.start").click();
    });
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    cleanup();

    await act(async () => {
      reject(new Error("late failure"));
    });

    expect(node.textContent).not.toContain("ai.analyzeFailed");
    expect(node.textContent).not.toContain("late failure");
    expect(errorSpy).not.toHaveBeenCalled();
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
