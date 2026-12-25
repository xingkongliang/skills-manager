// @vitest-environment jsdom
import { act, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import type { ManagedSkill, Preset, ToolInfo } from "../lib/tauri";
import { forgetSessionState } from "../hooks/useSessionState";
import { MySkills } from "./MySkills";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), openDetail: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("react-router-dom", () => ({ useNavigate: () => vi.fn() }));
vi.mock("../components/SkillDetailPanel", () => ({ SkillDetailPanel: () => null }));
vi.mock("../context/AppContext", () => ({
  useOptionalApp: () => null,
  useApp: () => {
    const [heldBack, setHeldBack] = useState(app.heldBack);
    return { ...app, heldBack, setHeldBack };
  },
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
  heldBack: { ids: [] as string[], presetId: null as string | null },
  presets: [preset],
  managedSkills: skills, tools: [] as ToolInfo[], projects: [], detailSkillId: null,
  openSkillDetailById: mocks.openDetail, closeSkillDetail: vi.fn(),
  refreshPresets: vi.fn(), refreshManagedSkills: vi.fn(), refreshTools: vi.fn(), refreshProjects: vi.fn(),
};

beforeEach(() => {
  vi.clearAllMocks();
  mocks.invoke.mockImplementation(async (cmd: string) => {
    if (cmd === "get_settings" || cmd === "git_backup_status") return null;
    return [];
  });
});
afterEach(() => { cleanup(); localStorage.clear(); forgetSessionState(""); vi.restoreAllMocks(); });

async function render(mode: "grid" | "list", page = <MySkills preset={preset} />) {
  localStorage.setItem("skills-manager.skillViewMode", mode);
  const node = mount(page);
  await act(async () => {});
  return node;
}

const button = (node: HTMLElement, text: string) =>
  Array.from(node.querySelectorAll("button")).find((b) => b.textContent === text);
const shown = (node: HTMLElement) =>
  ["alpha", "beta"].filter((name) => node.textContent!.includes(name));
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

  it("keeps the update pill in its place while selecting, but as a label", async () => {
    const node = await render(mode);
    const pills = () => [...node.querySelectorAll(".app-panel *")].filter((e) =>
      e.childElementCount <= 1 && /^mySkills\.update(Actions\.update|Status\.available)$/.test(e.textContent ?? ""));
    const place = () => pills().map((pill) => [...pill.parentElement!.parentElement!.children].indexOf(pill.parentElement!));
    expect(pills().map((pill) => pill.tagName)).toEqual(["BUTTON", "BUTTON"]);
    const before = place();
    click([...node.querySelectorAll("button")].find((b) => b.textContent === "mySkills.selectMode")!);
    expect(pills().map((pill) => pill.tagName)).toEqual(["SPAN", "SPAN"]);
    expect(place()).toEqual(before);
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
      if (cmd === "remove_skill_from_preset") { members.delete(args!.skillId); membersOf(members); }
      if (cmd === "add_skill_to_preset") { members.add(args!.skillId); membersOf(members); }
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

describe("adding a preset to agents from its page", () => {
  beforeEach(() => {
    app.tools = [["codex", ["cursor"]], ["cursor", []], ["amp", []]].map(([key, read_by]) => ({
      key, display_name: `name-${key}`, installed: true, enabled: true, read_by, also_reads: [],
    } as unknown as ToolInfo));
  });
  afterEach(() => { app.tools = []; });

  it("sends the whole preset to the agents picked, naming who else gets it", async () => {
    const node = await render("grid");
    click(button(node, "presetActions.addToAgents")!);
    const dialog = node.querySelector<HTMLElement>(".fixed")!;
    const agent = (name: string) =>
      Array.from(dialog.querySelectorAll("button")).find((b) => b.textContent!.startsWith(name))!;
    click(agent("name-amp"));
    expect(dialog.textContent).not.toContain("presetActions.sharedMessage");
    click(agent("name-codex"));
    expect(dialog.textContent).toContain("presetActions.sharedMessage");
    await act(async () => button(dialog, "presetActions.add")!.click());
    expect(mocks.invoke).toHaveBeenCalledWith("add_preset_to_agents", { presetId: "preset", agents: ["codex", "amp"] });
    expect(node.querySelector(".fixed")).toBeNull();
    expect(app.refreshManagedSkills).toHaveBeenCalled();
  });

  it("says what is in the way once the dialog has closed", async () => {
    const respond = mocks.invoke.getMockImplementation()!;
    mocks.invoke.mockImplementation(async (cmd: string) => {
      if (cmd !== "add_preset_to_agents") return respond(cmd);
      throw { kind: "target_conflict", message: "", details: { conflicts: [{ path: "/fixture/agent/alpha", reason: "" }] } };
    });
    const node = await render("grid");
    click(button(node, "presetActions.addToAgents")!);
    click(Array.from(node.querySelectorAll<HTMLElement>(".fixed button")).find((b) => b.textContent!.startsWith("name-amp"))!);
    await act(async () => button(node.querySelector(".fixed")!, "presetActions.add")!.click());
    expect(node.querySelectorAll(".fixed")).toHaveLength(1);
    expect(node.textContent).toContain("/fixture/agent/alpha");
  });

  it("is not offered in the library, nor usable for an empty preset", async () => {
    expect(button(await render("grid", <MySkills />), "presetActions.addToAgents")).toBeUndefined();
    cleanup();
    const node = await render("grid", <MySkills preset={{ ...preset, skill_count: 0 }} />);
    expect(button(node, "presetActions.addToAgents")!.disabled).toBe(true);
  });
});

it("shows the user's note in the list, with the description on hover", async () => {
  app.managedSkills = [{ ...skills[0], note: "做前端时用" }, skills[1]];
  const node = await render("list", <MySkills />);
  app.managedSkills = skills;
  const lines = node.querySelectorAll<HTMLElement>(".app-panel h3[title] + p");
  expect(Array.from(lines, (p) => [p.textContent, p.title])).toEqual([["做前端时用", "alpha"], ["beta", ""]]);
});

describe("updates", () => {
  const listed = (node: HTMLElement) =>
    Array.from(node.querySelectorAll("li")).map((row) => row.querySelector("span")!.textContent);

  /** Every update is held back until it is approved. Returns the approved ids. */
  function holdBack(ids: string[]) {
    const approved: string[] = [];
    mocks.invoke.mockImplementation(
      async (cmd: string, args?: { skillId: string; approvedRemovals?: string }) => {
        if (cmd === "get_settings" || cmd === "git_backup_status") return null;
        if (cmd === "batch_update_skills") {
          return { refreshed: 0, unchanged: 0, source_gone: [], failed: [], kept_copies: [], held_back_ids: ids };
        }
        if (cmd !== "update_skill") return [];
        const result = { skill: skills[0], content_changed: true, removal_approval: "ok", kept_copies: [] };
        if (!args?.approvedRemovals) {
          return { ...result, pending_removals: [{ path: "mine.txt", kind: "removed" }] };
        }
        approved.push(args.skillId);
        return { ...result, pending_removals: [] };
      }
    );
    return approved;
  }

  afterEach(() => { app.managedSkills = skills; app.heldBack = { ids: [], presetId: null }; });

  it("lists every skill a batch left alone and goes through them one by one (#787)", async () => {
    const ids = ["a", "b", "c", "d", "e"];
    app.managedSkills = ids.map((id) => ({ ...skills[0], id, name: id }));
    const approved = holdBack(ids);
    const node = await render("grid", <MySkills />);
    await act(async () => button(node, "mySkills.updateActions.updateAvailable")!.click());
    expect(listed(node)).toEqual(ids);

    await act(async () => node.querySelectorAll<HTMLElement>("li button")[3].click());
    expect(node.textContent).toContain("mine.txt");
    expect(approved).toEqual([]);
    expect(listed(node)).toEqual(ids);

    await act(async () => button(node, "mySkills.updateActions.removalConfirm")!.click());
    expect(approved).toEqual(["d"]);
    expect(listed(node)).toEqual(["a", "b", "c", "e"]);
  });

  it("closes only the confirmation on Escape", async () => {
    holdBack(["alpha"]);
    const escape = () =>
      act(async () => { window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })); });
    const node = await render("grid", <MySkills />);
    await act(async () => button(node, "mySkills.updateActions.updateAvailable")!.click());
    await act(async () => node.querySelector<HTMLElement>("li button")!.click());
    await escape();
    expect(node.textContent).not.toContain("mine.txt");
    expect(listed(node)).toEqual(["alpha"]);
    await escape();
    expect(listed(node)).toEqual([]);
  });

  it("asks again when the files changed after the question", async () => {
    holdBack(["alpha"]);
    const respond = mocks.invoke.getMockImplementation()!;
    mocks.invoke.mockImplementation((cmd: string, args?: { skillId: string }) =>
      respond(cmd, args && { skillId: args.skillId })
    );
    const node = await render("grid", <MySkills />);
    await act(async () => button(node, "mySkills.updateActions.updateAvailable")!.click());
    await act(async () => node.querySelector<HTMLElement>("li button")!.click());
    await act(async () => button(node, "mySkills.updateActions.removalConfirm")!.click());
    expect(node.textContent).toContain("mine.txt");
  });

  it("lists them only on the page the batch was started on", async () => {
    app.heldBack = { ids: ["alpha"], presetId: null };
    expect(listed(await render("grid"))).toEqual([]);
    cleanup();
    expect(listed(await render("grid", <MySkills />))).toEqual(["alpha"]);
  });

  it("leaves Escape to multi-select once the listed skills are gone", async () => {
    app.heldBack = { ids: ["deleted"], presetId: null };
    const node = await render("grid", <MySkills />);
    click(button(node, "mySkills.selectMode")!);
    await act(async () => { window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })); });
    expect(button(node, "mySkills.selectMode")).toBeDefined();
  });

  it("shows only skills with an update, with a way back when none is left (#678)", async () => {
    app.managedSkills = [skills[0], { ...skills[1], update_status: "up_to_date" }];
    const node = await render("grid", <MySkills />);
    expect(shown(node)).toEqual(["alpha", "beta"]);
    click(button(node, "mySkills.updatesOnly")!);
    expect(shown(node)).toEqual(["alpha"]);

    app.managedSkills = skills.map((skill) => ({ ...skill, update_status: "up_to_date" }));
    click(button(node, "mySkills.selectMode")!);
    expect(shown(node)).toEqual([]);
    click(button(node, "mySkills.clearFilters")!);
    expect(shown(node)).toEqual(["alpha", "beta"]);
    expect(button(node, "mySkills.updatesOnly")).toBeUndefined();
  });

  it("offers Update beside the selection, not in the menu (#603)", async () => {
    const node = await render("grid", <MySkills />);
    click(button(node, "mySkills.selectMode")!);
    click(button(node, "mySkills.selectAll")!);
    expect(button(node, "mySkills.batchUpdate")).toBeDefined();
  });
});

describe("search and filters", () => {
  const mixed: ManagedSkill[] = [
    { ...skills[0], tags: ["docs"] },
    { ...skills[1], source_type: "local", source_ref: null },
  ];
  beforeEach(() => { app.managedSkills = mixed; });
  afterEach(() => { app.managedSkills = skills; });

  const type = (node: HTMLElement, value: string) => act(() => {
    const input = node.querySelector<HTMLInputElement>('input[placeholder="mySkills.searchPlaceholder"]')!;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  const starting = (node: HTMLElement, text: string) =>
    Array.from(node.querySelectorAll("button")).find((b) => b.textContent!.startsWith(text));
  const pick = (node: HTMLElement, row: string) => {
    if (!starting(node, row)) click(starting(node, "mySkills.filterMenu.label")!);
    click(starting(node, row)!);
  };
  const reopen = async (page = <MySkills />) => { cleanup(); return render("grid", page); };

  it("come back with the user, for the library and each preset apart", async () => {
    let node = await render("grid", <MySkills />);
    pick(node, "mySkills.sourceFilter.git");
    type(node, "alp");
    expect(shown(node)).toEqual(["alpha"]);

    node = await reopen(<MySkills preset={preset} />);
    expect(shown(node)).toEqual(["alpha", "beta"]);
    click(button(node, "mySkills.filters.available")!);

    node = await reopen();
    expect(shown(node)).toEqual(["alpha"]);
    expect(node.querySelector<HTMLInputElement>("input")!.value).toBe("alp");
    click(starting(node, "mySkills.shownOf")!);
    expect(shown(node)).toEqual(["alpha", "beta"]);
    expect(starting(node, "mySkills.shownOf")).toBeUndefined();

    node = await reopen(<MySkills preset={preset} />);
    expect(shown(node)).toEqual([]);
  });

  it("drop a channel and a source whose last skill is gone, not one a search hides", async () => {
    const node = await render("grid", <MySkills />);
    pick(node, "mySkills.sourceFilter.local");
    pick(node, "mySkills.filterMenu.unknownSource");
    type(node, "nothing like it");
    app.managedSkills = [...mixed]; // the library reloads meanwhile
    await render("grid", <MySkills />);
    type(node, "");
    expect(shown(node)).toEqual(["beta"]);
    expect(starting(node, "mySkills.filterMenu.label")!.textContent).toBe("mySkills.filterMenu.label 2");

    app.managedSkills = [mixed[0]];
    await render("grid", <MySkills />);
    expect(shown(node)).toEqual(["alpha"]);
  });
});

it("drops the untagged filter together with the last tag", async () => {
  app.managedSkills = [{ ...skills[0], tags: ["docs"] }, skills[1]];
  mocks.invoke.mockImplementation(async (cmd: string) =>
    cmd === "get_settings" || cmd === "git_backup_status" ? null : cmd === "get_all_tags" ? ["docs"] : []);
  let node = await render("grid", <MySkills />);
  click(button(node, "mySkills.tags.untagged")!);
  expect(shown(node)).toEqual(["beta"]);

  cleanup();
  app.managedSkills = skills;
  mocks.invoke.mockImplementation(async (cmd: string) =>
    cmd === "get_settings" || cmd === "git_backup_status" ? null : []);
  node = await render("grid", <MySkills />);
  expect(node.textContent).not.toContain("mySkills.clearFilters");
});

it.each(["grid", "list"] as const)("edits a note from the menu (%s)", async (mode) => {
  const node = await render(mode, <MySkills />);
  expect(button(node, "mySkills.notePlaceholder")).toBeUndefined(); // no empty line on the card
  click(node.querySelector<HTMLElement>('[aria-label="mySkills.moreActions"]')!);
  click(button(node, "mySkills.notePlaceholder")!);
  const input = node.querySelector<HTMLInputElement>('input[placeholder="mySkills.notePlaceholder"]')!;
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "for PDFs");
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await key(input, "Enter");
  expect(mocks.invoke).toHaveBeenCalledWith("set_skill_note", { skillId: "alpha", note: "for PDFs" });
});
