// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SyncDots } from "./SyncDots";
import type { ManagedSkill, ToolInfo } from "../lib/tauri";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
  initReactI18next: { type: "3rdParty", init: () => {} },
}));

const tools = ["codex", "claude"].map((key): ToolInfo => ({
  key, display_name: key, installed: true, skills_dir: `/agents/${key}`, enabled: true,
  is_custom: false, has_path_override: false, project_relative_skills_dir: null,
  has_project_path_override: false, category: "coding", icon: null,
}));

const skill: ManagedSkill = {
  id: "design", name: "design", description: null, source_type: "local", source_ref: null,
  source_ref_resolved: null, source_subpath: null, source_branch: null,
  source_revision: null, remote_revision: null, update_status: "local_only",
  last_checked_at: null, last_check_error: null, central_path: "/fixture/design",
  enabled: true, created_at: 0, updated_at: 0, status: "ok",
  targets: [{
    id: "t1", skill_id: "design", tool: "codex", target_path: "/agents/codex/design",
    mode: "symlink", status: "ok", synced_at: 0,
  }],
  preset_ids: ["p"], tags: [],
};

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});

function render(element: React.ReactElement) {
  act(() => root.render(element));
}

const dot = (key: string) => container.querySelector(`[title^="${key} "]`) as HTMLElement;

describe("SyncDots preset mode", () => {
  it("makes every icon inert when the skill is not in the preset", () => {
    const onToggle = vi.fn();
    render(
      <SyncDots
        skill={skill}
        tools={tools}
        onToggle={onToggle}
        presetChoice={{ enabledTools: null, showPendingSync: true }}
      />
    );

    expect(container.querySelectorAll("button")).toHaveLength(0);
    expect(dot("codex").title).toContain("mySkills.agentDot.notInPreset");
    expect(dot("claude").title).toContain("mySkills.agentDot.notInPreset");
    dot("codex").click();
    expect(onToggle).not.toHaveBeenCalled();
  });

  it("reads the preset's choice and asks for the opposite on click", () => {
    const onToggle = vi.fn();
    render(
      <SyncDots
        skill={skill}
        tools={tools}
        onToggle={onToggle}
        presetChoice={{ enabledTools: new Set(["claude"]), showPendingSync: true }}
      />
    );

    // Deployed but turned off in this preset reads as off, like the detail panel.
    expect(dot("codex").title).toContain("mySkills.agentDot.off");
    // Chosen in the active preset but not deployed yet.
    expect(dot("claude").title).toContain("mySkills.agentDot.pending");

    act(() => dot("codex").click());
    act(() => dot("claude").click());
    expect(onToggle).toHaveBeenNthCalledWith(1, "codex", true);
    expect(onToggle).toHaveBeenNthCalledWith(2, "claude", false);
  });

  it("does not call a choice pending in a preset that is not active", () => {
    render(
      <SyncDots
        skill={skill}
        tools={tools}
        onToggle={vi.fn()}
        presetChoice={{ enabledTools: new Set(["codex", "claude"]), showPendingSync: false }}
      />
    );

    expect(dot("codex").title).toContain("mySkills.agentDot.deployed");
    expect(dot("claude").title).toContain("mySkills.agentDot.chosen");
  });
});
