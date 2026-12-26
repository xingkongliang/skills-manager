// @vitest-environment jsdom
import { act } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import type { ManagedSkill, ProjectSkill } from "../lib/tauri";
import { WorkspaceView } from "./WorkspaceView";

// Stable references: the view reloads its skills whenever `t` or `navigate` changes.
const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  i18n: {
    t: (key: string, options?: { count?: number }) =>
      options?.count === undefined ? key : `${key}:${options.count}`,
    i18n: { language: "en" },
  },
  navigate: () => {},
  params: {} as { agentKey?: string },
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => mocks.i18n }));
vi.mock("react-router-dom", () => ({ useParams: () => mocks.params, useNavigate: () => mocks.navigate }));
vi.mock("../context/AppContext", () => ({ useApp: () => app, useOptionalApp: () => app }));

const app = {
  tools: [{
    key: "codex", display_name: "Codex", installed: true, enabled: true, category: "coding",
    skills_dir: "/codex", also_reads: ["/shared"], read_by: [],
  }],
  managedSkills: [] as ManagedSkill[], presets: [], refreshManagedSkills: vi.fn(), refreshTools: vi.fn(),
};

const skill = (name: string, shared_from?: string) => ({
  name, dir_name: name, relative_path: name, description: null, path: `/${name}`,
  files: ["SKILL.md"], enabled: true, agent: "codex", agent_display_name: "Codex",
  tags: [], in_center: false, sync_status: "project_only", center_skill_id: null, shared_from,
}) as unknown as ProjectSkill;

afterEach(() => { cleanup(); mocks.params = {}; app.tools[0].also_reads = ["/shared"]; app.managedSkills = []; });

it("counts only an agent's own skills on the overview", async () => {
  const scanned = [skill("own"), ...["a", "b", "c"].map((name) => skill(name, "/shared"))];
  mocks.invoke.mockImplementation(async (cmd: string, args?: { ownOnly?: boolean }) =>
    cmd === "get_global_local_skills"
      ? scanned.filter((s) => !args?.ownOnly || !s.shared_from)
      : []
  );
  const node = mount(<WorkspaceView />);
  await act(async () => {});
  expect(node.textContent).toContain("globalWorkspace.skillCount:1");
});

async function openAgent(scanned: ProjectSkill[]) {
  mocks.params = { agentKey: "codex" };
  mocks.invoke.mockImplementation(async (cmd: string) =>
    cmd === "get_global_local_skills" ? scanned : []
  );
  const node = mount(<WorkspaceView />);
  await act(async () => {});
  const click = (text: string) => act(async () => {
    [...node.querySelectorAll("button")].find((b) => b.textContent!.trim().startsWith(text))!.click();
  });
  const cards = () => [...node.querySelectorAll("h3")].map((h) => h.textContent);
  return { node, click, cards };
}

it("offers the tags of skills in the folders an agent also reads", async () => {
  const { click, cards } = await openAgent([skill("own"), { ...skill("shared", "/shared"), tags: ["writing"] }]);
  await click("writing");
  expect(cards()).toEqual(["shared"]);
});

it("says nothing matched, not that the agent has no skills, when a search hides the shared ones", async () => {
  const { node, click } = await openAgent([skill("shared", "/shared")]);
  await click("globalWorkspace.localSkills.sourceOwn");
  expect(node.textContent).toContain("mySkills.noMatch");
  expect(node.textContent).not.toContain("globalWorkspace.localSkills.empty");
});

it("drops the selection of skills that a source filter hides", async () => {
  const { node, click } = await openAgent([skill("own"), skill("shared", "/shared")]);
  await click("globalWorkspace.selectMode");
  await click("globalWorkspace.selectAll");
  expect(node.textContent).toContain("globalWorkspace.selectedCount:1");
  await click("/shared 1");
  expect(node.textContent).not.toContain("globalWorkspace.selectedCount:1");
});

it("shows everything again when the picked folder is no longer read", async () => {
  const { click, cards } = await openAgent([skill("own"), skill("shared", "/shared")]);
  await click("/shared 1");
  expect(cards()).toEqual(["shared"]);
  app.tools[0].also_reads = [];
  await click("globalWorkspace.selectMode");
  expect(cards()).toContain("own");
});

it("names a state only when it is not the normal one", async () => {
  app.managedSkills = [{ id: "m", targets: [{ tool: "codex" }] }] as never;
  const inSync = "globalWorkspace.localSkills.status.inSync";
  const { node, cards } = await openAgent([
    { ...skill("ours"), sync_status: "in_sync", center_skill_id: "m" },
  ]);
  expect(cards()).toEqual(["ours"]);
  expect(node.textContent).not.toContain(inSync);
  cleanup();

  // The same files, but not put there by this app: the dot is not lit.
  const other = await openAgent([{ ...skill("theirs"), sync_status: "in_sync", center_skill_id: "x" }]);
  expect(other.node.textContent).toContain(inSync);
  app.managedSkills = [];
});

it("opens the source of a library skill from its detail sheet", async () => {
  app.managedSkills = [{
    id: "lib", source_type: "skillssh", source_ref: "obra/superpowers/tdd", source_subpath: "skills/tdd", targets: [], preset_ids: [], tags: [],
  } as unknown as ManagedSkill];
  const { node } = await openAgent([{ ...skill("tdd"), center_skill_id: "lib", in_center: true, sync_status: "in_sync" }]);
  await act(async () => { node.querySelector("h3")!.click(); });
  const link = (text: string) => [...document.body.querySelectorAll<HTMLButtonElement>("header button")].find((b) => b.textContent === text)!;
  await act(async () => { link("obra/superpowers").click(); link("skills.sh").click(); });
  expect(mocks.invoke).toHaveBeenCalledWith("open_external_url", { url: "https://github.com/obra/superpowers/tree/HEAD/skills/tdd" });
  expect(mocks.invoke).toHaveBeenCalledWith("open_external_url", { url: "https://skills.sh/obra/superpowers/tdd" });
});
