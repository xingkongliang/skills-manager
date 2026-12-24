// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import type { AiOrganizationView, AiTaskSnapshot, ManagedSkill, Preset } from "../lib/tauri";
import { MySkills } from "./MySkills";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  openDetail: vi.fn(),
  location: { pathname: "/my-skills", search: "" },
  start: vi.fn(),
  task: null as AiTaskSnapshot | null,
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
}));
vi.mock("react-router-dom", () => ({
  useNavigate: () => vi.fn(),
  useLocation: () => mocks.location,
}));
vi.mock("../components/SkillDetailPanel", () => ({ SkillDetailPanel: () => null }));
vi.mock("../context/AppContext", () => ({ useApp: () => app }));
vi.mock("../context/AiTaskContext", () => ({
  useAiTask: () => ({
    task: mocks.task,
    actionError: null,
    start: mocks.start,
    cancel: vi.fn(),
    refresh: vi.fn(),
    loading: false,
  }),
}));

const skills: ManagedSkill[] = ["alpha", "beta"].map((id) => ({
  id, name: id, description: id, source_type: "git", source_ref: "https://example.com/skills",
  source_ref_resolved: null, source_subpath: null, source_branch: null,
  source_revision: null, remote_revision: null, update_status: "update_available",
  last_checked_at: null, last_check_error: null, central_path: `/fixture/${id}`,
  enabled: true, created_at: 0, updated_at: 0, status: "ok", targets: [],
  preset_ids: ["preset"], tags: [], note: "",
}));
const preset = { id: "preset", name: "Test", skill_count: 2 } as Preset;
const app = {
  presets: [preset],
  managedSkills: skills, tools: [], projects: [], detailSkillId: null,
  openSkillDetailById: mocks.openDetail, closeSkillDetail: vi.fn(),
  refreshPresets: vi.fn(), refreshManagedSkills: vi.fn(), refreshTools: vi.fn(), refreshProjects: vi.fn(),
};

beforeEach(() => {
  vi.clearAllMocks();
  mocks.location.pathname = "/my-skills";
  mocks.location.search = "";
  mocks.task = null;
  mocks.start.mockResolvedValue(undefined);
  mocks.invoke.mockImplementation(async (cmd: string) => {
    if (cmd === "get_settings" || cmd === "git_backup_status") return null;
    return [];
  });
});
afterEach(() => { cleanup(); localStorage.clear(); vi.restoreAllMocks(); });

async function render(mode: "grid" | "list", page = <MySkills preset={preset} />) {
  localStorage.setItem("skills-manager.skillViewMode", mode);
  const node = mount(page);
  await act(async () => {});
  return node;
}

function click(element: HTMLElement) { act(() => element.click()); }
async function key(element: HTMLElement, code: string) {
  await act(async () => {
    element.dispatchEvent(new KeyboardEvent("keydown", { key: code === "Space" ? " " : code, code, bubbles: true }));
    await new Promise((resolve) => setTimeout(resolve, 30));
  });
}

/** jsdom has no layout; dragging needs one: a column of cards 100px tall. */
function stackVertically(wrappers: HTMLElement[]) {
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const index = wrappers.indexOf(this);
    return { x: 0, y: Math.max(index, 0) * 100, top: Math.max(index, 0) * 100,
      left: 0, right: 200, bottom: (Math.max(index, 0) + 1) * 100, width: 200, height: 100,
      toJSON: () => ({}) };
  });
}

describe.each(["grid", "list"] as const)("MySkills %s accessibility", (mode) => {
  it("keeps update and more buttons outside the sortable button role", async () => {
    const node = await render(mode);
    const handles = node.querySelectorAll<HTMLElement>('[title="mySkills.dragToReorder"]');
    expect(handles).toHaveLength(2);
    for (const handle of handles) {
      expect(handle.getAttribute("role")).toBe("button");
      expect(handle.tabIndex).toBe(0);
      expect(handle.getAttribute("aria-describedby")).toBeTruthy();
    }
    const more = node.querySelector<HTMLElement>('[aria-label="mySkills.moreActions"]')!;
    const card = more.closest(".app-panel")!;
    expect(card.querySelectorAll("button").length).toBeGreaterThanOrEqual(3);
    for (const button of card.querySelectorAll("button")) {
      expect(button.parentElement?.closest('[role="button"]')).toBeNull();
    }
    click(handles[0]);
    expect(mocks.openDetail).not.toHaveBeenCalled();
  });

  it("has the preset's switches only on the page of a preset", async () => {
    expect((await render(mode)).querySelectorAll('[role="switch"]')).toHaveLength(2);
    cleanup();
    const library = await render(mode, <MySkills />);
    expect(library.querySelectorAll('[role="switch"]')).toHaveLength(0);
    expect(library.querySelectorAll('[title="Test"]')).toHaveLength(2);
    expect(library.querySelectorAll('[title="mySkills.notDeployed"]')).toHaveLength(2);
  });

  it("does not send writes or remove a skill when deletion is declined", async () => {
    const node = await render(mode);
    click(node.querySelector<HTMLElement>('[aria-label="mySkills.moreActions"]')!);
    click(Array.from(node.querySelectorAll("button")).find((b) => b.textContent === "common.delete")!);
    expect(node.textContent).toContain("mySkills.deleteConfirm");
    mocks.invoke.mockClear();
    click(Array.from(node.querySelectorAll("button")).find((b) => b.textContent === "common.cancel")!);
    await act(async () => {});
    expect(node.textContent).not.toContain("mySkills.deleteConfirm");
    expect(mocks.invoke).not.toHaveBeenCalled();
    expect(node.querySelectorAll('[aria-label="mySkills.moreActions"]')).toHaveLength(2);
    expect(mocks.openDetail).not.toHaveBeenCalled();
  });

  it("sorts with Space, ArrowDown, Space from the focused handle", async () => {
    const node = await render(mode);
    const handles = node.querySelectorAll<HTMLElement>('[title="mySkills.dragToReorder"]');
    const wrappers = Array.from(handles, (h) => h.closest(".app-panel")!.parentElement!);
    stackVertically(wrappers);
    handles[0].focus();
    await key(handles[0], "Space");
    expect(handles[0].getAttribute("aria-pressed")).toBe("true");
    await key(handles[0], "ArrowDown");
    await key(handles[0], "Space");
    expect(mocks.invoke).toHaveBeenCalledWith("reorder_preset_skills", { presetId: "preset", skillIds: ["beta", "alpha"] });
    expect(mocks.openDetail).not.toHaveBeenCalled();
  });
});

describe("the order on a preset's page", () => {
  const names = (node: HTMLElement) =>
    Array.from(node.querySelectorAll(".app-panel h3"), (h) => h.textContent);

  /** alpha and gamma are in the preset, beta is not; switches take effect. */
  function membersOf(ids: Set<string>) {
    app.managedSkills = ["alpha", "beta", "gamma"].map((id) => ({
      ...skills[0], id, name: id, preset_ids: ids.has(id) ? ["preset"] : [],
    }));
  }

  afterEach(() => { app.managedSkills = skills; });

  it("keeps every card where it is when a switch is used, until the page is opened again", async () => {
    const members = new Set(["gamma", "alpha"]);
    membersOf(members);
    mocks.invoke.mockImplementation(async (cmd: string, args?: { skillId: string }) => {
      if (cmd === "get_settings" || cmd === "git_backup_status") return null;
      if (cmd === "get_preset_skill_order") return ["gamma", "alpha"].concat("beta").filter((id) => members.has(id));
      if (cmd === "remove_skill_from_preset") members.delete(args!.skillId);
      if (cmd === "add_skill_to_preset") members.add(args!.skillId);
      membersOf(members);
      return [];
    });
    const node = await render("list");
    expect(names(node)).toEqual(["gamma", "alpha", "beta"]);

    const flip = async (index: number) => {
      await act(async () => { node.querySelectorAll<HTMLElement>('[role="switch"]')[index].click(); });
      await render("list"); // the app's own refresh
    };
    await flip(0); // gamma leaves the preset
    await flip(2); // beta joins it
    expect([...members].sort()).toEqual(["alpha", "beta"]);
    expect(names(node)).toEqual(["gamma", "alpha", "beta"]);
    expect(Array.from(node.querySelectorAll('[role="switch"]'), (s) => s.getAttribute("aria-checked")))
      .toEqual(["false", "true", "true"]);

    cleanup();
    expect(names(await render("list"))).toEqual(["alpha", "beta", "gamma"]);
  });

  it("drops a card on one that was just switched off", async () => {
    // Shown as alpha, beta, gamma; beta is off but still in between.
    membersOf(new Set(["alpha", "beta", "gamma"]));
    mocks.invoke.mockImplementation(async (cmd: string) =>
      cmd === "get_settings" || cmd === "git_backup_status" ? null
        : cmd === "get_preset_skill_order" ? ["alpha", "beta", "gamma"] : []);
    const node = await render("list");
    await act(async () => { node.querySelectorAll<HTMLElement>('[role="switch"]')[1].click(); });
    membersOf(new Set(["alpha", "gamma"]));
    // Installed and added to the preset from the command line meanwhile.
    app.managedSkills = [...app.managedSkills, { ...skills[0], id: "new", name: "new" }];
    await render("list");
    const handles = node.querySelectorAll<HTMLElement>('[title="mySkills.dragToReorder"]');
    stackVertically(Array.from(handles, (h) => h.closest(".app-panel")!.parentElement!));
    handles[2].focus();
    await key(handles[2], "Space");
    await key(handles[2], "ArrowUp"); // onto beta
    await key(handles[2], "Space");
    expect(mocks.invoke).toHaveBeenCalledWith("reorder_preset_skills", { presetId: "preset", skillIds: ["alpha", "gamma", "new"] });
  });

  it("keeps the place of members that a filter hides", async () => {
    membersOf(new Set(["alpha", "beta", "gamma"]));
    app.managedSkills = app.managedSkills.map((s) => ({ ...s, tags: s.id === "alpha" ? [] : ["shown"] }));
    mocks.invoke.mockImplementation(async (cmd: string) =>
      cmd === "get_settings" || cmd === "git_backup_status" ? null
        : cmd === "get_preset_skill_order" ? ["alpha", "beta", "gamma"]
          : cmd === "get_all_tags" ? ["shown"] : []);
    const node = await render("list");
    click(Array.from(node.querySelectorAll("button")).find((b) => b.textContent === "shown")!);
    expect(names(node)).toEqual(["beta", "gamma"]);
    const handles = node.querySelectorAll<HTMLElement>('[title="mySkills.dragToReorder"]');
    stackVertically(Array.from(handles, (h) => h.closest(".app-panel")!.parentElement!));
    handles[1].focus();
    await key(handles[1], "Space");
    await key(handles[1], "ArrowUp");
    await key(handles[1], "Space");
    expect(mocks.invoke).toHaveBeenCalledWith("reorder_preset_skills", { presetId: "preset", skillIds: ["alpha", "gamma", "beta"] });
  });
});

it("shows the user's note in the list, with the description on hover", async () => {
  app.managedSkills = [{ ...skills[0], note: "做前端时用" }, skills[1]];
  const node = await render("list", <MySkills />);
  app.managedSkills = skills;
  const lines = node.querySelectorAll<HTMLElement>(".app-panel h3[title] + p");
  expect(Array.from(lines, (p) => [p.textContent, p.title])).toEqual([["做前端时用", "alpha"], ["beta", ""]]);
});

describe("AI grouping", () => {
  const aiView: AiOrganizationView = {
    file: {
      schemaVersion: 1,
      customPrompt: "",
      updatedAt: 0,
      skills: {
        alpha: {
          category: "Writing",
          score: 90,
          summary: "摘要",
          reason: "理由",
          model: "test-model",
          analyzedAt: 1_700_000_000_000,
        },
      },
    },
    totalSkills: 2,
    analyzedSkills: 1,
    estimatedTokens: 10,
    estimatedBatches: 1,
    enabled: true,
  };

  function mockAiView() {
    mocks.invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "get_settings" || cmd === "git_backup_status") return null;
      if (cmd === "get_ai_organization") return aiView;
      return [];
    });
  }

  function aiGroupingButton(node: HTMLElement) {
    return Array.from(node.querySelectorAll<HTMLButtonElement>("button")).find(
      (candidate) => candidate.textContent === "mySkills.aiGrouping",
    );
  }

  it("keeps_ai_and_source_grouping_mutually_exclusive_when_switched", async () => {
    mockAiView();
    const node = await render("grid", <MySkills />);
    const aiButton = () => aiGroupingButton(node);
    const sourceButton = () =>
      node.querySelector<HTMLButtonElement>('[aria-label="mySkills.groupBySource"]');
    expect(aiButton()).toBeTruthy();
    expect(sourceButton()).toBeTruthy();
    expect(aiButton()?.getAttribute("aria-pressed")).toBe("false");
    expect(sourceButton()?.getAttribute("aria-pressed")).toBe("false");

    await act(async () => {
      aiButton()?.click();
    });
    expect(mocks.invoke).toHaveBeenCalledWith("get_ai_organization");
    expect(aiButton()?.getAttribute("aria-pressed")).toBe("true");
    expect(sourceButton()?.getAttribute("aria-pressed")).toBe("false");
    expect(node.textContent).toContain("Writing");
    expect(node.textContent).toContain("摘要");
    expect(node.textContent).toContain("ai.pending");
    expect(node.querySelectorAll('[aria-label="mySkills.moreActions"]')).toHaveLength(0);

    await act(async () => {
      aiButton()?.click();
    });
    expect(aiButton()?.getAttribute("aria-pressed")).toBe("false");
    expect(sourceButton()?.getAttribute("aria-pressed")).toBe("false");
    expect(node.textContent).not.toContain("Writing");
    expect(node.querySelectorAll('[aria-label="mySkills.moreActions"]')).toHaveLength(2);

    await act(async () => {
      sourceButton()?.click();
    });
    expect(aiButton()?.getAttribute("aria-pressed")).toBe("false");
    expect(sourceButton()?.getAttribute("aria-pressed")).toBe("true");
    expect(node.textContent).not.toContain("Writing");
    expect(node.textContent).not.toContain("ai.pending");
    expect(node.textContent).not.toContain("ai.analyzing");
    expect(node.textContent).toContain("example.com/skills");

    await act(async () => {
      aiButton()?.click();
    });
    expect(aiButton()?.getAttribute("aria-pressed")).toBe("true");
    expect(sourceButton()?.getAttribute("aria-pressed")).toBe("false");
    expect(node.textContent).toContain("Writing");
    expect(node.textContent).toContain("摘要");
    expect(node.textContent).not.toContain("example.com/skills");

    await act(async () => {
      sourceButton()?.click();
    });
    expect(aiButton()?.getAttribute("aria-pressed")).toBe("false");
    expect(sourceButton()?.getAttribute("aria-pressed")).toBe("true");
    expect(node.textContent).not.toContain("Writing");

    await act(async () => {
      sourceButton()?.click();
    });
    expect(aiButton()?.getAttribute("aria-pressed")).toBe("false");
    expect(sourceButton()?.getAttribute("aria-pressed")).toBe("false");
    expect(node.querySelectorAll('[aria-label="mySkills.moreActions"]')).toHaveLength(2);
  });

  it("applies_the_current_search_filter_to_ai_groups", async () => {
    mockAiView();
    const node = await render("grid", <MySkills />);
    await act(async () => {
      aiGroupingButton(node)?.click();
    });
    expect(node.textContent).toContain("Writing");

    const search = node.querySelector<HTMLInputElement>('input[type="text"]')!;
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
      setter?.call(search, "beta");
      search.dispatchEvent(new Event("input", { bubbles: true }));
    });

    expect(node.textContent).toContain("beta");
    expect(node.textContent).not.toContain("alpha");
    expect(node.textContent).not.toContain("Writing");
  });

  it("does_not_show_ai_groups_without_the_query", async () => {
    mockAiView();
    const node = await render("grid", <MySkills />);
    expect(aiGroupingButton(node)?.getAttribute("aria-pressed")).toBe("false");
    expect(node.textContent).not.toContain("Writing");
    expect(mocks.invoke).not.toHaveBeenCalledWith("get_ai_organization");
  });

  it("opens_ai_groups_directly_from_the_group_ai_query", async () => {
    mockAiView();
    mocks.location.search = "?group=ai";
    const node = await render("grid", <MySkills />);

    expect(mocks.invoke).toHaveBeenCalledWith("get_ai_organization");
    expect(aiGroupingButton(node)?.getAttribute("aria-pressed")).toBe("true");
    expect(node.querySelector('[aria-label="mySkills.groupBySource"]')?.getAttribute("aria-pressed"))
      .toBe("false");
    expect(node.textContent).toContain("Writing");
    expect(node.textContent).toContain("摘要");
  });

  it("reacts_to_the_group_ai_query_changing_after_render", async () => {
    mockAiView();
    const node = await render("grid", <MySkills />);
    expect(node.textContent).not.toContain("Writing");

    mocks.location.search = "?group=ai";
    await act(async () => {
      mount(<MySkills />);
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(aiGroupingButton(node)?.getAttribute("aria-pressed")).toBe("true");
    expect(node.textContent).toContain("Writing");

    await act(async () => {
      aiGroupingButton(node)?.click();
    });
    expect(aiGroupingButton(node)?.getAttribute("aria-pressed")).toBe("false");
    expect(node.textContent).not.toContain("Writing");

    await act(async () => {
      aiGroupingButton(node)?.click();
    });
    expect(aiGroupingButton(node)?.getAttribute("aria-pressed")).toBe("true");
    expect(node.textContent).toContain("Writing");
  });
});
