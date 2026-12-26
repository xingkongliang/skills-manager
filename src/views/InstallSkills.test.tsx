// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, mount } from "../test-utils/mount";
import { forgetSessionState } from "../hooks/useSessionState";
import { InstallSkills } from "./InstallSkills";

// Stable references: effects in the view depend on them.
const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  toast: { success: vi.fn(), error: vi.fn(), info: vi.fn(), loading: vi.fn(), dismiss: vi.fn() },
  i18n: { t: (key: string) => key, i18n: { language: "en" } },
  navigate: () => {},
  location: { key: "k", state: null },
  search: [new URLSearchParams("tab=git"), () => {}],
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: async () => "/folder" }));
vi.mock("sonner", () => ({ toast: mocks.toast }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("react-i18next", () => ({ useTranslation: () => mocks.i18n }));
vi.mock("react-router-dom", () => ({
  useLocation: () => mocks.location,
  useNavigate: () => mocks.navigate,
  useSearchParams: () => mocks.search,
}));
vi.mock("../context/AppContext", () => ({ useApp: () => app, useOptionalApp: () => app }));

const app = {
  managedSkills: [] as unknown[],
  refreshPresets: vi.fn(), refreshManagedSkills: vi.fn(), openSkillDetailById: vi.fn(), setSkillsToDeploy: vi.fn(),
};
const repo = ["alpha", "beta", "beta-two"].map((name) => ({ rel_path: name, name, description: null }));

let node: HTMLDivElement;
const button = (label: string) =>
  Array.from(node.querySelectorAll("button")).find((b) => b.textContent!.trim() === label)!;
const press = (label: string) => act(async () => button(label).click());
const type = (input: HTMLInputElement, value: string) =>
  act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
const field = (key: string) => node.querySelector<HTMLInputElement>(`input[placeholder="install.${key}"]`)!;
const names = () =>
  Array.from(node.querySelectorAll<HTMLInputElement>('input[placeholder="install.gitPreview.namePlaceholder"]'));
const imported = async () => {
  await press("install.gitPreview.confirm");
  const call = mocks.invoke.mock.calls.find(([cmd]) => cmd === "confirm_git_install")!;
  return (call[1] as { items: { name: string }[] }).items.map((item) => item.name);
};
const open = async () => {
  await act(async () => { node = mount(<InstallSkills />); });
};

beforeEach(() => {
  // Not in jsdom; the leaderboard measures its filter row with it.
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  app.managedSkills = [];
  mocks.search = [new URLSearchParams("tab=git"), () => {}];
  mocks.invoke.mockReset().mockImplementation(async (cmd: string) =>
    cmd === "preview_git_install" ? { temp_dir: "/tmp/x", skills: repo } : []);
});
afterEach(() => {
  cleanup();
  forgetSessionState("install:");
});

it("selects and clears only the skills a search leaves", async () => {
  await open();
  await type(field("repoUrlPlaceholder"), "https://github.com/o/r");
  await press("install.installClone");
  await press("install.gitPreview.deselectAll");
  await type(field("gitPreview.searchPlaceholder"), "beta");
  expect(names().map((input) => input.value)).toEqual(["beta", "beta-two"]);
  await press("install.gitPreview.selectAll");
  await type(names()[1], "renamed");
  expect(names().map((input) => input.value)).toEqual(["beta", "renamed"]);
  expect(await imported()).toEqual(["beta", "renamed"]);
});

it("offers what is missing from a repository installed from before", async () => {
  app.managedSkills = [{
    id: "1", name: "alpha", source_type: "git", source_subpath: "skills/alpha", source_branch: null,
    source_ref: "https://me:secret@host.example/o/r.git", source_ref_resolved: "https://me:secret@host.example/o/r.git",
  }];
  await open();
  expect(node.innerHTML).not.toContain("secret");
  await press("host.example/o/r 1");
  expect(mocks.invoke).toHaveBeenCalledWith("preview_git_install", { repoUrl: "https://me:secret@host.example/o/r.git" });
  expect(names().map((input) => input.value)).toEqual(["beta", "beta-two", "alpha"]);
  await press("install.gitPreview.selectAll"); // leaves out alpha, which is installed
  expect(node.innerHTML).not.toContain("secret");
  const ticks = () => Array.from(node.querySelectorAll<HTMLInputElement>('input[type="checkbox"]'), (box) => box.checked);
  expect(ticks()).toEqual([true, true, false]);
  await act(async () => node.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')[2].click());
  await press("install.gitPreview.selectAll"); // and leaves alone what was ticked by hand
  expect(await imported()).toEqual(["beta", "beta-two", "alpha"]);
});

it("offers agents for exactly the skills a repository install added", async () => {
  mocks.invoke.mockImplementation(async (cmd: string) =>
    cmd === "preview_git_install" ? { temp_dir: "/tmp/x", skills: repo }
      : cmd === "confirm_git_install" ? ["id-1", "id-2", "id-3"] : []);
  await open();
  await type(field("repoUrlPlaceholder"), "https://github.com/o/r");
  await press("install.installClone");
  await imported();
  const [, options] = mocks.toast.success.mock.calls.at(-1)!;
  options.action.onClick();
  expect(app.setSkillsToDeploy).toHaveBeenCalledWith(["id-1", "id-2", "id-3"]);
  expect(options.cancel).toBeUndefined(); // one skill to look at, or none
});

it("keeps the offer on the leaderboard card after the toast is gone", async () => {
  mocks.search = [new URLSearchParams("tab=market"), () => {}];
  app.managedSkills = [{ id: "lib-1", name: "alpha", source_type: "skillssh", source_ref: "o/r/alpha" }];
  mocks.invoke.mockImplementation(async (cmd: string) =>
    cmd === "fetch_leaderboard"
      ? ["alpha", "beta"].map((name) => ({ id: name, skill_id: name, name, source: "o/r", installs: 1 }))
      : []);
  await open();
  const offers = [...node.querySelectorAll("button")].filter((b) => b.getAttribute("aria-label") === "presetActions.addToAgents");
  expect(offers).toHaveLength(1);
  act(() => offers[0].click());
  expect(app.setSkillsToDeploy).toHaveBeenLastCalledWith(["lib-1"]);
});

it("offers what a folder import brought in only once the library has it", async () => {
  mocks.search = [new URLSearchParams("tab=local"), () => {}];
  mocks.invoke.mockImplementation(async (cmd: string) =>
    cmd === "batch_import_folder" ? { skill_ids: ["lib-1"], imported: 1, skipped: 0, errors: [] } : []);
  await open();
  mocks.toast.success.mockClear();
  let refreshed = () => {};
  app.refreshManagedSkills.mockImplementationOnce(() => new Promise<void>((resolve) => { refreshed = resolve; }));
  await press("install.local.batchImport");
  expect(mocks.toast.success).not.toHaveBeenCalled();
  await act(async () => refreshed());
  expect(mocks.toast.success).toHaveBeenCalledTimes(1);
});

it.each([
  ["hides what its repository no longer has, except what is installed", async () => ({ ids: ["Alpha"], skills: [] }), ["alpha", "kept", "elsewhere"]],
  ["hides nothing when the repository cannot be read", async () => { throw new Error("offline"); }, ["alpha", "gone", "kept", "elsewhere"]],
])("opening a source %s", async (_, check, left) => {
  vi.spyOn(console, "warn").mockImplementation(() => {});
  mocks.search = [new URLSearchParams("tab=market"), () => {}];
  app.managedSkills = [{ id: "lib-1", name: "kept", source_type: "skillssh", source_ref: "O/R/kept" }];
  const listed = (name: string, source = "o/r") => ({ id: name, skill_id: name, name, source, installs: 1 });
  mocks.invoke.mockImplementation(async (cmd: string) =>
    cmd === "fetch_leaderboard" ? [listed("alpha"), listed("gone"), listed("kept"), listed("elsewhere", "p/q")]
      : cmd === "list_source_skills" ? check() : []);
  await open();
  const cards = () => Array.from(node.querySelectorAll("h3"), (title) => title.textContent);
  expect(cards()).toEqual(["alpha", "gone", "kept", "elsewhere"]);
  // The row holds a hidden copy of each pill, for measuring.
  const pick = (pill: string) =>
    act(async () => [...node.querySelectorAll("button")].filter((b) => b.textContent!.trim() === pill).at(-1)!.click());
  await pick("@o/r");
  expect(mocks.invoke).toHaveBeenCalledWith("list_source_skills", { source: "o/r" });
  await pick("install.filters.allSources");
  expect(cards()).toEqual(left);
});
