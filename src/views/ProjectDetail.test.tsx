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
/** The row of presets: the choice of agents comes first, then "Docs". */
const menuButton = (node: HTMLElement, index: number) =>
  node.querySelectorAll<HTMLButtonElement>(".app-page-header button[aria-expanded]")[index];
async function press(node: HTMLElement, index: number, name: string) {
  if (menuButton(node, index).getAttribute("aria-expanded") === "false") {
    await act(async () => { menuButton(node, index).click(); });
  }
  await act(async () => { button(node, name).click(); });
  await act(async () => {});
}
const pick = (node: HTMLElement, agent: string) => press(node, 0, agent);
/** Add the preset "Docs", and agree when asked about several agents. */
async function addDocs(node: HTMLElement) {
  await press(node, 1, "presetActions.add");
  const confirm = Array.from(node.querySelectorAll<HTMLElement>(".fixed button"))
    .find((b) => b.textContent === "presetActions.add");
  if (confirm) await act(async () => { confirm.click(); });
}
/** The agents the last applied preset was sent to. */
const sentTo = () =>
  mocks.invoke.mock.calls.filter(([cmd]) => cmd === "add_preset_to_project").at(-1)?.[1].agents;

it("applies a preset to every agent in use, or only to those picked", async () => {
  const node = await open();
  await act(async () => { menuButton(node, 0).click(); });
  expect(button(node, "codex")).toBeDefined();
  expect(button(node, "amp")).toBeUndefined();
  await addDocs(node);
  expect(sentTo()).toEqual(["claude_code", "codex", "cursor"]);

  await pick(node, "codex");
  await addDocs(node);
  expect(sentTo()).toEqual(["codex"]);
  await pick(node, "cursor");
  await addDocs(node);
  expect(sentTo()).toEqual(["codex", "cursor"]);

  await pick(node, "globalWorkspace.allAgents");
  await addDocs(node);
  expect(sentTo()).toEqual(["claude_code", "codex", "cursor"]);
});

it("does not carry the picked agents over to another project", async () => {
  const node = await open();
  await pick(node, "codex");
  route.id = "two";
  await open();
  await addDocs(node);
  expect(sentTo()).toEqual(["claude_code", "codex", "cursor"]);
});

it("does not widen to the other agents when the picked one is turned off", async () => {
  const node = await open();
  await pick(node, "codex");
  mocks.invoke.mockImplementation(async (cmd: string) =>
    cmd === "get_project_agent_targets"
      ? targets.map((target) => target.key === "codex" ? { ...target, enabled: false } : target)
      : cmd === "get_settings" ? null : []);
  for (const id of ["two", "one"]) { // away and back, which asks for the agents again
    route.id = id;
    await open();
  }
  expect(menuButton(node, 0).textContent).toBe("codex"); // not "all agents"
  expect(menuButton(node, 1)).toBeUndefined();
  await pick(node, "globalWorkspace.allAgents");
  await addDocs(node);
  expect(sentTo()).toEqual(["claude_code", "cursor"]);
});

it("shows the source of a library skill before its tags", async () => {
  const library = { ...skill, source_type: "git", source_ref: "https://github.com/owner/repo", source_branch: "main", source_subpath: "docx" };
  app.managedSkills = [library];
  mocks.invoke.mockImplementation(async (cmd: string) =>
    cmd === "get_project_agent_targets" ? targets : cmd === "get_settings" ? null : cmd === "get_project_skills" ? [{
      name: "docx", dir_name: "docx", relative_path: "docx", description: null, path: "/fixture/one/docx", files: ["SKILL.md"], enabled: true,
      agent: "codex", agent_display_name: "codex", tags: ["writing"], in_center: true, sync_status: "in_sync", center_skill_id: "docx",
    }] : []);
  const node = await open();
  await act(async () => { node.querySelector("h3")!.click(); });
  const header = document.body.querySelector(".z-40 header")!;
  expect(header.textContent).toMatch(/GitHub.*owner\/repo.*writing/);
  await act(async () => { [...header.querySelectorAll("button")].find((b) => b.textContent!.includes("GitHub"))!.click(); });
  expect(mocks.invoke).toHaveBeenCalledWith("open_external_url", { url: "https://github.com/owner/repo/tree/main/docx" });
  app.managedSkills = [skill];
});
