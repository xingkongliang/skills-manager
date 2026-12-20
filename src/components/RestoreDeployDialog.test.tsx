// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ManagedSkill, Preset, SkillTarget, ToolInfo } from "../lib/tauri";
import * as api from "../lib/tauri";
import { RestoreDeployDialog } from "./RestoreDeployDialog";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) => (opts ? `${key}${JSON.stringify(opts)}` : key),
  }),
}));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));
vi.mock("../lib/tauri", () => ({ syncSkillToTool: vi.fn(() => Promise.resolve()) }));
vi.mock("./AgentIcon", () => ({ AgentIcon: () => null }));

function skill(id: string, presetIds: string[], deployedTo: string[] = []): ManagedSkill {
  return {
    id, name: id, description: null, source_type: "local", source_ref: null,
    source_ref_resolved: null, source_subpath: null, source_branch: null,
    source_revision: null, remote_revision: null, update_status: "local_only",
    last_checked_at: null, last_check_error: null, central_path: `/fixture/${id}`,
    enabled: true, created_at: 0, updated_at: 0, status: "ok",
    targets: deployedTo.map((tool): SkillTarget => ({
      id: `${id}-${tool}`, skill_id: id, tool, target_path: `/agents/${tool}/${id}`,
      mode: "symlink", status: "ok", synced_at: 1,
    })),
    preset_ids: presetIds, tags: [], note: "",
  };
}

function tool(key: string): ToolInfo {
  return {
    key, display_name: key, installed: true, skills_dir: `/agents/${key}`, enabled: true,
    is_custom: false, has_path_override: false, project_relative_skills_dir: null,
    has_project_path_override: false, category: "coding", icon: null,
  };
}

const work: Preset = {
  id: "work", name: "Work", description: null, icon: null,
  sort_order: 0, skill_count: 2, created_at: 0, updated_at: 0,
};
const app = vi.hoisted(() => ({ current: {} as Record<string, unknown> }));
vi.mock("../context/AppContext", () => ({ useApp: () => app.current }));

let container: HTMLDivElement;
let root: Root;
let onClose: () => void;

beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  onClose = vi.fn<() => void>();
  app.current = {
    // "review" is on codex already; "notes" is in no preset.
    managedSkills: [skill("review", ["work"], ["codex"]), skill("deploy", ["work"]), skill("notes", [])],
    presets: [work],
    tools: [tool("codex"), tool("claude_code")],
    refreshManagedSkills: vi.fn(() => Promise.resolve()),
    refreshTools: vi.fn(() => Promise.resolve()),
  };
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});

async function render() {
  await act(async () => root.render(<RestoreDeployDialog onClose={onClose} />));
}

function button(label: string): HTMLButtonElement {
  const found = [...container.querySelectorAll("button")].find((b) => b.textContent?.startsWith(label));
  expect(found, label).toBeDefined();
  return found!;
}

describe("RestoreDeployDialog", () => {
  it("deploys nothing when skipped", async () => {
    await render();
    await act(async () => button("restoreDeploy.skip").click());
    expect(onClose).toHaveBeenCalledOnce();
    expect(api.syncSkillToTool).not.toHaveBeenCalled();
  });

  it("adds only the chosen preset's missing pairs to the chosen agents", async () => {
    await render();
    const select = container.querySelector("select")!;
    await act(async () => {
      select.value = "work";
      select.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await act(async () => button("codex").click());
    await act(async () => button("claude_code").click());
    await act(async () => button("mySkills.batchSyncDialog.apply").click());

    const calls = vi.mocked(api.syncSkillToTool).mock.calls;
    expect(calls).toHaveLength(3);
    expect(calls).toEqual(
      expect.arrayContaining([["deploy", "codex"], ["review", "claude_code"], ["deploy", "claude_code"]])
    );
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("closes at once when the restored library is empty", async () => {
    app.current = { ...app.current, managedSkills: [] };
    await render();
    expect(onClose).toHaveBeenCalled();
    expect(container.textContent).toBe("");
  });

  it("counts a record at an agent's old folder as missing", async () => {
    // codex was pointed elsewhere after "review" was deployed to it; nothing
    // else is missing, so the row is only offered if that record is ignored.
    app.current = {
      ...app.current,
      managedSkills: [skill("review", ["work"], ["codex"])],
      tools: [{ ...tool("codex"), skills_dir: "/moved/codex" }],
    };
    await render();
    await act(async () => button("codex").click());
    await act(async () => button("mySkills.batchSyncDialog.apply").click());
    expect(vi.mocked(api.syncSkillToTool).mock.calls).toEqual([["review", "codex"]]);
  });

  it("offers the whole library by default", async () => {
    await render();
    await act(async () => button("claude_code").click());
    await act(async () => button("mySkills.batchSyncDialog.apply").click());
    expect(vi.mocked(api.syncSkillToTool).mock.calls.map(([id]) => id).sort()).toEqual(["deploy", "notes", "review"]);
  });
});
