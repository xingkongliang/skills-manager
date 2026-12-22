// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PresetBar, type PresetBarProps } from "./PresetBar";
import type { ManagedSkill, Preset } from "../lib/tauri";

const messages = vi.hoisted(() => ({ success: vi.fn(), info: vi.fn(), error: vi.fn() }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, values?: { agents?: string; added?: number }) =>
      values?.agents || values?.added ? `${key} ${JSON.stringify(values)}` : key,
  }),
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

let container: HTMLDivElement;
let root: Root;
let props: PresetBarProps;

beforeEach(() => {
  vi.clearAllMocks();
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  props = {
    presets: [preset], managedSkills: skills, agentKeys: ["codex"],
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
  await act(async () => root.render(<PresetBar {...props} />));
}

async function clickPreset() {
  const button = container.querySelector<HTMLButtonElement>('[title="Frontend"]');
  expect(button).not.toBeNull();
  await act(async () => button!.click());
}

const removeButton = () =>
  container.querySelector<HTMLButtonElement>('[aria-label="presetActions.removePreset"]');

/** Press the dialog's button with this label. */
async function answer(label: string) {
  const button = [...container.querySelectorAll("button")].find((b) => b.textContent === label);
  expect(button, label).toBeDefined();
  await act(async () => button!.click());
}

describe("PresetBar", () => {
  it("adds a preset with one call and reports what was missing", async () => {
    props.agentKeys = ["codex", "claude_code"];
    props.existsInWorkspace = (skill, agent) => skill.id === "design" && agent === "codex";
    await render();
    expect(container.textContent).toContain("1/4");
    await clickPreset();
    expect(props.onAddPreset).toHaveBeenCalledExactlyOnceWith(preset);
    expect(messages.success).toHaveBeenCalledWith('presetActions.addedToast {"added":3,"skipped":1}');
    expect(messages.error).not.toHaveBeenCalled();
    expect(props.onComplete).toHaveBeenCalledOnce();
  });

  it("does not remove a fully installed preset when it is clicked", async () => {
    props.existsInWorkspace = () => true;
    await render();
    await clickPreset();
    expect(props.onAddPreset).not.toHaveBeenCalled();
    expect(props.onRemoveSkill).not.toHaveBeenCalled();
    expect(messages.info).toHaveBeenCalledWith("presetActions.nothingToAdd");
  });

  it("removes the installed pairs from the separate button, after asking", async () => {
    props.agentKeys = ["codex", "claude_code"];
    props.existsInWorkspace = (skill, agent) => skill.id === "design" || agent === "codex";
    await render();
    await act(async () => removeButton()!.click());
    expect(props.onRemoveSkill).not.toHaveBeenCalled();
    await answer("common.cancel");
    expect(props.onRemoveSkill).not.toHaveBeenCalled();
    expect(container.textContent).not.toContain("presetActions.removeTitle");

    await act(async () => removeButton()!.click());
    await answer("presetActions.removeMatching");
    expect(props.onRemoveSkill).toHaveBeenCalledTimes(3);
    expect(props.onComplete).toHaveBeenCalledOnce();
  });

  it("removes only what it asked about, whatever a refresh adds meanwhile", async () => {
    props.existsInWorkspace = (skill) => skill.id === "design";
    await render();
    await act(async () => removeButton()!.click());
    props.existsInWorkspace = () => true;
    await render();
    await answer("presetActions.removeMatching");
    expect(props.onRemoveSkill).toHaveBeenCalledExactlyOnceWith(skills[0], "codex");
  });

  it("has nothing to remove for a preset that is not there", async () => {
    await render();
    expect(removeButton()).toBeNull();
  });

  it("asks first when other agents read the same folder", async () => {
    props.alsoAffects = ["Cursor"];
    await render();
    await clickPreset();
    expect(container.textContent).toContain("Cursor");
    expect(props.onAddPreset).not.toHaveBeenCalled();
    await answer("presetActions.addMissing");
    expect(props.onAddPreset).toHaveBeenCalledOnce();
    expect(container.textContent).not.toContain("presetActions.sharedTitle");
  });

  it("says who else loses the skills when they read the same folder", async () => {
    props.alsoAffects = ["Cursor"];
    props.existsInWorkspace = () => true;
    await render();
    await act(async () => removeButton()!.click());
    expect(container.textContent).toContain('sharedFolder.message {"agents":"Cursor"}');
  });

  it("names the paths in the way and retries, staying open while they are", async () => {
    vi.mocked(props.onAddPreset).mockRejectedValue({
      kind: "target_conflict", message: "Refusing to deploy",
      details: { conflicts: [{ path: "/fixture/agent/design", reason: "is not a managed deployment" }] },
    });
    await render();
    await clickPreset();
    expect(container.textContent).toContain("/fixture/agent/design");
    expect(messages.error).not.toHaveBeenCalled();
    await answer("common.retry");
    expect(props.onAddPreset).toHaveBeenCalledTimes(2);
    expect(container.textContent).toContain("/fixture/agent/design");

    vi.mocked(props.onAddPreset).mockResolvedValue([]);
    await answer("common.retry");
    expect(container.textContent).not.toContain("/fixture/agent/design");
    expect(messages.success).toHaveBeenCalledOnce();
  });

  it("retries for the agents it was for, not for those shown by then", async () => {
    const forCodex = vi.fn().mockRejectedValue({
      kind: "target_conflict", message: "Refusing to deploy",
      details: { conflicts: [{ path: "/fixture/agent/design", reason: "is not a managed deployment" }] },
    });
    props.onAddPreset = forCodex;
    await render();
    await clickPreset();

    const forOthers = vi.fn().mockResolvedValue([]);
    props = { ...props, agentKeys: ["openclaw"], onAddPreset: forOthers };
    await render();
    await answer("common.retry");
    expect(forCodex).toHaveBeenCalledTimes(2);
    expect(forOthers).not.toHaveBeenCalled();
  });

  it("reports what could not be written next to what was", async () => {
    vi.mocked(props.onAddPreset).mockResolvedValue(["disk full"]);
    await render();
    await clickPreset();
    expect(messages.success).toHaveBeenCalledWith('presetActions.addedToast {"added":1,"skipped":0}');
    expect(messages.error).toHaveBeenCalledWith(expect.stringContaining("disk full"));
    expect(props.onComplete).toHaveBeenCalledOnce();
  });

  it("reports any other failure and refreshes", async () => {
    vi.mocked(props.onAddPreset).mockRejectedValue(new Error("Preset not found"));
    await render();
    await clickPreset();
    expect(messages.error).toHaveBeenCalledWith("Preset not found");
    expect(props.onComplete).toHaveBeenCalledOnce();
    expect(container.querySelector<HTMLButtonElement>("button")!.disabled).toBe(false);
  });

  it("counts fully deployed logical skills across multiple agents", async () => {
    props.agentKeys = ["codex", "claude_code"];
    props.statusMode = "logical-skill";
    props.existsInWorkspace = (skill, agent) => skill.id === "design" || agent === "codex";
    await render();
    expect(container.textContent).toContain("1/2");
  });

  it.each(["skills", "agents"])("hides presets with no %s", async (empty) => {
    if (empty === "skills") props.managedSkills = [];
    else props.agentKeys = [];
    await render();
    expect(container.querySelector("button")).toBeNull();
  });

  it("disables the chip while a write is pending", async () => {
    let finish!: (failures: string[]) => void;
    vi.mocked(props.onAddPreset).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    await render();
    await clickPreset();
    expect(container.querySelector<HTMLButtonElement>("button")!.disabled).toBe(true);
    await act(async () => finish([]));
    expect(props.onComplete).toHaveBeenCalledOnce();
    expect(container.querySelector<HTMLButtonElement>("button")!.disabled).toBe(false);
  });
});
