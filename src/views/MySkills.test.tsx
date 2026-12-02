// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import type { ManagedSkill } from "../lib/tauri";
import { MySkills } from "./MySkills";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), openDetail: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("react-router-dom", () => ({ useNavigate: () => vi.fn() }));
vi.mock("../components/SkillDetailPanel", () => ({ SkillDetailPanel: () => null }));
vi.mock("../context/AppContext", () => ({ useApp: () => app }));

const skills: ManagedSkill[] = ["alpha", "beta"].map((id) => ({
  id, name: id, description: id, source_type: "git", source_ref: "https://example.com/skills",
  source_ref_resolved: null, source_subpath: null, source_branch: null,
  source_revision: null, remote_revision: null, update_status: "update_available",
  last_checked_at: null, last_check_error: null, central_path: `/fixture/${id}`,
  enabled: true, created_at: 0, updated_at: 0, status: "ok", targets: [],
  preset_ids: ["preset"], tags: [],
}));
const app = {
  viewedPreset: { id: "preset", name: "Test" }, activePreset: { id: "preset" },
  managedSkills: skills, tools: [], projects: [], detailSkillId: null,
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
afterEach(() => { cleanup(); localStorage.clear(); vi.restoreAllMocks(); });

async function render(mode: "grid" | "list") {
  localStorage.setItem("skills-manager.skillViewMode", mode);
  const node = mount(<MySkills />);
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

  it("uses the original description when custom descriptions are disabled", async () => {
    skills[0].custom_description = "Private description";
    try {
      const node = await render(mode);
      expect(node.textContent).not.toContain("Private description");
      click(node.querySelector<HTMLElement>('[aria-label="mySkills.moreActions"]')!);
      expect(node.textContent).not.toContain("mySkills.editCustomDescription");
    } finally {
      delete skills[0].custom_description;
    }
  });

  it("creates, edits and removes custom descriptions from the skill menu", async () => {
    const skill = skills[0];
    mocks.invoke.mockImplementation(async (command: string, args?: { key?: string; description?: string | null }) => {
      if (command === "get_settings" && args?.key === "custom_skill_descriptions") return "true";
      if (command === "get_settings" || command === "git_backup_status") return null;
      if (command === "set_custom_skill_description") {
        if (args?.description) skill.custom_description = args.description;
        else delete skill.custom_description;
        // AppContext replaces the managed skills array after a refresh.
        app.managedSkills = [...skills];
      }
      return [];
    });

    try {
      const node = await render(mode);
      const button = (label: string) =>
        Array.from(node.querySelectorAll("button")).find((item) => item.textContent === label)!;
      const openEditor = () => {
        click(node.querySelector<HTMLElement>('[aria-label="mySkills.moreActions"]')!);
        click(button("mySkills.editCustomDescription"));
        return node.querySelector("textarea")!;
      };
      const setText = (textarea: HTMLTextAreaElement, text: string) => {
        act(() => {
          Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value")!.set!.call(textarea, text);
          textarea.dispatchEvent(new Event("input", { bubbles: true }));
        });
      };
      const descriptionFor = (name: string) =>
        Array.from(node.querySelectorAll(".app-panel")).find((item) =>
          item.querySelector("h3")?.textContent === name,
        )?.querySelector("p")?.textContent;

      expect(descriptionFor("alpha")).toBe("alpha");
      let textarea = openEditor();
      expect(textarea.value).toBe("");
      setText(textarea, "  My description  ");
      await act(async () => button("common.save").click());
      expect(mocks.invoke).toHaveBeenCalledWith("set_custom_skill_description", {
        skillId: "alpha", description: "My description",
      });
      expect(descriptionFor("alpha")).toBe("My description");
      expect(descriptionFor("beta")).toBe("beta");

      textarea = openEditor();
      expect(textarea.value).toBe("My description");
      setText(textarea, "Edited");
      await act(async () => button("common.save").click());
      expect(descriptionFor("alpha")).toBe("Edited");

      openEditor();
      await act(async () => button("mySkills.deleteCustomDescription").click());
      expect(mocks.invoke).toHaveBeenCalledWith("set_custom_skill_description", {
        skillId: "alpha", description: null,
      });
      expect(descriptionFor("alpha")).toBe("alpha");
    } finally {
      delete skill.custom_description;
      app.managedSkills = skills;
    }
  });

  it("sorts with Space, ArrowDown, Space from the focused handle", async () => {
    const node = await render(mode);
    const handles = node.querySelectorAll<HTMLElement>('[title="mySkills.dragToReorder"]');
    const wrappers = Array.from(handles, (h) => h.closest(".app-panel")!.parentElement!);
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const index = wrappers.indexOf(this);
      return { x: 0, y: Math.max(index, 0) * 100, top: Math.max(index, 0) * 100,
        left: 0, right: 200, bottom: (Math.max(index, 0) + 1) * 100, width: 200, height: 100,
        toJSON: () => ({}) };
    });
    handles[0].focus();
    await key(handles[0], "Space");
    expect(handles[0].getAttribute("aria-pressed")).toBe("true");
    await key(handles[0], "ArrowDown");
    await key(handles[0], "Space");
    expect(mocks.invoke).toHaveBeenCalledWith("reorder_preset_skills", { presetId: "preset", skillIds: ["beta", "alpha"] });
    expect(mocks.openDetail).not.toHaveBeenCalled();
  });
});
