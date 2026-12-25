// @vitest-environment jsdom
import { act } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, mount } from "../test-utils/mount";
import { InstallSkills } from "./InstallSkills";

// Stable references: effects in the view depend on them.
const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  message: vi.fn(),
  i18n: { t: (key: string) => key, i18n: { language: "en" } },
  navigate: () => {},
  location: { key: "k", state: null },
  search: [new URLSearchParams("tab=git"), () => {}],
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ message: mocks.message, open: vi.fn() }));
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
  refreshPresets: vi.fn(), refreshManagedSkills: vi.fn(), openSkillDetailById: vi.fn(),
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
  app.managedSkills = [];
  mocks.message.mockReset();
  mocks.invoke.mockReset().mockImplementation(async (cmd: string, args?: { items: { name: string }[] }) => {
    if (cmd === "preview_git_install") return { temp_dir: "/tmp/x", skills: repo };
    if (cmd === "confirm_git_install") {
      return {
        outcomes: args!.items.map(({ name }) => ({ kind: "installed", name, kept_copies: [] })),
        error: null,
      };
    }
    return [];
  });
});
afterEach(cleanup);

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

it("resumes a Git batch at the conflicting skill after choosing to keep both", async () => {
  mocks.message.mockResolvedValue("install.conflict.keepBoth");
  const ordinaryInvoke = mocks.invoke.getMockImplementation()!;
  mocks.invoke.mockImplementation(async (cmd, args) => {
    if (cmd === "confirm_git_install" && !args.decision) {
      return {
        outcomes: [
          { kind: "installed", name: "alpha", kept_copies: [] },
          { kind: "conflict", skill_id: "existing-beta", name: "beta", library_path: "/library/beta" },
        ],
        error: null,
      };
    }
    return ordinaryInvoke(cmd, args);
  });

  await open();
  await type(field("repoUrlPlaceholder"), "https://github.com/o/r");
  await press("install.installClone");
  await press("install.gitPreview.confirm");

  const confirms = mocks.invoke.mock.calls.filter(([cmd]) => cmd === "confirm_git_install");
  expect(confirms).toHaveLength(2);
  expect(confirms[1][1]).toMatchObject({
    decision: { kind: "keep_both" },
    items: [{ name: "beta" }, { name: "beta-two" }],
  });
  expect(mocks.invoke).toHaveBeenLastCalledWith("cancel_git_preview", { tempDir: "/tmp/x" });
});
