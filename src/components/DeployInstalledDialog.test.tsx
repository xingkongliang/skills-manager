// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, mount } from "../test-utils/mount";
import { DeployInstalledDialog } from "./DeployInstalledDialog";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("../context/AppContext", () => ({ useApp: () => app, useOptionalApp: () => app }));

const agent = (key: string, enabled = true) =>
  ({ key, display_name: key, installed: true, enabled, also_reads: [], read_by: [], icon: null });
const app = {
  tools: [agent("claude_code"), agent("codex"), agent("kiro", false)],
  managedSkills: [
    { id: "new", name: "new-skill", targets: [] },
    { id: "old", name: "old-skill", targets: [] },
    { id: "there", name: "there-skill", targets: [{ tool: "codex" }] },
  ],
  skillsToDeploy: [] as string[],
  setSkillsToDeploy: vi.fn(), refreshManagedSkills: vi.fn(), refreshTools: vi.fn(),
};

let node: HTMLDivElement;
const button = (label: string) =>
  [...node.querySelectorAll("button")].find((b) => b.textContent!.trim().startsWith(label))!;
const press = (label: string) => act(async () => button(label).click());
const writes = () =>
  invoke.mock.calls.filter(([cmd]) => cmd === "sync_skill_to_tool").map(([, args]) => args);

beforeEach(() => {
  invoke.mockReset().mockResolvedValue(null);
  app.setSkillsToDeploy.mockClear();
  app.skillsToDeploy = ["new"];
  localStorage.clear();
});
afterEach(cleanup);

it("shows nothing until skills are handed to it", () => {
  app.skillsToDeploy = [];
  expect(mount(<DeployInstalledDialog />).textContent).toBe("");
});

it("checks no agent the first time, and the ones picked last after that", async () => {
  node = mount(<DeployInstalledDialog />);
  expect(button("presetActions.add").disabled).toBe(true);
  await press("codex");
  await press("presetActions.add");
  expect(writes()).toEqual([{ skillId: "new", tool: "codex" }]);
  expect(app.setSkillsToDeploy).toHaveBeenCalledWith([]);
  cleanup();

  invoke.mockClear();
  app.skillsToDeploy = ["old"];
  node = mount(<DeployInstalledDialog />);
  expect(writes()).toEqual([]); // checked, not written
  await press("presetActions.add");
  expect(writes()).toEqual([{ skillId: "old", tool: "codex" }]);
});

it("leaves out a remembered agent that is off now", async () => {
  localStorage.setItem("skills-manager.lastAgents", JSON.stringify(["kiro"]));
  node = mount(<DeployInstalledDialog />);
  expect(button("presetActions.add").disabled).toBe(true);
  expect(node.textContent).not.toContain("kiro");
  expect(node.textContent).toContain("install.addToAgents.description"); // not "last time's are checked"
});

it("leaves out a remembered agent that already has the skill", () => {
  localStorage.setItem("skills-manager.lastAgents", JSON.stringify(["codex"]));
  app.skillsToDeploy = ["there"];
  node = mount(<DeployInstalledDialog />);
  expect(button("presetActions.add").disabled).toBe(true);
  expect(node.textContent).toContain("install.addToAgents.description");
});

it("forgets skills that are gone, instead of opening at a later refresh", () => {
  app.skillsToDeploy = ["deleted"];
  expect(mount(<DeployInstalledDialog />).textContent).toBe("");
  expect(app.setSkillsToDeploy).toHaveBeenCalledWith([]);
});

it("starts empty when the stored value is unreadable", () => {
  localStorage.setItem("skills-manager.lastAgents", "{");
  node = mount(<DeployInstalledDialog />);
  expect(button("presetActions.add").disabled).toBe(true);
});
