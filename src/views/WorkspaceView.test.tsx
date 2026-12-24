// @vitest-environment jsdom
import { act } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import type { ProjectSkill } from "../lib/tauri";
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
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => mocks.i18n }));
vi.mock("react-router-dom", () => ({ useParams: () => ({}), useNavigate: () => mocks.navigate }));
vi.mock("../context/AppContext", () => ({ useApp: () => app, useOptionalApp: () => app }));

const app = {
  tools: [{
    key: "codex", display_name: "Codex", installed: true, enabled: true, category: "coding",
    skills_dir: "/codex", also_reads: ["/shared"], read_by: [],
  }],
  managedSkills: [], presets: [], refreshManagedSkills: vi.fn(), refreshTools: vi.fn(),
};

const skill = (name: string, shared_from?: string) => ({
  name, dir_name: name, relative_path: name, description: null, path: `/${name}`,
  files: ["SKILL.md"], enabled: true, agent: "codex", agent_display_name: "Codex",
  tags: [], in_center: false, sync_status: "project_only", center_skill_id: null, shared_from,
}) as unknown as ProjectSkill;

afterEach(cleanup);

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
