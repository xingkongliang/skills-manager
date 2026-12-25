// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import type { ManagedSkill, Preset, ProjectAgentTarget } from "../lib/tauri";
import { ProjectDetail } from "./ProjectDetail";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
const route = vi.hoisted(() => ({ id: "one" }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("react-router-dom", () => ({ useNavigate: () => vi.fn(), useParams: () => route }));
vi.mock("../context/AppContext", () => ({ useApp: () => app, useOptionalApp: () => app }));

const skill = {
  id: "docx", name: "docx", description: null, source_type: "local", source_ref: null,
  central_path: "/fixture/docx", status: "ok", targets: [], preset_ids: ["docs"], tags: [], note: "",
} as unknown as ManagedSkill;
const app = {
  projects: ["one", "two"].map((id) => ({ id, name: id, path: `/fixture/${id}`, workspace_type: "project" })),
  presets: [{ id: "docs", name: "Docs", description: null, icon: null, skill_count: 1 } as Preset],
  managedSkills: [skill], tools: [], refreshProjects: vi.fn(), refreshManagedSkills: vi.fn(), openSkillDetailById: vi.fn(),
};
const targets: ProjectAgentTarget[] = [
  ["claude_code", true], ["codex", true], ["cursor", true], ["amp", false],
].map(([key, enabled]) => ({ key: `${key}`, display_name: `${key}`, enabled: !!enabled, installed: true, is_custom: false }));

beforeEach(() => {
  route.id = "one";
  mocks.invoke.mockReset().mockImplementation(async (cmd: string) =>
    cmd === "get_project_agent_targets" ? targets : cmd === "get_settings" ? null : []);
});
afterEach(cleanup);

async function open() {
  const node = mount(<ProjectDetail />);
  await act(async () => {});
  return node;
}
const button = (node: HTMLElement, name: string) =>
  Array.from(node.querySelectorAll("button")).find((b) => b.textContent === name)!;
const menuButton = (node: HTMLElement) =>
  node.querySelector<HTMLButtonElement>(".app-page-header button[aria-expanded]")!;
async function press(node: HTMLElement, name: string) {
  if (menuButton(node).getAttribute("aria-expanded") === "false") {
    await act(async () => { menuButton(node).click(); });
  }
  await act(async () => { button(node, name).click(); });
  await act(async () => {});
}
/** Add the preset "Docs", and agree when asked about several agents. */
async function addDocs(node: HTMLElement) {
  await press(node, "presetActions.add");
  const confirm = Array.from(node.querySelectorAll<HTMLElement>(".fixed button"))
    .find((b) => b.textContent === "presetActions.add");
  if (confirm) await act(async () => { confirm.click(); });
}
/** The agents the last applied preset was sent to. */
const sentTo = () =>
  mocks.invoke.mock.calls.filter(([cmd]) => cmd === "add_preset_to_project").at(-1)?.[1].agents;

it("applies a preset to every agent in use, or only to those picked", async () => {
  const node = await open();
  expect(button(node, "amp")).toBeUndefined();
  await addDocs(node);
  expect(sentTo()).toEqual(["claude_code", "codex", "cursor"]);

  await press(node, "codex");
  await addDocs(node);
  expect(sentTo()).toEqual(["codex"]);
  await press(node, "cursor");
  await addDocs(node);
  expect(sentTo()).toEqual(["codex", "cursor"]);

  await press(node, "globalWorkspace.allAgents");
  await addDocs(node);
  expect(sentTo()).toEqual(["claude_code", "codex", "cursor"]);
});

it("does not carry the picked agents over to another project", async () => {
  const node = await open();
  await press(node, "codex");
  route.id = "two";
  await open();
  await addDocs(node);
  expect(sentTo()).toEqual(["claude_code", "codex", "cursor"]);
});

it("does not widen to the other agents when the picked one is turned off", async () => {
  const node = await open();
  await press(node, "codex");
  mocks.invoke.mockImplementation(async (cmd: string) =>
    cmd === "get_project_agent_targets"
      ? targets.map((target) => target.key === "codex" ? { ...target, enabled: false } : target)
      : cmd === "get_settings" ? null : []);
  for (const id of ["two", "one"]) { // away and back, which asks for the agents again
    route.id = id;
    await open();
  }
  expect(button(node, "codex")).toBeUndefined();
  expect(button(node, "presetActions.add")).toBeUndefined();
  await press(node, "globalWorkspace.allAgents");
  await addDocs(node);
  expect(sentTo()).toEqual(["claude_code", "cursor"]);
});
