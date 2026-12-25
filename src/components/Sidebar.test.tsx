// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { mount, cleanup } from "../test-utils/mount";
import type { Preset, Project } from "../lib/tauri";
import { Sidebar } from "./Sidebar";

vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key }),
  initReactI18next: { type: "3rdParty", init: () => {} },
}));
vi.mock("react-router-dom", () => ({
  Link: ({ to, children }: { to: string; children: React.ReactNode }) => <a href={to}>{children}</a>,
  useLocation: () => ({ pathname: "/my-skills" }),
  useNavigate: () => vi.fn(),
}));
vi.mock("./CreatePresetDialog", () => ({
  CreatePresetDialog: ({ open }: { open: boolean }) => (open ? <div>create preset</div> : null),
}));
vi.mock("./AddProjectDialog", () => ({
  AddProjectDialog: ({ open }: { open: boolean }) => (open ? <div>add project</div> : null),
}));

const health = { in_sync: 0, project_newer: 0, center_newer: 0, diverged: 0, project_only: 0 };
const app = {
  presets: [] as Preset[], projects: [] as Project[], tools: [], managedSkills: [], appUpdate: null,
  closeSkillDetail: vi.fn(), refreshPresets: vi.fn(), refreshManagedSkills: vi.fn(), refreshProjects: vi.fn(),
};
vi.mock("../context/AppContext", () => ({ useApp: () => app, useOptionalApp: () => app }));

beforeEach(() => {
  app.presets = [{ id: "p", name: "Frontend", skill_count: 1 } as Preset];
  app.projects = [{ id: "w", name: "acme", workspace_type: "project", skill_count: 0, sync_health: health } as unknown as Project];
});
afterEach(() => { cleanup(); localStorage.clear(); });

const heading = (node: HTMLElement, label: string) =>
  [...node.querySelectorAll<HTMLButtonElement>("button[aria-expanded]")].find((b) => b.textContent === label)!;

it("lists presets before projects, which keep growing", () => {
  const text = mount(<Sidebar onSearch={() => {}} />).textContent!;
  expect(text.indexOf("Frontend")).toBeGreaterThan(-1);
  expect(text.indexOf("Frontend")).toBeLessThan(text.indexOf("acme"));
});

it("remembers which groups are folded", () => {
  let node = mount(<Sidebar onSearch={() => {}} />);
  act(() => heading(node, "sidebar.projects").click());
  expect(node.textContent).not.toContain("acme");
  cleanup();

  node = mount(<Sidebar onSearch={() => {}} />);
  expect(node.textContent).not.toContain("acme");
  expect(node.textContent).toContain("Frontend");
  act(() => heading(node, "sidebar.projects").click());
  cleanup();
  expect(mount(<Sidebar onSearch={() => {}} />).textContent).toContain("acme");
});

it("unfolds everything when the stored value is unreadable", () => {
  localStorage.setItem("skills-manager.sidebarCollapsed", "{");
  expect(mount(<Sidebar onSearch={() => {}} />).textContent).toContain("acme");
});

it("adds to a group from its heading, folded or not", () => {
  const node = mount(<Sidebar onSearch={() => {}} />);
  act(() => heading(node, "sidebar.presets").click());
  act(() => node.querySelector<HTMLButtonElement>('[aria-label="sidebar.newPreset"]')!.click());
  expect(node.textContent).toContain("create preset");
  act(() => node.querySelector<HTMLButtonElement>('[aria-label="sidebar.addProject"]')!.click());
  expect(node.textContent).toContain("add project");
});

it("spells out how to add the first one while a group is empty", () => {
  expect(mount(<Sidebar onSearch={() => {}} />).textContent).not.toContain("sidebar.newPreset");
  app.presets = [];
  expect(mount(<Sidebar onSearch={() => {}} />).textContent).toContain("sidebar.newPreset");
});

it("opens search from the title", () => {
  const onSearch = vi.fn();
  const node = mount(<Sidebar onSearch={onSearch} />);
  act(() => node.querySelector<HTMLButtonElement>('[aria-label="commandPalette.open"]')!.click());
  expect(onSearch).toHaveBeenCalledOnce();
});
