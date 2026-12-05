// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi, type Mock } from "vitest";
import type { ManagedSkill, SkillToolToggle } from "../lib/tauri";
import * as api from "../lib/tauri";
import { setMarkdownPreferences } from "../hooks/useMarkdownPreferences";
import { SkillDetailPanel } from "./SkillDetailPanel";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      opts ? `${key}${JSON.stringify(opts)}` : key,
    i18n: { language: "en" },
  }),
}));
vi.mock("../lib/tauri", () => ({
  getSkillDocument: vi.fn(() => new Promise(() => {})),
  listSkillFiles: vi.fn(() => new Promise(() => {})),
  readSkillFile: vi.fn(() => new Promise(() => {})),
  writeSkillFile: vi.fn(() => Promise.resolve({ status: "saved", contents: "" })),
  revealSkillFolder: vi.fn(() => Promise.resolve()),
}));
// AgentIcon reads custom-agent icons from the app context; loading the real
// module would also start i18n, which reads settings through the tauri mock.
vi.mock("../context/AppContext", () => ({ useOptionalApp: () => null }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText: vi.fn() }));
vi.mock("./markdown/RichMarkdownEditor", () => ({
  default: ({
    value,
    readOnly,
    onRelativeLink,
  }: {
    value: string;
    readOnly?: boolean;
    onRelativeLink?: (path: string) => void;
  }) => (
    <div data-testid="rich-editor" data-readonly={String(!!readOnly)}>
      {value}
      {onRelativeLink && (
        <button type="button" data-testid="relative-link" onClick={() => onRelativeLink("../SKILL.md")} />
      )}
    </div>
  ),
}));
vi.mock("./markdown/SourceEditor", () => ({
  default: ({ value, readOnly }: { value: string; readOnly?: boolean }) => (
    <div data-testid="source-editor" data-readonly={String(!!readOnly)}>
      {value}
    </div>
  ),
}));

const skill: ManagedSkill = {
  id: "demo", name: "demo", description: null, source_type: "local", source_ref: null,
  source_ref_resolved: null, source_subpath: null, source_branch: null,
  source_revision: null, remote_revision: null, update_status: "local_only",
  last_checked_at: null, last_check_error: null, central_path: "/fixture/demo",
  enabled: true, created_at: 0, updated_at: 0, status: "ok", targets: [],
  preset_ids: ["p1"], tags: [],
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

function toggle(tool: string, enabled: boolean, deployed: boolean): SkillToolToggle {
  return { tool, display_name: tool, installed: true, globally_enabled: true, enabled, deployed };
}

// The #384 case: intent and fact disagree in both directions.
const toggles = [
  toggle("codex", true, true),
  toggle("claude_code", true, false),
  toggle("gemini_cli", false, true),
  toggle("opencode", true, false),
];

let container: HTMLDivElement;
let root: Root;
let onToggleTool: Mock<(tool: string, enabled: boolean) => void>;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.clearAllMocks();
  setMarkdownPreferences({ viewMode: "editor", panelCollapsed: false });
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

async function render(isActivePreset: boolean, target: ManagedSkill = skill) {
  await act(async () =>
    root.render(
      <SkillDetailPanel
        skill={target}
        onClose={() => {}}
        toolToggles={toggles}
        onToggleTool={onToggleTool}
        isActivePreset={isActivePreset}
      />
    )
  );
  await act(async () => {
    await Promise.resolve();
  });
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

function navButton(text: string): HTMLButtonElement {
  const button = [...document.body.querySelectorAll<HTMLButtonElement>("nav button")]
    .find((b) => b.textContent?.includes(text) || b.getAttribute("aria-label") === text);
  expect(button, text).toBeDefined();
  return button!;
}

describe("SkillDetailPanel sidebar widths", () => {
  const widthKeys = ["skills-manager.sidebarWidth.files", "skills-manager.sidebarWidth.details"];

  beforeEach(() => {
    widthKeys.forEach((key) => localStorage.removeItem(key));
    vi.stubGlobal("innerWidth", 1440);
  });

  afterEach(() => widthKeys.forEach((key) => localStorage.removeItem(key)));

  function handle(name: "resizeFiles" | "resizeDetails") {
    return document.body.querySelector<HTMLDivElement>(`[role="separator"][aria-label="sidebar.${name}"]`)!;
  }

  function pointer(type: string, clientX: number) {
    return Object.assign(new MouseEvent(type, { bubbles: true, clientX }), { pointerId: 1 });
  }

  it("resizes both editor sidebars and remembers their widths when reopened", async () => {
    await render(true);
    const files = handle("resizeFiles");
    const details = handle("resizeDetails");
    files.setPointerCapture = vi.fn();
    details.setPointerCapture = vi.fn();

    await act(async () => {
      files.dispatchEvent(pointer("pointerdown", 428));
      files.dispatchEvent(pointer("pointermove", 478));
    });
    expect(files.setPointerCapture).toHaveBeenCalledWith(1);
    expect(files.getAttribute("aria-valuenow")).toBe("258");

    await act(async () => {
      files.dispatchEvent(pointer("pointerup", 478));
      details.dispatchEvent(pointer("pointerdown", 1140));
      details.dispatchEvent(pointer("pointermove", 1100));
    });
    expect(details.getAttribute("aria-valuenow")).toBe("340");

    await act(async () => {
      details.dispatchEvent(pointer("pointerup", 1100));
      root.render(null);
    });
    await render(true);
    expect(handle("resizeFiles").getAttribute("aria-valuenow")).toBe("258");
    expect(handle("resizeDetails").getAttribute("aria-valuenow")).toBe("340");
  });

  it("limits the displayed width as the window shrinks and keeps the saved width", async () => {
    localStorage.setItem(widthKeys[0], "380");
    await render(true);
    const files = handle("resizeFiles");
    expect(files.getAttribute("aria-valuenow")).toBe("380");

    await act(async () => {
      vi.stubGlobal("innerWidth", 1024);
      window.dispatchEvent(new Event("resize"));
    });
    expect(files.getAttribute("aria-valuenow")).toBe(files.getAttribute("aria-valuemax"));
    expect(localStorage.getItem(widthKeys[0])).toBe("380");

    await act(async () => {
      vi.stubGlobal("innerWidth", 1440);
      window.dispatchEvent(new Event("resize"));
    });
    expect(files.getAttribute("aria-valuenow")).toBe("380");

    await act(async () => {
      vi.stubGlobal("innerWidth", 1024);
      window.dispatchEvent(new Event("resize"));
    });
    await act(async () => {
      files.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    });
    expect(localStorage.getItem(widthKeys[0])).toBe("208");
  });
});

describe("SkillDetailPanel agent toggles (#384)", () => {
  it("passes the deployed fact through to the rows and the synced count", async () => {
    await render(true);
    expect(row("codex").dataset.state).toBe("deployed");
    expect(row("claude_code").dataset.state).toBe("pending");
    expect(row("gemini_cli").dataset.state).toBe("off");
    expect(document.body.textContent).toContain('mySkills.syncSummary{"synced":1,"total":4}');
  });

  it("deploys a pending row from its pending pill", async () => {
    await render(true);
    const pill = [...row("claude_code").querySelectorAll("button")]
      .find((b) => b.textContent === "mySkills.agentTogglePendingSync");
    expect(pill).toBeDefined();
    await act(async () => pill!.click());
    expect(onToggleTool).toHaveBeenCalledWith("claude_code", true);
  });

  it("turns a pending row off from its switch", async () => {
    await render(true);
    expect(rowSwitch("claude_code").getAttribute("aria-checked")).toBe("true");
    await act(async () => rowSwitch("claude_code").click());
    expect(onToggleTool).toHaveBeenCalledWith("claude_code", false);
  });

  it("flips intent from the switch on off and deployed rows", async () => {
    await render(true);
    await act(async () => rowSwitch("gemini_cli").click());
    await act(async () => rowSwitch("codex").click());
    expect(onToggleTool.mock.calls).toEqual([["gemini_cli", true], ["codex", false]]);
  });

  it("does not show pending on a preset that is not active", async () => {
    await render(false);
    expect(row("claude_code").dataset.state).toBe("enabled");
    expect(document.body.textContent).not.toContain("mySkills.agentTogglePendingSync");
  });
});

describe("SkillDetailPanel document panel and lazy loading", () => {
  it("shows only Files in the left panel and Editor/Source/Changes tabs for git skills", async () => {
    vi.mocked(api.getSkillDocument).mockResolvedValueOnce({
      skill_id: "demo",
      filename: "SKILL.md",
      content: "# Local\n",
      central_path: "/fixture/demo",
    });
    await render(true, gitSkill);

    expect(api.getSkillDocument).toHaveBeenCalledTimes(1);
    expect(document.body.querySelectorAll('[role="tablist"]').length).toBe(1);
    const tabs = [...document.body.querySelectorAll<HTMLButtonElement>('[role="tab"]')].map((b) => b.textContent);
    expect(tabs).toEqual(["markdown.modes.editor", "markdown.modes.source", "markdown.modes.changes"]);
    const navText = document.body.querySelector("nav")?.textContent ?? "";
    expect(navText).toContain("markdown.panel.files");
    expect(navText).not.toContain("markdown.panel.copies");
    // The right aside keeps the Source metadata section.
    expect(document.body.querySelector("aside")?.textContent).toContain("mySkills.detail.source");
  });

  it("keeps the current file list when an older listSkillFiles response arrives last", async () => {
    const pending: Array<(value: unknown) => void> = [];
    const deferred = () => new Promise<never>((resolve) => { pending.push(resolve as (value: unknown) => void); });
    vi.mocked(api.listSkillFiles).mockImplementationOnce(deferred).mockImplementationOnce(deferred);
    const renderSkill = (target: ManagedSkill) =>
      act(async () =>
        root.render(<SkillDetailPanel skill={target} onClose={() => {}} isActivePreset={false} />)
      );

    await renderSkill(gitSkill);
    await renderSkill({ ...gitSkill, updated_at: 1 });
    expect(api.listSkillFiles).toHaveBeenCalledTimes(2);

    await act(async () => pending[1]([{ relative_path: "new.md", size: 1, executable: false }]));
    await act(async () => pending[0]([{ relative_path: "old.md", size: 1, executable: false }]));
    const navText = document.body.querySelector("nav")?.textContent ?? "";
    expect(navText).toContain("new.md");
    expect(navText).not.toContain("old.md");
  });

  it("defers listSkillFiles while the panel is collapsed and loads when expanded", async () => {
    setMarkdownPreferences({ panelCollapsed: true });
    await render(true, gitSkill);
    expect(api.listSkillFiles).not.toHaveBeenCalled();

    await act(async () => navButton("markdown.panel.expand").click());
    expect(api.listSkillFiles).toHaveBeenCalledWith("demo");
  });

  it("switches documents from the left panel and resolves relative links", async () => {
    vi.mocked(api.getSkillDocument).mockResolvedValueOnce({
      skill_id: "demo",
      filename: "SKILL.md",
      content: "root doc",
      central_path: "/fixture/demo",
    });
    vi.mocked(api.listSkillFiles).mockResolvedValueOnce([
      { relative_path: "SKILL.md", size: 10, executable: false },
      { relative_path: "references/a.md", size: 10, executable: false },
    ]);
    vi.mocked(api.readSkillFile).mockResolvedValueOnce({
      relative_path: "references/a.md",
      content_kind: "text",
      text: "nested doc",
    });

    await render(true, gitSkill);
    expect(document.body.querySelector("[data-testid=rich-editor]")?.textContent).toBe("root doc");

    await act(async () => navButton("a.md").click());
    expect(api.readSkillFile).toHaveBeenLastCalledWith("demo", "references/a.md");
    expect(document.body.querySelector("[data-testid=rich-editor]")?.textContent).toBe("nested doc");

    // `../SKILL.md` written inside references/a.md returns to the root SKILL.md.
    await act(async () => document.body.querySelector<HTMLButtonElement>("[data-testid=relative-link]")!.click());
    expect(document.body.querySelector("[data-testid=rich-editor]")?.textContent).toBe("root doc");
    expect(document.body.textContent).not.toContain("mySkills.detail.fileNotFound");
  });
});

it("labels an upstream removal without offering it as an update", async () => {
  await render(true, { ...gitSkill, update_status: "source_gone" });
  expect(document.body.textContent).toContain("mySkills.updateStatus.sourceGone");
  expect(document.body.textContent).not.toContain("mySkills.updateActions.alreadyUpToDate");
});
