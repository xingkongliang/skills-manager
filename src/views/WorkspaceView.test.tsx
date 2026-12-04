// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import type { ProjectSkill, ToolInfo } from "../lib/tauri";
import { WorkspaceView } from "./WorkspaceView";
import { CODING_WORKSPACE_CONFIG } from "./workspaceConfigs";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  navigate: vi.fn(),
  params: { agentKey: undefined as string | undefined },
  refreshManagedSkills: vi.fn(async () => {}),
  refreshTools: vi.fn(async () => {}),
  toastSuccess: vi.fn(),
  toastError: vi.fn(),
  toastInfo: vi.fn(),
}));

const translate = (key: string, opts?: Record<string, unknown>) =>
  opts && "count" in opts ? `${key}:${String(opts.count)}` : key;
const translationResult = { t: translate };

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({
  useTranslation: () => translationResult,
}));
vi.mock("react-router-dom", () => ({
  useParams: () => mocks.params,
  useNavigate: () => mocks.navigate,
  Navigate: () => null,
}));
vi.mock("sonner", () => ({
  toast: {
    success: mocks.toastSuccess,
    error: mocks.toastError,
    info: mocks.toastInfo,
  },
}));
vi.mock("../components/AgentIcon", () => ({ AgentIcon: () => null }));
vi.mock("../components/PresetBar", () => ({ PresetBar: () => null }));
vi.mock("../components/AddSkillsSheet", () => ({ AddSkillsSheet: () => null }));
vi.mock("../components/DetailSheet", () => ({ DetailSheet: () => null }));

const sampleTools: ToolInfo[] = [
  {
    key: "cursor",
    display_name: "Cursor",
    installed: true,
    skills_dir: "/tmp/.cursor/skills",
    enabled: true,
    is_custom: false,
    has_path_override: false,
    project_relative_skills_dir: ".cursor/skills",
    has_project_path_override: false,
    category: "coding",
    icon: null,
  },
  {
    key: "claude_code",
    display_name: "Claude Code",
    installed: true,
    skills_dir: "/tmp/.claude/skills",
    enabled: true,
    is_custom: false,
    has_path_override: false,
    project_relative_skills_dir: ".claude/skills",
    has_project_path_override: false,
    category: "coding",
    icon: null,
  },
];

const emptyManagedSkills: never[] = [];
const emptyPresets: never[] = [];
const appValue = {
  tools: sampleTools,
  managedSkills: emptyManagedSkills,
  presets: emptyPresets,
  refreshManagedSkills: mocks.refreshManagedSkills,
  refreshTools: mocks.refreshTools,
};

vi.mock("../context/AppContext", () => ({
  useApp: () => appValue,
}));

function makeSkill(
  agent: string,
  name: string,
  sync_status: ProjectSkill["sync_status"],
  center_skill_id: string | null = sync_status === "project_only" ? null : `center-${name}`
): ProjectSkill {
  return {
    name,
    dir_name: name,
    relative_path: name,
    description: `${name} description`,
    path: `/tmp/${agent}/${name}`,
    files: ["SKILL.md"],
    enabled: true,
    agent,
    agent_display_name: agent,
    tags: [],
    in_center: sync_status !== "project_only",
    sync_status,
    center_skill_id,
  };
}

let skillsByAgent: Record<string, ProjectSkill[]> = {};

beforeEach(() => {
  vi.clearAllMocks();
  mocks.params.agentKey = undefined;
  skillsByAgent = {
    cursor: [
      makeSkill("cursor", "alpha", "project_only"),
      makeSkill("cursor", "beta", "project_only"),
      makeSkill("cursor", "synced", "in_sync"),
      makeSkill("cursor", "stale", "center_newer"),
    ],
    claude_code: [
      makeSkill("claude_code", "already", "in_sync"),
    ],
  };

  mocks.invoke.mockImplementation(async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === "get_global_local_skills") {
      return skillsByAgent[String(args?.agent ?? "")] ?? [];
    }
    if (cmd === "import_global_local_skill_to_center") {
      return null;
    }
    return [];
  });
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.restoreAllMocks();
});

async function renderView(agentKey?: string) {
  mocks.params.agentKey = agentKey;
  const node = mount(<WorkspaceView config={CODING_WORKSPACE_CONFIG} />);
  await act(async () => {});
  return node;
}

function click(el: HTMLElement) {
  act(() => el.click());
}

async function clickAsync(el: HTMLElement) {
  await act(async () => {
    el.click();
  });
}

describe("WorkspaceView batch and one-click import", () => {
  it("renders one-click import button on every agent card in All Agents view and imports all importable skills", async () => {
    const node = await renderView();
    const importButtons = Array.from(node.querySelectorAll<HTMLButtonElement>("button"))
      .filter((btn) => btn.textContent?.includes("globalWorkspace.localSkills.oneClickImport"));

    expect(importButtons).toHaveLength(2);
    expect(importButtons[0].disabled).toBe(false);
    expect(importButtons[1].disabled).toBe(true);

    await clickAsync(importButtons[0]);

    expect(mocks.navigate).not.toHaveBeenCalled();
    const importCalls = mocks.invoke.mock.calls.filter(([cmd]) => cmd === "import_global_local_skill_to_center");
    expect(importCalls).toEqual([
      ["import_global_local_skill_to_center", { agent: "cursor", skillRelativePath: "alpha" }],
      ["import_global_local_skill_to_center", { agent: "cursor", skillRelativePath: "beta" }],
    ]);
    expect(mocks.refreshManagedSkills).toHaveBeenCalled();
    expect(mocks.toastSuccess).toHaveBeenCalled();
  });

  it("asks for confirmation in All Agents view when one-click import would overwrite center entries", async () => {
    skillsByAgent.cursor = [
      makeSkill("cursor", "alpha", "project_only"),
      makeSkill("cursor", "modified", "project_newer"),
    ];
    const node = await renderView();
    const importButtons = Array.from(node.querySelectorAll<HTMLButtonElement>("button"))
      .filter((btn) => btn.textContent?.includes("globalWorkspace.localSkills.oneClickImport"));

    click(importButtons[0]);
    expect(node.textContent).toContain("globalWorkspace.localSkills.batchImportConfirmTitle");
    expect(
      mocks.invoke.mock.calls.filter(([cmd]) => cmd === "import_global_local_skill_to_center")
    ).toHaveLength(0);

    const confirmBtn = Array.from(document.querySelectorAll<HTMLButtonElement>("button"))
      .find((btn) => btn.textContent === "globalWorkspace.localSkills.oneClickImport" && btn.closest(".fixed"));
    expect(confirmBtn).toBeTruthy();
    await clickAsync(confirmBtn!);

    const importCalls = mocks.invoke.mock.calls.filter(([cmd]) => cmd === "import_global_local_skill_to_center");
    expect(importCalls).toEqual([
      ["import_global_local_skill_to_center", { agent: "cursor", skillRelativePath: "alpha" }],
      ["import_global_local_skill_to_center", { agent: "cursor", skillRelativePath: "modified" }],
    ]);
  });

  it("renders one-click import button on a single agent page and reuses the batch import logic", async () => {
    const node = await renderView("cursor");
    const oneClickBtn = Array.from(node.querySelectorAll<HTMLButtonElement>("button"))
      .find((btn) => btn.textContent?.includes("globalWorkspace.localSkills.oneClickImport"));

    expect(oneClickBtn).toBeTruthy();
    expect(oneClickBtn?.textContent).toContain("(2)");

    await clickAsync(oneClickBtn!);

    const importCalls = mocks.invoke.mock.calls.filter(([cmd]) => cmd === "import_global_local_skill_to_center");
    expect(importCalls).toEqual([
      ["import_global_local_skill_to_center", { agent: "cursor", skillRelativePath: "alpha" }],
      ["import_global_local_skill_to_center", { agent: "cursor", skillRelativePath: "beta" }],
    ]);
  });

  it("shows import selected button in multi-select mode and imports only selected importable skills", async () => {
    const node = await renderView("cursor");
    const selectModeBtn = Array.from(node.querySelectorAll<HTMLButtonElement>("button"))
      .find((btn) => btn.textContent?.includes("globalWorkspace.selectMode"));
    expect(selectModeBtn).toBeTruthy();
    click(selectModeBtn!);

    // Click alpha card only (not beta)
    const alphaHeading = Array.from(node.querySelectorAll("h3")).find((h) => h.textContent === "alpha");
    expect(alphaHeading).toBeTruthy();
    click(alphaHeading!.closest(".app-panel") as HTMLElement);

    const importSelectedBtn = Array.from(node.querySelectorAll<HTMLButtonElement>("button"))
      .find((btn) => btn.textContent?.includes("globalWorkspace.localSkills.importSelected:1"));
    expect(importSelectedBtn).toBeTruthy();

    await clickAsync(importSelectedBtn!);

    const importCalls = mocks.invoke.mock.calls.filter(([cmd]) => cmd === "import_global_local_skill_to_center");
    expect(importCalls).toEqual([
      ["import_global_local_skill_to_center", { agent: "cursor", skillRelativePath: "alpha" }],
    ]);
  });
});
