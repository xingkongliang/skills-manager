// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import type { ManagedSkill, SkillTarget, ToolInfo } from "../lib/tauri";
import * as api from "../lib/tauri";
import { openUrl } from "../lib/openUrl";
import { SkillDetailPanel } from "./SkillDetailPanel";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      opts ? `${key}${JSON.stringify(opts)}` : key,
    i18n: { language: "en" },
  }),
}));
// The sheet loads SKILL.md on mount; none of that matters here.
vi.mock("../lib/tauri", () => ({
  getSkillDocument: vi.fn(() => new Promise(() => {})),
  getSourceSkillDocument: vi.fn(() => new Promise(() => {})),
  getSkillSourceDiff: vi.fn(() => new Promise(() => {})),
  listSkillFiles: vi.fn(() => new Promise(() => {})),
  readSkillFile: vi.fn(() => new Promise(() => {})),
  revealSkillFolder: vi.fn(() => Promise.resolve()),
}));
// AgentIcon reads custom-agent icons from the app context; loading the real
// module would also start i18n, which reads settings through the tauri mock.
vi.mock("../context/AppContext", () => ({ useOptionalApp: () => null }));
vi.mock("../lib/openUrl", () => ({ openUrl: vi.fn(async () => {}) }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText: vi.fn() }));
vi.mock("./SkillSourceDiffViewer", () => ({
  SkillSourceDiffViewer: ({ entries }: { entries: { relative_path: string }[] }) => (
    <div data-testid="diff">{entries.map((e) => e.relative_path).join(",")}</div>
  ),
}));
vi.mock("./SkillMarkdown", () => ({
  SkillMarkdown: ({ content, onRelativeLink }: { content: string; onRelativeLink?: (path: string) => void }) => (
    <div data-testid="markdown">
      {content}
      {onRelativeLink && (
        <button type="button" data-testid="relative-link" onClick={() => onRelativeLink("../SKILL.md")} />
      )}
    </div>
  ),
}));

const skill: ManagedSkill = {
  id: "demo", name: "demo", description: null, source_type: "local", source_ref: null,
  source_ref_resolved: null, source_subpath: null, source_branch: null,
  source_revision: null, remote_revision: null, update_status: "local_only",
  last_checked_at: null, last_check_error: null, central_path: "/fixture/demo",
  enabled: true, created_at: 0, updated_at: 0, status: "ok", targets: [],
  preset_ids: ["p1"], tags: [], note: "",
};

const gitSkill: ManagedSkill = {
  ...skill,
  source_type: "git",
  source_ref: "https://github.com/example/skills",
  source_branch: "main",
  source_subpath: "skills/demo",
  source_revision: "9f2c1e7a44b0c3d5e6f708192a3b4c5d6e7f8091",
  remote_revision: "9f2c1e7a44b0c3d5e6f708192a3b4c5d6e7f8091",
  update_status: "up_to_date",
};

function tool(key: string, installed = true, enabled = true): ToolInfo {
  return {
    key, display_name: key, installed, skills_dir: `/agents/${key}`, enabled, is_custom: false,
    has_path_override: false, project_relative_skills_dir: null, has_project_path_override: false,
    category: "coding", icon: null, also_reads: [], read_by: [],
  };
}

const tools = [tool("codex"), tool("claude_code"), tool("gemini_cli", true, false), tool("opencode", false)];

function target(toolKey: string): SkillTarget {
  return { id: toolKey, skill_id: "demo", tool: toolKey, target_path: `/agents/${toolKey}/demo`, mode: "symlink", status: "ok", synced_at: 1 };
}

// Deployed to codex, to gemini_cli (disabled in Settings since) and to an
// agent that is gone; not to claude_code or opencode.
const deployedSkill: ManagedSkill = {
  ...skill,
  targets: [target("codex"), target("gemini_cli"), target("removed_agent")],
};

let container: HTMLDivElement;
let root: Root;
let onToggleTool: Mock<(tool: string, enabled: boolean) => void>;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.clearAllMocks();
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  onToggleTool = vi.fn<(tool: string, enabled: boolean) => void>();
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});

async function render(target: ManagedSkill = deployedSkill, viewedPresetName: string | null = null) {
  await act(async () =>
    root.render(
      <SkillDetailPanel
        skill={target}
        onClose={() => {}}
        tools={tools}
        onToggleTool={onToggleTool}
        viewedPresetName={viewedPresetName}
        inViewedPreset={false}
        onTogglePreset={() => {}}
      />
    )
  );
}

function row(name: string): HTMLElement {
  const element = [...document.body.querySelectorAll<HTMLElement>("[data-state]")]
    .find((el) => el.textContent?.includes(name));
  expect(element, name).toBeDefined();
  return element!;
}

function rowSwitch(name: string): HTMLButtonElement {
  return row(name).querySelector<HTMLButtonElement>("button[role=switch]")!;
}

function tab(label: string): HTMLButtonElement {
  const button = [...document.body.querySelectorAll<HTMLButtonElement>("button[role=tab]")]
    .find((b) => b.textContent === label);
  expect(button, label).toBeDefined();
  return button!;
}

describe("SkillDetailPanel agent rows", () => {
  it("shows what is deployed where, one row per agent", async () => {
    await render();
    expect(row("codex").dataset.state).toBe("deployed");
    expect(row("claude_code").dataset.state).toBe("off");
    expect(document.body.textContent).toContain('mySkills.syncSummary{"synced":1,"total":2}');
  });

  it("deploys and undeploys from the switch", async () => {
    await render();
    expect(rowSwitch("codex").getAttribute("aria-checked")).toBe("true");
    await act(async () => rowSwitch("claude_code").click());
    await act(async () => rowSwitch("codex").click());
    expect(onToggleTool.mock.calls).toEqual([["claude_code", true], ["codex", false]]);
  });

  // Rows used to appear only for a skill in the viewed preset, and switched
  // that preset's toggle rather than the deployment.
  it("shows the same rows whether or not the skill is in the viewed preset", async () => {
    await render(deployedSkill, "Work");
    expect(row("codex").dataset.state).toBe("deployed");
    await act(async () => rowSwitch("codex").click());
    expect(onToggleTool).toHaveBeenCalledWith("codex", false);
  });

  it("keeps a deployment on an unavailable or removed agent undeployable", async () => {
    await render();
    const more = [...document.body.querySelectorAll("button")]
      .find((b) => b.textContent?.startsWith("mySkills.agentUnavailableCount"));
    await act(async () => more!.click());
    expect(rowSwitch("gemini_cli").disabled).toBe(false);
    expect(rowSwitch("removed_agent").disabled).toBe(false);
    // Nothing is deployed to opencode, which is not installed: nothing to do.
    expect(rowSwitch("opencode").disabled).toBe(true);
    await act(async () => rowSwitch("removed_agent").click());
    expect(onToggleTool).toHaveBeenCalledWith("removed_agent", false);
  });
});

describe("SkillDetailPanel source loading", () => {
  it("does not reach for the source on mount, only when its tab is opened", async () => {
    await render(gitSkill);
    expect(api.getSkillDocument).toHaveBeenCalledTimes(1);
    expect(api.getSourceSkillDocument).not.toHaveBeenCalled();
    expect(api.getSkillSourceDiff).not.toHaveBeenCalled();

    await act(async () => tab("mySkills.docTabs.source").click());
    expect(api.getSourceSkillDocument).toHaveBeenCalledTimes(1);
    expect(api.getSkillSourceDiff).not.toHaveBeenCalled();

    await act(async () => tab("mySkills.docTabs.diff").click());
    expect(api.getSkillSourceDiff).toHaveBeenCalledTimes(1);

    // Coming back to a tab does not fetch again.
    await act(async () => tab("mySkills.docTabs.local").click());
    await act(async () => tab("mySkills.docTabs.source").click());
    expect(api.getSourceSkillDocument).toHaveBeenCalledTimes(1);
  });

  // A check that finds a new revision (or an update) changes the version while
  // the first request may still be out; the older response must not win.
  it.each([
    {
      name: "source",
      tab: "mySkills.docTabs.source",
      fetch: () => vi.mocked(api.getSourceSkillDocument),
      bump: { remote_revision: "1b2c3d4e5f60718293a4b5c6d7e8f9012a3b4c5d" },
      payload: (label: string) => ({
        skill_id: "demo", filename: "SKILL.md", content: label, source_label: "example/skills", revision: label,
      }),
      shown: () => document.body.querySelector("[data-testid=markdown]")?.textContent,
    },
    {
      name: "diff",
      tab: "mySkills.docTabs.diff",
      fetch: () => vi.mocked(api.getSkillSourceDiff),
      bump: { remote_revision: "1b2c3d4e5f60718293a4b5c6d7e8f9012a3b4c5d" },
      payload: (label: string) => ({
        skill_id: "demo", source_label: "example/skills", revision: label,
        entries: [{ relative_path: label }],
      }),
      shown: () => document.body.querySelector("[data-testid=diff]")?.textContent,
    },
    {
      name: "files",
      tab: "mySkills.docTabs.files",
      fetch: () => vi.mocked(api.listSkillFiles),
      bump: { updated_at: 1 },
      payload: (label: string) => [{ relative_path: label, size: 1, executable: false }],
      shown: () => document.body.querySelector(".app-panel")?.textContent?.replace(/1 B$/, ""),
    },
  ])("keeps the current $name result when an older response arrives last", async (c) => {
    const pending: Array<(value: unknown) => void> = [];
    const deferred = () => new Promise<never>((resolve) => { pending.push(resolve as (value: unknown) => void); });
    c.fetch().mockImplementationOnce(deferred).mockImplementationOnce(deferred);
    const renderSkill = (target: ManagedSkill) =>
      act(async () =>
        root.render(<SkillDetailPanel skill={target} onClose={() => {}} />)
      );

    await renderSkill(gitSkill);
    await act(async () => tab(c.tab).click());
    await renderSkill({ ...gitSkill, ...c.bump });
    expect(c.fetch()).toHaveBeenCalledTimes(2);

    await act(async () => pending[1](c.payload("new")));
    await act(async () => pending[0](c.payload("old")));
    expect(c.shown()).toBe("new");
  });

  it("lists files only when the Files tab is opened", async () => {
    await render(gitSkill);
    expect(api.listSkillFiles).not.toHaveBeenCalled();
    await act(async () => tab("mySkills.docTabs.files").click());
    expect(api.listSkillFiles).toHaveBeenCalledWith("demo");
  });

  it("resolves a link in an opened file against that file's folder", async () => {
    vi.mocked(api.listSkillFiles).mockResolvedValueOnce([
      { relative_path: "SKILL.md", size: 10, executable: false },
      { relative_path: "references/a.md", size: 10, executable: false },
    ]);
    vi.mocked(api.readSkillFile)
      .mockResolvedValueOnce({ relative_path: "references/a.md", content_kind: "text", text: "a" })
      .mockResolvedValueOnce({ relative_path: "SKILL.md", content_kind: "text", text: "root" });
    await render(gitSkill);
    await act(async () => tab("mySkills.docTabs.files").click());
    const fileRow = [...document.body.querySelectorAll<HTMLButtonElement>(".app-panel button")]
      .find((b) => b.textContent?.includes("references/a.md"));
    await act(async () => fileRow!.click());
    expect(api.readSkillFile).toHaveBeenLastCalledWith("demo", "references/a.md");

    // `../SKILL.md` written inside references/a.md is the root SKILL.md.
    await act(async () => document.body.querySelector<HTMLButtonElement>("[data-testid=relative-link]")!.click());
    expect(api.readSkillFile).toHaveBeenLastCalledWith("demo", "SKILL.md");
    expect(document.body.textContent).not.toContain("mySkills.detail.fileNotFound");
  });
});

it("labels an upstream removal without offering it as an update", async () => {
  await render({ ...gitSkill, update_status: "source_gone" });
  expect(document.body.textContent).toContain("mySkills.updateStatus.sourceGone");
  expect(document.body.textContent).not.toContain("mySkills.updateActions.alreadyUpToDate");
});

it.each([
  ["skillssh", "example/skills/demo", "https://github.com/example/skills/tree/HEAD/skills/demo", "example/skills"],
  ["well-known", "https://skills.sh/site/example.com/demo", "https://skills.sh/site/example.com/demo", "site/example.com/demo"],
])("opens the source of a %s skill from the header and from Location", async (source_type, source_ref, href, label) => {
  await render({ ...skill, source_type, source_ref, source_subpath: source_type === "skillssh" ? "skills/demo" : null });
  const links = [...document.body.querySelectorAll<HTMLButtonElement>("button")].filter((b) => b.textContent?.includes(label));
  expect(links).toHaveLength(2);
  for (const link of links) await act(async () => link.click());
  expect(vi.mocked(openUrl).mock.calls).toEqual([[href], [href]]);
});

it("keeps the path of a local skill, with no link", async () => {
  await render({ ...skill, source_ref: "/work/demo" });
  expect(document.body.querySelector("h2")!.nextElementSibling!.textContent).toBe("local · /work/demo");
  expect(document.body.querySelector("header svg.lucide-arrow-up-right")).toBeNull();
});
