// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { toast } from "sonner";
import { open } from "@tauri-apps/plugin-dialog";
import * as api from "../lib/tauri";
import { InstallSkills } from "./InstallSkills";

const mocks = vi.hoisted(() => ({
  refresh: vi.fn(async () => {}),
  navigate: vi.fn(),
  openSkillDetailById: vi.fn(),
  searchParams: new URLSearchParams("tab=local"),
  setSearchParams: vi.fn(),
}));

vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, opts?: Record<string, unknown>) =>
      opts && "overwritten" in opts ? `${key}:${String(opts.overwritten)}` : key,
  }),
}));

vi.mock("react-router-dom", () => ({
  useNavigate: () => mocks.navigate,
  useSearchParams: () => [mocks.searchParams, mocks.setSearchParams],
}));

vi.mock("sonner", () => ({
  toast: {
    info: vi.fn(),
    success: vi.fn(),
    error: vi.fn(),
    warning: vi.fn(),
    loading: vi.fn(() => "toast-1"),
    dismiss: vi.fn(),
  },
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: vi.fn(),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async () => () => {}),
}));

vi.mock("../context/AppContext", () => ({
  useApp: () => ({
    refreshPresets: mocks.refresh,
    refreshManagedSkills: mocks.refresh,
    managedSkills: [],
    openSkillDetailById: mocks.openSkillDetailById,
  }),
}));

vi.mock("../lib/tauri", () => ({
  fetchLeaderboard: vi.fn(async () => ({ skills: [], total: 0 })),
  searchSkillssh: vi.fn(async () => ({ skills: [], total: 0 })),
  prepareLocalInstall: vi.fn(),
  cancelLocalInstallPreview: vi.fn(async () => {}),
  installLocal: vi.fn(),
  checkBatchImportConflicts: vi.fn(),
  batchImportFolder: vi.fn(),
  previewGitInstall: vi.fn(),
  checkGitInstallConflicts: vi.fn(),
  confirmGitInstall: vi.fn(),
  cancelGitPreview: vi.fn(async () => {}),
  checkSkillsshInstallConflicts: vi.fn(),
  installFromSkillssh: vi.fn(),
  scanLocalSkills: vi.fn(async () => ({ tools_scanned: 0, skills: [] })),
  checkImportExistingConflicts: vi.fn(),
  importExistingSkill: vi.fn(),
  checkImportAllDiscoveredConflicts: vi.fn(),
  importAllDiscovered: vi.fn(),
  cancelInstall: vi.fn(async () => {}),
}));

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.clearAllMocks();
  mocks.searchParams = new URLSearchParams("tab=local");
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.unstubAllGlobals();
});

function findButtonByText(text: string, scope: ParentNode = container): HTMLButtonElement {
  const btn = Array.from(scope.querySelectorAll<HTMLButtonElement>("button")).find(
    (b) => b.textContent?.includes(text),
  );
  if (!btn) throw new Error(`Button containing "${text}" not found`);
  return btn;
}

describe("InstallSkills overwrite confirmation flows", () => {
  it("cleans up archive temp dir when cancelling archive overwrite dialog", async () => {
    vi.mocked(open).mockResolvedValue("/tmp/demo.skill");
    vi.mocked(api.prepareLocalInstall).mockResolvedValue({
      target_name: "demo-skill",
      conflicts: ["demo-skill"],
      temp_dir: "/tmp/skills-manager-archive-123",
    });

    await act(async () => root.render(<InstallSkills />));
    await act(async () => findButtonByText("install.local.selectArchive").click());

    const dialog = container.querySelector('[role="alertdialog"]');
    expect(dialog).not.toBeNull();
    await act(async () => findButtonByText("common.cancel", dialog!).click());

    expect(api.cancelLocalInstallPreview).toHaveBeenCalledWith("/tmp/skills-manager-archive-123");
    expect(api.installLocal).not.toHaveBeenCalled();
    expect(container.querySelector('[role="alertdialog"]')).toBeNull();
  });

  it("overwrites local archive and shows overwrite toast when Overwrite is confirmed", async () => {
    vi.mocked(open).mockResolvedValue("/tmp/demo.skill");
    vi.mocked(api.prepareLocalInstall).mockResolvedValue({
      target_name: "demo-skill",
      conflicts: ["demo-skill"],
      temp_dir: "/tmp/skills-manager-archive-456",
    });
    vi.mocked(api.installLocal).mockResolvedValue({
      skill_id: "s-1",
      name: "demo-skill",
      overwritten: true,
    });

    await act(async () => root.render(<InstallSkills />));
    await act(async () => findButtonByText("install.local.selectArchive").click());
    const dialog = container.querySelector('[role="alertdialog"]')!;
    await act(async () => findButtonByText("install.overwriteDialog.overwrite", dialog).click());

    expect(api.installLocal).toHaveBeenCalledWith(
      "/tmp/demo.skill",
      undefined,
      "overwrite",
      "/tmp/skills-manager-archive-456",
    );
    expect(toast.success).toHaveBeenCalledWith(
      "install.toast.overwriteSuccess:1",
      expect.any(Object),
    );
  });

  it("preserves Git preview list and temp_dir when cancelling Git overwrite dialog", async () => {
    mocks.searchParams = new URLSearchParams("tab=git");
    vi.mocked(api.previewGitInstall).mockResolvedValue({
      temp_dir: "/tmp/skills-manager-clone-abc",
      skills: [{ name: "repo-skill", description: "desc", rel_path: "skills/repo-skill" }],
    });
    vi.mocked(api.checkGitInstallConflicts).mockResolvedValue(["repo-skill"]);

    await act(async () => root.render(<InstallSkills />));

    const input = container.querySelector<HTMLInputElement>("input")!;
    await act(async () => {
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
      setter.call(input, "https://github.com/acme/repo.git");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });

    await act(async () => findButtonByText("install.installClone").click());
    expect(container.textContent).toContain("install.gitPreview.title");

    await act(async () => findButtonByText("install.gitPreview.confirm").click());
    const dialog = container.querySelector('[role="alertdialog"]');
    expect(dialog).not.toBeNull();

    // Cancel overwrite dialog: must NOT cancel git preview and must keep preview modal open.
    await act(async () => findButtonByText("common.cancel", dialog!).click());
    expect(api.cancelGitPreview).not.toHaveBeenCalled();
    expect(api.confirmGitInstall).not.toHaveBeenCalled();
    expect(container.querySelector('[role="alertdialog"]')).toBeNull();
    expect(container.textContent).toContain("install.gitPreview.title");
  });

  it("shows one summary overwrite dialog for batch folder conflicts and supports Overwrite All", async () => {
    vi.mocked(open).mockResolvedValue("/tmp/skills-folder");
    vi.mocked(api.checkBatchImportConflicts).mockResolvedValue(["alpha", "beta"]);
    vi.mocked(api.batchImportFolder).mockResolvedValue({
      imported: 1,
      overwritten: 2,
      skipped: 0,
      errors: [],
    });

    await act(async () => root.render(<InstallSkills />));
    await act(async () => findButtonByText("install.local.batchImport").click());

    const dialog = container.querySelector('[role="alertdialog"]');
    expect(dialog).not.toBeNull();
    const listItems = Array.from(dialog!.querySelectorAll("ul li span"));
    expect(listItems.map((el) => el.getAttribute("title"))).toEqual(["alpha", "beta"]);

    await act(async () => findButtonByText("install.overwriteDialog.overwriteAll", dialog!).click());

    expect(api.batchImportFolder).toHaveBeenCalledWith("/tmp/skills-folder", "overwrite");
    expect(toast.success).toHaveBeenCalledWith(
      "install.toast.overwriteSuccess:2",
      expect.any(Object),
    );
  });
});
