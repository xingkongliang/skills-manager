// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ManagedSkill } from "../lib/tauri";
import { cleanup, mount } from "../test-utils/mount";
import { forgetSessionState } from "../hooks/useSessionState";
import { InstallSkills } from "./InstallSkills";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), deploy: vi.fn(), library: [] as unknown[] }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("../lib/openUrl", () => ({ openUrl: vi.fn() }));
vi.mock("react-i18next", () => {
  const t = (key: string, options?: { name?: string }) => (options?.name ? `${key} ${JSON.stringify({ name: options.name })}` : key);
  return { useTranslation: () => ({ t }) };
});
vi.mock("react-router-dom", () => {
  const params = [new URLSearchParams(), vi.fn()];
  const location = { key: "k", state: null };
  const navigate = vi.fn();
  return { useSearchParams: () => params, useLocation: () => location, useNavigate: () => navigate };
});
vi.mock("../context/AppContext", () => ({
  useApp: () => ({
    managedSkills: mocks.library,
    refreshPresets: async () => {},
    refreshManagedSkills: async () => {},
    openSkillDetailById: vi.fn(),
    setSkillsToDeploy: mocks.deploy,
  }),
}));

const url = "https://github.com/o/r.git";
const installed = (name: string) =>
  ({
    id: name,
    name,
    source_type: "git",
    source_ref: url,
    source_ref_resolved: url,
    source_subpath: `skills/${name}`,
    central_path: `/library/${name}`,
  }) as ManagedSkill;
const listed = (skill_id: string) => ({ id: skill_id, skill_id, name: skill_id, source: "o/r", installs: 1 });
const calls = (cmd: string) => mocks.invoke.mock.calls.filter(([name]) => name === cmd);
// Skips the source pills' hidden copies, which only measure their width.
const button = (node: HTMLElement, text: string) =>
  [...node.querySelectorAll("button")].find((b) => b.tabIndex >= 0 && b.textContent?.includes(text));
const settle = () => act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  mocks.invoke.mockReset();
  mocks.library = [installed("a")];
  mocks.invoke.mockImplementation(async (cmd: string) => {
    if (cmd === "fetch_leaderboard") return ["a", "Hidden", "gone"].map(listed);
    if (cmd === "preview_git_install") {
      return { temp_dir: "/tmp/x", skills: ["a", "b", "c"].map((name) => ({ rel_path: name, name, description: null })), all_ids: ["a", "b", "c", "hidden"] };
    }
    if (cmd === "get_managed_skills") return mocks.library;
    if (cmd === "confirm_git_install") return ["b", "c"];
    return null;
  });
});
afterEach(() => {
  cleanup();
  forgetSessionState("install:");
  vi.unstubAllGlobals();
});

async function openSource() {
  const node = mount(<InstallSkills />);
  await settle();
  expect(button(node, "install.installAll")).toBeUndefined();
  act(() => button(node, "@o/r")!.click());
  return node;
}

it("installs what the repository holds and the library lacks, in one click", async () => {
  const node = await openSource();
  act(() => button(node, "install.installAll")!.click());
  await settle();

  expect(calls("preview_git_install")).toEqual([["preview_git_install", { repoUrl: url }]]);
  expect(calls("confirm_git_install")).toEqual([[
    "confirm_git_install",
    { repoUrl: url, tempDir: "/tmp/x", items: [{ rel_path: "b", name: "b" }, { rel_path: "c", name: "c" }] },
  ]]);

  mocks.library = ["a", "b", "c"].map(installed);
  mount(<InstallSkills />);
  expect(button(node, "install.installAll")).toBeUndefined();
  expect(node.textContent).toContain("install.allInstalled");
  // Only the card of a skill found nowhere in the repository loses its button.
  expect(node.textContent!.split("install.gone")).toHaveLength(2);
  expect(node.querySelectorAll('[title="install.oneClickInstall"]')).toHaveLength(1);

  mocks.library = ["a", "b"].map(installed);
  mount(<InstallSkills />);
  expect(button(node, "install.installAll")).toBeDefined();
});

it("removes the source's skills, and only those, once confirmed", async () => {
  mocks.library = [installed("a"), installed("b"), { ...installed("c"), source_ref_resolved: "https://github.com/o/fork.git" }];
  const node = await openSource();
  act(() => button(node, "install.removeAll")!.click());
  expect(calls("delete_managed_skills")).toEqual([]);
  mocks.invoke.mockResolvedValue({ deleted: 2, failed: [], kept_copies: [] });
  act(() => button(node, "common.delete")!.click());
  await settle();
  expect(calls("delete_managed_skills")).toEqual([["delete_managed_skills", { skillIds: ["a", "b"] }]]);

  mocks.library = [mocks.library[2]];
  mount(<InstallSkills />);
  expect(button(node, "install.removeAll")).toBeUndefined();
});

it("removes the one skill behind a card's check, once confirmed", async () => {
  // The repository's copy got a number, as another source holds the name.
  mocks.library = [{ ...installed("a"), id: "local", source_type: "local", source_ref: "/a", source_ref_resolved: null }, { ...installed("a"), id: "copy", name: "a-2" }];
  const node = await openSource();
  act(() => node.querySelector<HTMLButtonElement>('button[title="mySkills.delete"]')!.click());
  expect(node.textContent).toContain('mySkills.deleteConfirm {"name":"a-2"}');
  expect(calls("delete_managed_skills")).toEqual([]);
  mocks.invoke.mockResolvedValue({ deleted: 1, failed: [], kept_copies: [] });
  act(() => button(node, "common.delete")!.click());
  await settle();
  expect(calls("delete_managed_skills")).toEqual([["delete_managed_skills", { skillIds: ["copy"] }]]);
});

it("installs nothing when cancelled as the download finishes", async () => {
  const node = await openSource();
  let finish!: (preview: unknown) => void;
  mocks.invoke.mockImplementation((cmd: string) =>
    cmd === "preview_git_install" ? new Promise((resolve) => { finish = resolve; }) : Promise.resolve(null)
  );
  act(() => button(node, "install.installAll")!.click());
  await settle();
  act(() => button(node, "install.cancel")!.click());
  finish({ temp_dir: "/tmp/x", skills: [{ rel_path: "b", name: "b", description: null }] });
  await settle();
  expect(calls("cancel_git_preview")).toEqual([["cancel_git_preview", { tempDir: "/tmp/x" }]]);
  expect(calls("confirm_git_install")).toEqual([]);
});

it("installs nothing when the download is cancelled", async () => {
  const node = await openSource();
  let reject!: (error: unknown) => void;
  mocks.invoke.mockImplementation((cmd: string) =>
    cmd === "preview_git_install" ? new Promise((_, fail) => { reject = fail; }) : Promise.resolve(null)
  );
  act(() => button(node, "install.installAll")!.click());
  await settle();
  act(() => button(node, "install.cancel")!.click());
  expect(calls("cancel_install")).toEqual([["cancel_install", { key: url }]]);
  reject({ kind: "cancelled", message: "" });
  await settle();
  expect(calls("confirm_git_install")).toEqual([]);
  expect(button(node, "install.installAll")).toBeDefined();
});
