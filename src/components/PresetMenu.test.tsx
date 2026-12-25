// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PresetMenu } from "./PresetMenu";
import { usePresetActions, type PresetActionsOptions } from "../hooks/usePresetActions";
import type { ManagedSkill, Preset } from "../lib/tauri";

const messages = vi.hoisted(() => ({ success: vi.fn(), info: vi.fn(), error: vi.fn() }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, values?: object) => values ? `${key} ${JSON.stringify(values)}` : key,
  }),
  initReactI18next: { type: "3rdParty", init: () => {} },
}));
vi.mock("sonner", () => ({ toast: messages }));

const preset: Preset = {
  id: "frontend", name: "Frontend", description: null, icon: null,
  sort_order: 0, skill_count: 2, created_at: 0, updated_at: 0,
};
const skills = ["design", "testing"].map((id): ManagedSkill => ({
  id, name: id, description: null, source_type: "local", source_ref: null,
  source_ref_resolved: null, source_subpath: null, source_branch: null,
  source_revision: null, remote_revision: null, update_status: "local_only",
  last_checked_at: null, last_check_error: null, central_path: `/fixture/${id}`,
  enabled: true, created_at: 0, updated_at: 0, status: "ok", targets: [],
  preset_ids: [preset.id], tags: [], note: "",
}));

const agents = (...keys: string[]) => keys.map((key) => ({ key, display_name: key.toUpperCase() }));

let container: HTMLDivElement;
let root: Root;
let props: PresetActionsOptions & { header?: ReactNode; menus?: number };

function Page({ header, menus = 1, ...options }: typeof props) {
  const actions = usePresetActions(options);
  return (
    <>
      {Array.from({ length: menus }, (_, i) => <PresetMenu key={i} actions={actions} header={header} />)}
      {actions.dialogs}
    </>
  );
}

beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  props = {
    scope: "codex", presets: [preset], managedSkills: skills, agents: agents("codex"),
    existsInWorkspace: () => false,
    onAddPreset: vi.fn().mockResolvedValue([]),
    onRemoveSkill: vi.fn().mockResolvedValue(undefined),
    onComplete: vi.fn().mockResolvedValue(undefined),
  };
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});

async function render() {
  await act(async () => root.render(<Page {...props} />));
}

const menuButton = () => container.querySelector<HTMLButtonElement>("button[aria-expanded]")!;
const button = (label: string) => container.querySelector<HTMLButtonElement>(`[aria-label^="${label}"]`);
const addButton = () => button("presetActions.addTitle");
const removeButton = () => button("presetActions.removeTitle");
const click = (element: HTMLElement) => act(async () => element.click());

/** Render with the menu open. */
async function open() {
  await render();
  await click(menuButton());
}

/** Press the dialog's button with this label. */
async function answer(label: string) {
  const footer = [...container.querySelectorAll(".fixed button")];
  const match = footer.find((b) => b.textContent === label) as HTMLElement | undefined;
  expect(match, label).toBeDefined();
  await click(match!);
}

const conflict = {
  kind: "target_conflict", message: "Refusing to deploy",
  details: { conflicts: [{ path: "/fixture/agent/design", reason: "is not a managed deployment" }] },
};

describe("PresetMenu", () => {
  it("adds a preset to the one agent of the page without asking", async () => {
    await open();
    expect(container.textContent).toContain("presetActions.statusNone");
    expect(removeButton()).toBeNull();
    await click(addButton()!);
    expect(props.onAddPreset).toHaveBeenCalledExactlyOnceWith(preset);
    expect(messages.success).toHaveBeenCalledExactlyOnceWith('presetActions.addedToast {"name":"Frontend"}');
    expect(messages.error).not.toHaveBeenCalled();
    expect(props.onComplete).toHaveBeenCalledOnce();
    expect(menuButton().getAttribute("aria-expanded")).toBe("true");
  });

  it("asks before adding to several agents, naming those that lack something", async () => {
    props.agents = agents("codex", "claude_code", "gemini");
    props.existsInWorkspace = (skill, agent) => agent === "codex" || skill.id === "design";
    await open();
    await click(addButton()!);
    expect(container.textContent).toContain('presetActions.addMessage {"count":1,"agents":"CLAUDE_CODE, GEMINI"}');
    expect(props.onAddPreset).not.toHaveBeenCalled();
    await answer("common.cancel");
    expect(props.onAddPreset).not.toHaveBeenCalled();
    await click(addButton()!);
    await answer("presetActions.add");
    expect(props.onAddPreset).toHaveBeenCalledOnce();
    expect(container.querySelector(".fixed")).toBeNull();
  });

  it("asks first when other agents read the same folder", async () => {
    props.alsoReadBy = () => ["Cursor"];
    await open();
    await click(addButton()!);
    expect(container.textContent).toContain('presetActions.sharedMessage {"agents":"Cursor"}');
    expect(props.onAddPreset).not.toHaveBeenCalled();
    await answer("presetActions.add");
    expect(props.onAddPreset).toHaveBeenCalledOnce();
  });

  it.each([
    ["all", () => true, "presetActions.statusAll", false, true],
    ["a skill on every agent", (s: ManagedSkill) => s.id === "design",
      'presetActions.statusEveryAgent {"installed":1,"total":2,"agents":2}', true, true],
    ["no skill on every agent", (s: ManagedSkill, a: string) => s.id === "design" && a === "codex",
      "presetActions.statusSomeAgents", true, true],
    ["nothing", () => false, "presetActions.statusNone", true, false],
  ])("says how much several agents have, and offers what fits: %s", async (_, exists, status, canAdd, canRemove) => {
    props.agents = agents("codex", "claude_code");
    props.existsInWorkspace = exists;
    await open();
    expect(container.textContent).toContain(status);
    expect([addButton() !== null, removeButton() !== null]).toEqual([canAdd, canRemove]);
  });

  it("counts the skills of a single agent", async () => {
    props.existsInWorkspace = (skill) => skill.id === "design";
    await open();
    expect(container.textContent).toContain('presetActions.statusSome {"installed":1,"total":2}');
  });

  it("removes the installed pairs, after asking", async () => {
    props.agents = agents("codex", "claude_code");
    props.existsInWorkspace = (skill, agent) => skill.id === "design" || agent === "codex";
    await open();
    await click(removeButton()!);
    expect(container.textContent).toContain('presetActions.removeMessage {"count":2,"agents":"CODEX, CLAUDE_CODE"}');
    await answer("common.cancel");
    expect(props.onRemoveSkill).not.toHaveBeenCalled();

    await click(removeButton()!);
    await answer("presetActions.remove");
    expect(props.onRemoveSkill).toHaveBeenCalledTimes(3);
    expect(messages.success).toHaveBeenCalledExactlyOnceWith('presetActions.removedToast {"name":"Frontend"}');
    expect(props.onComplete).toHaveBeenCalledOnce();
  });

  it("removes only what it asked about, whatever a refresh adds meanwhile", async () => {
    props.existsInWorkspace = (skill) => skill.id === "design";
    await open();
    await click(removeButton()!);
    props.existsInWorkspace = () => true;
    await render();
    await answer("presetActions.remove");
    expect(props.onRemoveSkill).toHaveBeenCalledExactlyOnceWith(skills[0], "codex");
  });

  it("does not claim a removal that partly failed", async () => {
    props.existsInWorkspace = () => true;
    vi.mocked(props.onRemoveSkill).mockRejectedValueOnce(new Error("edited copy kept"));
    await open();
    await click(removeButton()!);
    await answer("presetActions.remove");
    expect(props.onRemoveSkill).toHaveBeenCalledTimes(2);
    expect(messages.success).not.toHaveBeenCalled();
    expect(messages.error).toHaveBeenCalledWith(expect.stringContaining("edited copy kept"));
  });

  it("says who else loses the skills when they read the same folder", async () => {
    props.alsoReadBy = () => ["Cursor"];
    props.existsInWorkspace = () => true;
    await open();
    await click(removeButton()!);
    expect(container.textContent).toContain('sharedFolder.message {"agents":"Cursor"}');
  });

  it("names the paths in the way and retries, staying open while they are", async () => {
    vi.mocked(props.onAddPreset).mockRejectedValue(conflict);
    await open();
    await click(addButton()!);
    expect(container.textContent).toContain("/fixture/agent/design");
    expect(messages.error).not.toHaveBeenCalled();
    // A refresh could unmount the part of the page that holds this dialog.
    expect(props.onComplete).not.toHaveBeenCalled();
    await answer("common.retry");
    expect(props.onAddPreset).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain("/fixture/agent/design");

    vi.mocked(props.onAddPreset).mockResolvedValue([]);
    await answer("common.retry");
    expect(container.textContent).not.toContain("/fixture/agent/design");
    expect(messages.success).toHaveBeenCalledOnce();
    expect(props.onComplete).toHaveBeenCalledOnce();
  });

  it("retries for the agents it was for, not for those shown by then", async () => {
    const forCodex = vi.fn().mockRejectedValue(conflict);
    props.onAddPreset = forCodex;
    await open();
    await click(addButton()!);

    const forOthers = vi.fn().mockResolvedValue([]);
    props = { ...props, agents: agents("openclaw"), onAddPreset: forOthers };
    await render();
    await answer("common.retry");
    expect(forCodex).toHaveBeenCalledTimes(2);
    expect(forOthers).not.toHaveBeenCalled();
  });

  it("reports what could not be written, and does not claim it was added", async () => {
    vi.mocked(props.onAddPreset).mockResolvedValue(["disk full"]);
    await open();
    await click(addButton()!);
    expect(messages.success).not.toHaveBeenCalled();
    expect(messages.error).toHaveBeenCalledWith(expect.stringContaining("disk full"));
    expect(props.onComplete).toHaveBeenCalledOnce();
  });

  it("reports any other failure and refreshes", async () => {
    vi.mocked(props.onAddPreset).mockRejectedValue(new Error("Preset not found"));
    await open();
    await click(addButton()!);
    expect(messages.error).toHaveBeenCalledWith("Preset not found");
    expect(props.onComplete).toHaveBeenCalledOnce();
    expect(addButton()!.disabled).toBe(false);
  });

  it("disables its buttons while a write is pending", async () => {
    let finish!: (failures: string[]) => void;
    vi.mocked(props.onAddPreset).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    await open();
    await click(addButton()!);
    expect(addButton()!.disabled).toBe(true);
    await act(async () => finish([]));
    expect(addButton()!.disabled).toBe(false);
  });

  it("adds for the agents it asked about, whatever a refresh shows meanwhile", async () => {
    props.agents = agents("codex", "claude_code");
    const asked = vi.mocked(props.onAddPreset);
    await open();
    await click(addButton()!);
    const later = vi.fn().mockResolvedValue([]);
    props = { ...props, agents: agents("codex", "claude_code", "gemini"), onAddPreset: later };
    await render();
    expect(container.textContent).toContain('"agents":"CODEX, CLAUDE_CODE"');
    await answer("presetActions.add");
    expect(asked).toHaveBeenCalledOnce();
    expect(later).not.toHaveBeenCalled();
  });

  it.each(["add", "remove"])("drops the question to %s when the page shows something else", async (kind) => {
    props.agents = agents("codex", "claude_code");
    props.existsInWorkspace = (_, agent) => agent === "codex";
    await open();
    await click((kind === "add" ? addButton() : removeButton())!);
    expect(container.querySelector(".fixed")).not.toBeNull();
    for (const scope of ["another project", "codex"]) { // there and back
      props.scope = scope;
      await render();
      expect(container.querySelector(".fixed"), scope).toBeNull();
    }
  });

  it("does not take a blocked add along to another page", async () => {
    vi.mocked(props.onAddPreset).mockRejectedValue(conflict);
    await open();
    await click(addButton()!);
    expect(container.querySelector(".fixed")).not.toBeNull();
    props.scope = "claude_code";
    await render();
    expect(container.querySelector(".fixed")).toBeNull();
  });

  it("closes on Escape while removing, without the page behind noticing", async () => {
    props.existsInWorkspace = () => true;
    vi.mocked(props.onRemoveSkill).mockImplementation(() => new Promise(() => {}));
    const behind = vi.fn();
    window.addEventListener("keydown", behind);
    await open();
    await click(removeButton()!);
    await answer("presetActions.remove");
    await act(async () => {
      document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    });
    window.removeEventListener("keydown", behind);
    expect(removeButton()).toBeNull();
    expect(behind).not.toHaveBeenCalled();
  });

  it("refreshes what the page shows by the time the work is done", async () => {
    let finish!: (failures: string[]) => void;
    vi.mocked(props.onAddPreset).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const before = props.onComplete;
    await open();
    await click(addButton()!);
    props.onComplete = vi.fn().mockResolvedValue(undefined);
    await render();
    await act(async () => finish([]));
    expect(before).not.toHaveBeenCalled();
    expect(props.onComplete).toHaveBeenCalledOnce();
  });

  it("shares one state between the menus of a page", async () => {
    props.menus = 2;
    vi.mocked(props.onAddPreset).mockImplementationOnce(() => new Promise(() => {}));
    await render();
    const [first, second] = container.querySelectorAll<HTMLButtonElement>("button[aria-expanded]");
    await click(first);
    await click(addButton()!);
    await click(second);
    const adds = container.querySelectorAll<HTMLButtonElement>('[aria-label^="presetActions.addTitle"]');
    expect(Array.from(adds, (b) => b.disabled)).toEqual([true, true]);
  });

  it("names only those who read a folder that something is added to", async () => {
    props.agents = agents("codex", "claude_code");
    props.existsInWorkspace = (_, agent) => agent === "codex";
    props.alsoReadBy = (keys) => keys.includes("codex") ? ["Cursor"] : [];
    await open();
    await click(addButton()!);
    expect(container.textContent).toContain("presetActions.addMessage");
    expect(container.textContent).not.toContain("Cursor");
  });

  it("removes nothing when the page's own question is declined", async () => {
    props.existsInWorkspace = () => true;
    props.confirmRemove = vi.fn().mockResolvedValue(false);
    await open();
    await click(removeButton()!);
    await answer("presetActions.remove");
    expect(props.confirmRemove).toHaveBeenCalledOnce();
    expect(props.onRemoveSkill).not.toHaveBeenCalled();
    expect(messages.success).not.toHaveBeenCalled();
    expect(removeButton()!.disabled).toBe(false);
  });

  it("leaves Escape to the question on top, then closes", async () => {
    props.alsoReadBy = () => ["Cursor"];
    await open();
    await click(addButton()!);
    const escape = () => act(async () => {
      document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    });
    await escape();
    expect(container.querySelector(".fixed")).toBeNull();
    expect(addButton()).not.toBeNull();
    await escape();
    expect(addButton()).toBeNull();
  });

  it.each(["skills", "agents"])("is not there with no %s", async (empty) => {
    if (empty === "skills") props.managedSkills = [];
    else props.agents = [];
    await render();
    expect(container.querySelector("button")).toBeNull();
  });

  it("keeps the header reachable when the agents picked in it are gone", async () => {
    props.agents = [];
    props.header = <span>picker</span>;
    await open();
    expect(container.textContent).toContain("picker");
    expect(addButton()).toBeNull();
  });
});
